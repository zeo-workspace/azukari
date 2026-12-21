//! `get REF`: one value on stdout, byte for byte, for a program that reads it from a pipe
//! (`GH_TOKEN=$(azukari get secret://github/pat) gh …`).
//!
//! Only into a pipe or a socket. A terminal keeps it on screen and in the scrollback, and
//! a regular file is the plain text on disk azukari exists to avoid.

use crate::log::{Level, Logger};
use crate::reference;
use crate::resolve::{elapsed_ms, lookup};
use crate::store::{SecretStore, SecretValue};
use rustix::fs::FileType;
use serde_json::json;
use std::ffi::OsStr;
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::time::{Duration, Instant};

/// Whether a value may be written to `fd`.
pub fn is_private_output(fd: impl AsFd) -> bool {
    rustix::fs::fstat(fd).is_ok_and(|stat| {
        matches!(
            FileType::from_raw_mode(stat.st_mode),
            FileType::Fifo | FileType::Socket
        )
    })
}

pub fn log_output_refused(logger: &Logger) {
    logger.log(
        Level::Error,
        "output_refused",
        json!({"hint": "get writes only to a pipe: NAME=$(azukari get REF), or azukari get REF | command"}),
    );
}

/// The value, or `None` after logging why there is none.
pub async fn get<S: SecretStore>(
    argument: &OsStr,
    store: &S,
    timeout: Duration,
    logger: &Logger,
) -> Option<SecretValue> {
    let reference = match reference::parse_bytes(argument.as_bytes()) {
        Ok(reference) => reference,
        Err(error) => {
            // The argument is not echoed: it may be a key pasted by mistake.
            logger.log(
                Level::Error,
                "malformed_reference",
                json!({"reason": error.code(), "hint": "expected secret://SERVICE/ACCOUNT"}),
            );
            return None;
        }
    };
    store.prepare(std::slice::from_ref(&reference)).await;
    let started = Instant::now();
    let result = lookup(store, &reference, timeout).await;
    logger.log(
        Level::Info,
        "resolve",
        json!({"ref": reference.redacted(), "ok": result.is_ok(), "ms": elapsed_ms(started)}),
    );
    result
        .map_err(|reason| {
            logger.log(
                Level::Error,
                "unresolved",
                json!({"ref": reference.redacted(), "reason": reason.code(), "detail": reason.detail()}),
            );
        })
        .ok()
}

#[cfg(test)]
#[path = "get_tests.rs"]
mod tests;
