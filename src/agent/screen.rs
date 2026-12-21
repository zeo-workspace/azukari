//! The two windows: the approval (QML, shown by Qt's own `qml` program) and the password
//! (pinentry, the program GPG uses). Both are other processes with a short, explicit
//! environment, started from fixed places and without the operator's folders. The approval
//! window is given names only.

use super::broker::{Decision, Item, PasswordFor, Prompter, Question, Scope};
use crate::check::escape as visible;
use crate::exec::sealed_memfd;
use crate::safe::Policy;
use serde::Deserialize;
use serde_json::json;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::Duration;
use zeroize::Zeroizing;

const WINDOW: &str = include_str!("../../assets/ask.qml");
/// Where the request goes in `WINDOW`.
const REQUEST: &str = "null // AZUKARI-REQUEST";
/// A folder nobody but root can create. A window that reads the operator's own folders
/// can be told by a file there what to show and, for Qt's `qml`, what to answer.
const NO_FOLDER: &str = "/nonexistent";
/// Longer than any client waits (Claude Code 30 s, Zeo 60 s): a late yes still counts, for
/// the next try.
const ANSWER_TIME: Duration = Duration::from_secs(120);

const QML: [&str; 4] = [
    "/usr/bin/qml6",
    "/usr/lib/qt6/bin/qml",
    "/usr/lib64/qt6/bin/qml",
    "/usr/bin/qml-qt6",
];
const PINENTRY: [&str; 6] = [
    "/usr/bin/pinentry-qt",
    "/usr/bin/pinentry-qt6",
    "/usr/bin/pinentry-qt5",
    "/usr/bin/pinentry-gnome3",
    "/usr/bin/pinentry-gtk",
    "/usr/bin/pinentry-gtk-2",
];

/// What a window needs to reach the operator's screen and look like the rest of it.
/// Nothing that makes a program load code is here.
pub const SCREEN_ENVIRONMENT: [&str; 18] = [
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LANGUAGE",
    "LC_ALL",
    "LC_MESSAGES",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "XDG_RUNTIME_DIR",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_TYPE",
    "DBUS_SESSION_BUS_ADDRESS",
    "KDE_SESSION_VERSION",
];

pub fn screen_environment() -> Vec<(OsString, OsString)> {
    SCREEN_ENVIRONMENT
        .iter()
        .filter_map(|name| Some((OsString::from(name), std::env::var_os(name)?)))
        .chain([(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))])
        .collect()
}

#[derive(Debug, Default)]
pub struct Screen;

impl Prompter for Screen {
    fn password(&self, what: &PasswordFor) -> Result<Option<Zeroizing<String>>, String> {
        ask_password(&program(&PINENTRY, "pinentry with a window")?, what)
    }

    fn approve(&self, question: &Question) -> Result<Option<Decision>, String> {
        ask_approval(&program(&QML, "Qt's qml6")?, question)
    }
}

fn program(places: &[&str], name: &str) -> Result<PathBuf, String> {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_none() {
        return Err(
            "the agent has no screen to ask on; run azukari lock, then try again \
                    from the desktop"
                .to_owned(),
        );
    }
    places
        .iter()
        .map(Path::new)
        .find(|path| path.is_file())
        .map(Path::to_owned)
        .ok_or_else(|| format!("{name} is not installed"))
}

fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .env_clear()
        .envs(screen_environment())
        .env("HOME", NO_FOLDER)
        // They start nothing themselves. KDE's libraries would: a dialog of `kdialog`, in
        // front of the question, about a settings folder they cannot write to.
        .env("PATH", NO_FOLDER)
        .current_dir("/");
    for name in [
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
    ] {
        command.env(name, NO_FOLDER);
    }
    // X11 looks for it in the home folder, which the window does not have.
    if std::env::var_os("XAUTHORITY").is_none()
        && let Some(home) = std::env::var_os("HOME")
    {
        command.env("XAUTHORITY", Path::new(&home).join(".Xauthority"));
    }
    command
}

/// Both ends of a conversation with a window. A socket and not a pipe: any process of the
/// same user can open a pipe through `/proc/<pid>/fd`, to read a password or to write an
/// answer, and the kernel opens no socket that way.
fn line_to_window() -> Result<(UnixStream, Stdio), String> {
    let (ours, theirs) = UnixStream::pair().map_err(|e| e.to_string())?;
    Ok((ours, Stdio::from(OwnedFd::from(theirs))))
}

