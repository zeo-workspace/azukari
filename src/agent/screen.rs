//! The agent's windows: the password (`pinentry.rs`), the approval and the confirmation of
//! a change (`dialog.rs`). All are other programs with a short, explicit environment,
//! started from fixed places and without the operator's folders.

use super::dialog::{Toolkit, ask_approval, ask_change};
use super::peer::Process;
use super::pinentry::ask_password;
use super::window::{Change, Decision, PasswordFor, Prompter, Question};
use std::ffi::OsString;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use zeroize::Zeroizing;

/// A folder nobody but root can create. A window that reads the operator's own folders
/// can be told by a file there what to show and, for Qt's `qml`, what to answer.
const NO_FOLDER: &str = "/nonexistent";
/// Longer than any client waits (Claude Code 30 s, Zeo 60 s): a late yes still counts, for
/// the next try.
pub const ANSWER_TIME: Duration = Duration::from_mins(2);

const QML: [&str; 4] = [
    "/usr/bin/qml6",
    "/usr/lib/qt6/bin/qml",
    "/usr/lib64/qt6/bin/qml",
    "/usr/bin/qml-qt6",
];
const GJS: [&str; 1] = ["/usr/bin/gjs"];
const PINENTRY_QT: [&str; 3] = [
    "/usr/bin/pinentry-qt",
    "/usr/bin/pinentry-qt6",
    "/usr/bin/pinentry-qt5",
];
const PINENTRY_GTK: [&str; 3] = [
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
    fn password(
        &self,
        _: Process,
        what: &PasswordFor,
    ) -> Result<Option<Zeroizing<String>>, String> {
        has_screen()?;
        let mut places = [PINENTRY_QT, PINENTRY_GTK];
        if prefers_gtk() {
            places.reverse();
        }
        let pinentry = installed(places.as_flattened())
            .ok_or("pinentry with a window (pinentry-qt or pinentry-gnome3) is not installed")?;
        ask_password(&pinentry, what)
    }

    fn approve(&self, question: &Question) -> Result<Option<Decision>, String> {
        let (toolkit, program) = dialogs()?;
        ask_approval(toolkit, &program, question)
    }

    fn confirm(&self, change: &Change) -> Result<bool, String> {
        let (toolkit, program) = dialogs()?;
        ask_change(toolkit, &program, change)
    }
}

/// Kirigami's window on Plasma, GTK's on GNOME; elsewhere, or when the usual one is
/// missing, whichever is there.
fn dialogs() -> Result<(Toolkit, PathBuf), String> {
    has_screen()?;
    let mut known = [(Toolkit::Kirigami, &QML[..]), (Toolkit::Gtk, &GJS[..])];
    if prefers_gtk() {
        known.reverse();
    }
    known
        .into_iter()
        .find_map(|(toolkit, places)| Some((toolkit, installed(places)?)))
        .ok_or_else(|| "neither Qt's qml6 nor GNOME's gjs is installed".to_owned())
}

fn has_screen() -> Result<(), String> {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_none() {
        return Err(
            "the agent has no screen to ask on; run azukari lock, then try again \
                    from the desktop"
                .to_owned(),
        );
    }
    Ok(())
}

fn prefers_gtk() -> bool {
    is_gtk_desktop(&std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default())
}

/// `XDG_CURRENT_DESKTOP` is a list, as `ubuntu:GNOME`.
fn is_gtk_desktop(names: &str) -> bool {
    names.split(':').any(|name| {
        [
            "GNOME",
            "Unity",
            "X-Cinnamon",
            "Budgie",
            "MATE",
            "XFCE",
            "Pantheon",
        ]
        .iter()
        .any(|known| name.eq_ignore_ascii_case(known))
    })
}

fn installed(places: &[&str]) -> Option<PathBuf> {
    places
        .iter()
        .map(Path::new)
        .find(|path| path.is_file())
        .map(Path::to_owned)
}

pub fn command(program: &Path) -> Command {
    let mut command = super::helper::command(program);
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
pub fn line_to_window() -> Result<(UnixStream, Stdio), String> {
    let (ours, theirs) = UnixStream::pair().map_err(|e| e.to_string())?;
    Ok((ours, Stdio::from(OwnedFd::from(theirs))))
}

pub fn end(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_desktop_gets_its_own_window() {
        for (names, gtk) in [
            ("KDE", false),
            ("", false),
            ("sway", false),
            ("GNOME", true),
            ("ubuntu:GNOME", true),
        ] {
            assert_eq!(is_gtk_desktop(names), gtk, "{names}");
        }
    }

    #[test]
    fn a_window_is_told_nothing_that_loads_code() {
        for name in SCREEN_ENVIRONMENT {
            assert!(!name.starts_with("LD_") && !name.starts_with("QT_") && !name.contains("GTK"));
        }
    }
}
