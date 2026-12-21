//! `init`, `open`, `lock`, `status` and `add`: the operator's own commands.

use super::client::{CallError, Paths, call};
use super::wire::{Call, Reply, WireStatus};
use crate::check::escape;
use crate::log::{Level, Logger};
use crate::reference;
use crate::safe::Policy;
use serde_json::json;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use zeroize::Zeroizing;

/// The longest value `add --stdin` takes.
const MAX_VALUE: u64 = 512 * 1024;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Command {
    Init,
    Open,
    Lock,
    Status { json: bool },
    Add(Add),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Add {
    pub reference: OsString,
    pub policy: Option<Policy>,
    pub replace: bool,
    /// The value comes from stdin instead of the window.
    pub stdin: bool,
}

/// The exit code, and what to print.
pub fn run(command: &Command, paths: Option<&Paths>, logger: &Logger) -> (u8, String) {
    let fail = |reason: &str, detail: &str| {
        logger.log(
            Level::Error,
            "not_done",
            json!({"reason": reason, "detail": detail}),
        );
        (2, String::new())
    };
    let Some(paths) = paths else {
        return fail("no_place", "HOME and XDG_RUNTIME_DIR must be set");
    };
    let request = match command {
        Command::Init => Call::Create,
        Command::Open => Call::Open,
        Command::Lock => Call::Lock,
        Command::Status { .. } => Call::Status,
        Command::Add(add) => match store_call(add) {
            Ok(request) => request,
            Err((reason, detail)) => return fail(reason, &detail),
        },
    };
    let starts = !matches!(command, Command::Lock | Command::Status { .. });
    match (command, call(paths, request, starts)) {
        (Command::Status { json }, Ok(Reply::Status(status))) => {
            (0, status_text(Some(&status), *json, paths))
        }
        (Command::Status { json }, Err(CallError::NotRunning)) => {
            (0, status_text(None, *json, paths))
        }
        (Command::Lock, Err(CallError::NotRunning)) => (0, "Nothing was open.\n".to_owned()),
        (_, Ok(Reply::Done(true))) => (0, done_text(command, paths)),
        (_, Ok(Reply::Done(false))) => fail("cancelled", "the window was cancelled"),
        (_, Ok(Reply::Refused { code, detail })) => fail(&code, &detail),
        (_, Ok(_)) => fail("agent", "the agent answered another question"),
        (_, Err(CallError::NotRunning)) => fail("agent", "the agent is not running"),
        (_, Err(CallError::Io(error))) => fail("agent", &error.to_string()),
    }
}

fn store_call(add: &Add) -> Result<Call, (&'static str, String)> {
    // The argument is not echoed: it may be a key pasted by mistake.
    let reference = reference::parse_bytes(add.reference.as_bytes())
        .map_err(|error| ("malformed_reference", error.code().to_owned()))?;
    let value = if add.stdin {
        let mut text = Zeroizing::new(String::with_capacity(8192));
        std::io::stdin()
            .take(MAX_VALUE + 1)
            .read_to_string(&mut text)
            .map_err(|error| ("stdin", error.to_string()))?;
        if text.len() as u64 > MAX_VALUE {
            return Err(("stdin", "the value is longer than 512 KiB".to_owned()));
        }
        // `echo` and most files end in a line break that is not part of the key.
        let end = text.strip_suffix('\n').unwrap_or(&text);
        Some(end.strip_suffix('\r').unwrap_or(end).to_owned())
    } else {
        None
    };
    Ok(Call::Store {
        reference: reference.to_string(),
        value,
        policy: add.policy.map(|policy| policy.word().to_owned()),
        replace: add.replace,
    })
}

fn done_text(command: &Command, paths: &Paths) -> String {
    match command {
        Command::Init => format!(
            "The safe is at {}.\nKeep a copy of the file and its password: without either, the \
             keys are gone.\n",
            escape(&paths.safe.display().to_string())
        ),
        Command::Open => "The safe is open.\n".to_owned(),
        Command::Lock => "The safe is closed and every approval is revoked.\n".to_owned(),
        Command::Add(_) => "Stored.\n".to_owned(),
        Command::Status { .. } => String::new(),
    }
}

fn status_text(status: Option<&WireStatus>, json: bool, paths: &Paths) -> String {
    let exists = paths.safe.symlink_metadata().is_ok();
    if json {
        let mut text = json!({
            "safe": paths.safe.display().to_string(),
            "exists": exists,
            "running": status.is_some(),
            "status": status,
        })
        .to_string();
        text.push('\n');
        return text;
    }
    let mut text = match (exists, status) {
        (false, _) => {
            "No safe. Keys come from the keyring; azukari init creates a safe.\n".to_owned()
        }
        (true, Some(status)) if status.open => format!(
            "Open: {} secrets, closes in {}.\n",
            status.secrets,
            time(status.closes_in_s)
        ),
        (true, _) => "Closed. It opens when a key is needed, or with azukari open.\n".to_owned(),
    };
    let approvals = status
        .map(|status| status.approvals.as_slice())
        .unwrap_or_default();
    if !approvals.is_empty() {
        text.push_str("\nApproved now:\n");
    }
    for one in approvals {
        // Writing to a String cannot fail.
        let _ = writeln!(
            text,
            "  {}  {} left\n    {} in {}\n    {}",
            one.reference,
            time(one.left_s),
            escape(&one.session),
            escape(&one.folder),
            escape(&one.command)
        );
    }
    text
}

fn time(seconds: u64) -> String {
    let minutes = seconds.div_ceil(60);
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::wire::WireApproval;

    #[test]
    fn minutes_round_up_and_carry_into_the_hour() {
        for (seconds, text) in [
            (0, "0 min"),
            (1, "1 min"),
            (3_541, "1 h 0 min"),
            (3_600, "1 h 0 min"),
            (3_601, "1 h 1 min"),
            (8 * 3600 - 5, "8 h 0 min"),
        ] {
            assert_eq!(time(seconds), text, "{seconds}");
        }
    }

    #[test]
    fn status_shows_what_can_be_released_without_asking() {
        let paths = Paths {
            safe: "/".into(),
            socket: "/s".into(),
            log: "/l".into(),
        };
        let status = WireStatus {
            open: true,
            secrets: 4,
            closes_in_s: 3_700,
            approvals: vec![WireApproval {
                reference: "secret://svc/key".into(),
                session: "zeo\u{1b}".into(),
                folder: "/work".into(),
                command: "npx server".into(),
                left_s: 59,
            }],
        };
        let text = status_text(Some(&status), false, &paths);
        assert_eq!(
            text,
            "Open: 4 secrets, closes in 1 h 2 min.\n\nApproved now:\n  secret://svc/key  1 min left\n    \
             zeo\\u{1b} in /work\n    npx server\n"
        );
        assert!(status_text(None, false, &paths).starts_with("Closed."));
        let nowhere = Paths {
            safe: "/no/such/file".into(),
            ..paths
        };
        assert!(status_text(None, false, &nowhere).starts_with("No safe."));
        assert!(status_text(None, true, &nowhere).contains("\"exists\":false"));
    }
}