/// `WINDOW` with the request in it. JSON is JavaScript too; the escapes keep every
/// character that could end a line or hide text out of the program.
fn window_text(request: &serde_json::Value) -> Result<String, String> {
    use std::fmt::Write as _;
    let mut json = String::new();
    for c in request.to_string().chars() {
        if c.is_ascii() {
            json.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                // Writing to a String cannot fail.
                let _ = write!(json, "\\u{unit:04x}");
            }
        }
    }
    let (before, after) = WINDOW
        .split_once(REQUEST)
        .ok_or("the window has no place for the request")?;
    Ok(format!("{before}({json}){after}"))
}

fn random_word() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    rustix::rand::getrandom(&mut bytes, rustix::rand::GetRandomFlags::empty())
        .map_err(|e| e.to_string())?;
    Ok(format!("azukari-{:032x}:", u128::from_le_bytes(bytes)))
}

#[derive(Deserialize)]
struct WindowAnswer {
    release: Vec<usize>,
    lasts: String,
}

#[expect(
    clippy::disallowed_methods,
    reason = "a window of the agent; no MCP pipe here"
)]
fn ask_approval(qml: &Path, question: &Question) -> Result<Option<Decision>, String> {
    let nonce = random_word()?;
    let request = json!({
        "nonce": nonce,
        "seconds": ANSWER_TIME.as_secs(),
        "program": visible(&question.program),
        "folder": visible(&question.folder),
        "items": question.items.iter().map(row).collect::<Vec<_>>(),
    });
    // From memory, so that no file on disk decides what the window shows.
    // The request is in it too: a command line is there for every user to read.
    let window =
        sealed_memfd("window", window_text(&request)?.as_bytes()).map_err(|e| e.to_string())?;
    rustix::io::fcntl_setfd(&window, rustix::io::FdFlags::empty()).map_err(|e| e.to_string())?;
    let (output, theirs) = line_to_window()?;
    let started = command(qml)
        // The built-in configuration, never one found in a folder.
        .args(["-c", "default"])
        .arg(format!("/proc/self/fd/{}", window.as_raw_fd()))
        // A cached compilation in the home folder would run instead of the text above.
        .env("QML_DISABLE_DISK_CACHE", "1")
        .env("QT_LOGGING_RULES", "qml.debug=true;js.debug=true")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(theirs)
        .spawn();
    drop(window);
    let mut child = started.map_err(|e| format!("the window did not start: {e}"))?;
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let mut last = String::new();
        for line in BufReader::new(output.take(1024 * 1024)).lines() {
            let Ok(line) = line else { break };
            if let Some((_, answer)) = line.split_once(&nonce) {
                let _ = send.send(Ok(answer.to_owned()));
                return;
            }
            last = line;
        }
        let _ = send.send(Err(last));
    });
    let answer = receive.recv_timeout(ANSWER_TIME + Duration::from_secs(10));
    end(&mut child);
    match answer {
        Ok(Ok(text)) => {
            let answer: WindowAnswer =
                serde_json::from_str(&text).map_err(|_| "the window answered nonsense")?;
            if answer.release.is_empty() {
                return Ok(None);
            }
            let scope = match answer.lasts.as_str() {
                "session" => Scope::Session,
                "hour" => Scope::Hour,
                _ => Scope::Once,
            };
            Ok(Some(Decision {
                released: answer.release,
                scope,
            }))
        }
        Ok(Err(last)) => Err(format!("the window ended without an answer: {last}")),
        Err(_) => Ok(None),
    }
}

fn row(item: &Item) -> serde_json::Value {
    let mut warnings = Vec::new();
    if let Some(package) = &item.unpinned {
        warnings.push(format!(
            "{package} has no exact version: this would also approve whatever is published next"
        ));
    }
    if !item.loaders.is_empty() {
        warnings.push(format!(
            "{} can make this command run other code",
            item.loaders.join(", ")
        ));
    }
    let note = match item.policy {
        Policy::Session => "",
        Policy::Project => "Remembered for this folder and command",
        Policy::Each => "Asked every time",
        Policy::EachPassword => "Asked every time, with the password",
    };
    json!({
        "name": item.reference.strip_prefix("secret://").unwrap_or(&item.reference),
        "command": visible(&item.command),
        "note": note,
        "warning": visible(&warnings.join(". ")),
    })
}

