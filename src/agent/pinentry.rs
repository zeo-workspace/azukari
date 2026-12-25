//! The password window: pinentry, the program GPG uses, spoken to in its own line protocol.

use super::screen::{ANSWER_TIME, command, end, line_to_window};
use super::window::PasswordFor;
use crate::check::escape as visible;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use zeroize::Zeroizing;

/// The title, the text, the word beside the field, and whether to type it twice.
pub fn words(what: &PasswordFor) -> (&'static str, String, &'static str, bool) {
    match what {
        PasswordFor::Create => (
            "New safe",
            "Choose the password of azukari's new safe.\nNobody can recover it for you: keep a \
             copy with your other important passwords."
                .to_owned(),
            "Password:",
            true,
        ),
        PasswordFor::Open {
            wrong,
            folder,
            names,
            new_projects,
            attaches,
        } => {
            let mut lines = vec![first_line(*wrong)];
            if !names.is_empty() {
                lines.push(format!("For: {}", visible(&names.join(", "))));
            }
            for folder in new_projects {
                let folder = visible(&folder.display().to_string());
                lines.push(format!("To make the safe of a new project: {folder}"));
            }
            if let Some(folder) = folder.as_ref().filter(|_| new_projects.is_empty()) {
                lines.push(format!("In: {}", visible(&folder.display().to_string())));
            }
            if let Some(program) = attaches {
                lines.push(attached(program));
            }
            ("Open the safe", lines.join("\n"), "Password:", false)
        }
        PasswordFor::Confirm { what } => (
            "Confirm",
            format!("The safe's password, to {}.", visible(what)),
            "Password:",
            false,
        ),
        PasswordFor::Attach { program, wrong } => (
            "Let an application ask",
            format!("{}\n{}", first_line(*wrong), attached(program)),
            "Password:",
            false,
        ),
        PasswordFor::NewValue { name } => (
            "New value",
            format!("The value to keep as {}.", visible(name)),
            "Value:",
            false,
        ),
    }
}

fn first_line(wrong: Option<u8>) -> String {
    match wrong {
        None => "Password of azukari's safe.".to_owned(),
        Some(left) => format!("Wrong password. Tries left: {left}."),
    }
}

/// What the password lets an application do.
fn attached(program: &str) -> String {
    format!(
        "From now on {0} itself asks you before a command it starts gets a secret, and passes \
         on your answer. Until {0} is closed.",
        visible(program)
    )
}

#[expect(
    clippy::disallowed_methods,
    reason = "a window of the agent; no MCP pipe here"
)]
pub fn ask_password(
    pinentry: &Path,
    what: &PasswordFor,
) -> Result<Option<Zeroizing<String>>, String> {
    let (title, text, prompt, repeat) = words(what);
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

#[cfg(test)]
#[path = "pinentry_tests.rs"]
mod tests;
