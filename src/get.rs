//! `get REF`: one value on stdout, byte for byte, for a program that reads it from a pipe
//! (`GH_TOKEN=$(azukari get '[azukari:GH_TOKEN:k7m2q9x4]') gh …`).
//!
//! Only into a pipe or a socket, as `--headers` too. A terminal keeps it on screen and in
//! the scrollback, and a regular file is the plain text on disk azukari exists to avoid.

use crate::log::{Level, Logger};
use crate::reference::{self, OLD_HINT, RefError, Reference};
use crate::resolve::lookup;
use crate::store::{SecretStore, SecretValue};
use rustix::fs::FileType;
use serde_json::json;
use std::ffi::OsStr;
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;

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
        json!({"hint": "get and --headers write only to a pipe: NAME=$(azukari get REF), or azukari get REF | command"}),
    );
}

/// The value, or `None` after logging why there is none.
pub fn get<S: SecretStore>(argument: &OsStr, store: &S, logger: &Logger) -> Option<SecretValue> {
    let reference = parse_argument(argument, logger)?;
    match lookup(store, std::slice::from_ref(&reference), logger).pop() {
        Some(Ok(value)) => Some(value),
        Some(Err(reason)) => {
            logger.log(
                Level::Error,
                "unresolved",
                json!({"ref": reference.short(), "reason": reason.code(), "detail": reason.detail()}),
            );
            None
        }
        None => None,
    }
}

/// The reference a command was given, or `None` after logging why it is not one. The
/// argument is not echoed: it may be a key pasted by mistake.
pub fn parse_argument(argument: &OsStr, logger: &Logger) -> Option<Reference> {
    reference::parse_bytes(argument.as_bytes())
        .map_err(|error| {
            let hint = if error == RefError::Old {
                OLD_HINT
            } else {
                "expected '[azukari:VARIABLE:ID]', in quotes"
            };
            logger.log(
                Level::Error,
                "malformed_reference",
                json!({"reason": error.code(), "hint": hint}),
            );
        })
        .ok()
}

#[cfg(test)]
#[path = "get_tests.rs"]
mod tests;