#[expect(
    clippy::disallowed_methods,
    reason = "a window of the agent; no MCP pipe here"
)]
fn ask_password(pinentry: &Path, what: &PasswordFor) -> Result<Option<Zeroizing<String>>, String> {
    let (title, text, prompt, repeat) = match what {
        PasswordFor::Create => (
            "New safe",
            "Choose the password of azukari's new safe.\nNobody can recover it for you: keep a \
             copy with your other important passwords."
                .to_owned(),
            "Password:",
            true,
        ),
        PasswordFor::Open { wrong } => (
            "Open the safe",
            wrong.map_or_else(
                || "Password of azukari's safe.".to_owned(),
                |left| format!("Wrong password. Tries left: {left}."),
            ),
            "Password:",
            false,
        ),
        PasswordFor::Confirm { references } => (
            "Confirm",
            format!(
                "The safe's password, to release {}.",
                references.join(" and ")
            ),
            "Password:",
            false,
        ),
        PasswordFor::NewValue { reference } => (
            "New value",
            format!("The value to keep as {reference}."),
            "Value:",
            false,
        ),
    };
    let (input, theirs) = line_to_window()?;
    let (output, their_answers) = line_to_window()?;
    let mut child = command(pinentry)
        .stdin(theirs)
        .stdout(their_answers)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("pinentry did not start: {e}"))?;
    let mut talk = Assuan { input, output };
    let result = (|| {
        talk.answer()?;
        talk.say(&format!("SETTITLE azukari: {}", escape(title)))?;
        talk.say(&format!("SETDESC {}", escape(&text)))?;
        talk.say(&format!("SETPROMPT {prompt}"))?;
        // Without it, a password left on screen holds every later request.
        let _ = talk.say(&format!("SETTIMEOUT {}", ANSWER_TIME.as_secs()));
        if repeat {
            talk.say("SETREPEAT Again:")?;
            talk.say("SETREPEATERROR The two are not equal")?;
        }
        talk.say("GETPIN")
    })();
    end(&mut child);
    match result {
        Ok(value) => Ok(value.filter(|value| !value.is_empty())),
        // GPG's codes: 99 cancelled, 62 timed out. The upper bits name the source.
        Err(Talk::Refused(code)) if matches!(code & 0xffff, 62 | 99 | 114) => Ok(None),
        Err(Talk::Refused(code)) => Err(format!("pinentry refused: {code}")),
        Err(Talk::Broken(detail)) => Err(format!("pinentry: {detail}")),
    }
}

enum Talk {
    Refused(u32),
    Broken(String),
}

/// The line protocol of GPG's helpers.
struct Assuan<I, O> {
    input: I,
    output: O,
}

impl<I: Write, O: Read> Assuan<I, O> {
    fn say(&mut self, line: &str) -> Result<Option<Zeroizing<String>>, Talk> {
        self.input
            .write_all(format!("{line}\n").as_bytes())
            .and_then(|()| self.input.flush())
            .map_err(|e| Talk::Broken(e.to_string()))?;
        self.answer()
    }

    /// Up to `OK` or `ERR`; the data in between.
    fn answer(&mut self) -> Result<Option<Zeroizing<String>>, Talk> {
        let mut data: Option<Zeroizing<Vec<u8>>> = None;
        loop {
            let line = self.line()?;
            if line.as_slice() == b"OK" || line.starts_with(b"OK ") {
                return data
                    .map(|bytes| {
                        std::str::from_utf8(&bytes)
                            .map(|text| Zeroizing::new(text.to_owned()))
                            .map_err(|_| Talk::Broken("the answer is not text".to_owned()))
                    })
                    .transpose();
            }
            if let Some(rest) = line.strip_prefix(b"ERR ") {
                let code = std::str::from_utf8(rest)
                    .ok()
                    .and_then(|text| text.split(' ').next()?.parse().ok());
                return Err(Talk::Refused(code.unwrap_or(0)));
            }
            if let Some(rest) = line.strip_prefix(b"D ") {
                let kept = data.get_or_insert_with(|| Zeroizing::new(Vec::with_capacity(8192)));
                unescape(rest, kept);
            }
        }
    }

    /// Byte by byte: a buffered reader would keep a copy of the password.
    fn line(&mut self) -> Result<Zeroizing<Vec<u8>>, Talk> {
        let mut line = Zeroizing::new(Vec::with_capacity(4096));
        let mut byte = [0u8; 1];
        loop {
            match self.output.read(&mut byte) {
                Ok(0) => return Err(Talk::Broken("it ended".to_owned())),
                Ok(_) if byte[0] == b'\n' => return Ok(line),
                Ok(_) if line.len() < 4096 => line.push(byte[0]),
                Ok(_) => return Err(Talk::Broken("a line is too long".to_owned())),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(Talk::Broken(error.to_string())),
            }
        }
    }
}

fn escape(text: &str) -> String {
    text.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

fn unescape(bytes: &[u8], out: &mut Vec<u8>) {
    let mut rest = bytes;
    while let Some((&first, tail)) = rest.split_first() {
        let code = (first == b'%')
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        if let Some(byte) = code {
            out.push(byte);
            rest = &tail[2..];
        } else {
            out.push(first);
            rest = tail;
        }
    }
}

fn end(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
#[path = "screen_tests.rs"]
mod tests;
