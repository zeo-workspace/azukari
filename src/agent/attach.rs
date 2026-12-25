//! `azukari attach`: a seat for the application that started it, which shows azukari's
//! questions in its own window. JSON lines: questions on stdout, answers on stdin.

use super::client::{CallError, Connection, Paths};
use super::seat::FromSeat;
use super::wire::{self, Call, Lines, Reply};
use crate::log::{Level, Logger};
use serde_json::json;
use std::io::{BufRead, Error, Write};
use std::os::unix::net::UnixStream;

/// Until the application closes stdin or the agent ends. The exit code.
pub fn run(paths: Option<&Paths>, mut stdout: impl Write, logger: &Logger) -> u8 {
    let result = seat(paths).and_then(|lines| pass_on(lines, &mut stdout));
    match result {
        Ok(()) => 0,
        Err(error) => {
            let detail = error.to_string();
            logger.log(Level::Error, "not_attached", json!({"detail": detail}));
            2
        }
    }
}

fn seat(paths: Option<&Paths>) -> Result<Lines<UnixStream>, Error> {
    let paths = paths.ok_or_else(|| Error::other("HOME and XDG_RUNTIME_DIR must be set"))?;
    if paths.safe.symlink_metadata().is_err() {
        return Err(Error::other("there is no safe yet"));
    }
    let failed = |error| match error {
        CallError::NotRunning => Error::other("the agent is not running"),
        CallError::Io(error) => error,
    };
    let mut agent = Connection::new(paths, true).map_err(failed)?;
    match agent.ask(&Call::Attach).map_err(failed)? {
        Reply::Done(true) => agent.into_lines(),
        Reply::Done(false) => Err(Error::other("the operator did not allow it")),
        Reply::Refused { detail, .. } => Err(Error::other(detail)),
        _ => Err(Error::other("the agent answered another question")),
    }
}

fn pass_on(mut lines: Lines<UnixStream>, stdout: &mut impl Write) -> Result<(), Error> {
    writeln!(stdout, "{}", json!({"attached": true}))?;
    stdout.flush()?;
    let answers = lines.stream.try_clone()?;
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            // Only answers: the rest of what the agent does is not for an application.
            match serde_json::from_str(&line) {
                Ok(answer @ FromSeat::Answer { .. }) => {
                    if wire::send_json(&answers, &answer).is_err() {
                        break;
                    }
                }
                _ => break,
            }
        }
        let _ = answers.shutdown(std::net::Shutdown::Both);
    });
    // Its end is how this ends.
    while let Ok((line, _)) = lines.receive() {
        stdout.write_all(&line)?;
        stdout.write_all(b"\n")?;
        stdout.flush()?;
    }
    Ok(())
}
