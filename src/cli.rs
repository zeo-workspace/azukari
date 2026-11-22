//! Argument and settings parsing (stub).
use crate::log::Level;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Mode {
    Exec { fds: Vec<OsString>, command: Vec<OsString> },
    Headers(Vec<OsString>),
    Check { json: bool, files: Vec<PathBuf> },
    Help,
    Version,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum UsageError {
    NoCommand,
    UnknownOption(String),
    MissingValue(&'static str),
    EmptyHeaders,
    BadFdName(String),
    BadSetting { name: &'static str, reason: &'static str },
}

impl UsageError {
    pub fn code(&self) -> &'static str { unimplemented!() }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Settings { pub timeout: Duration, pub log_level: Level }

pub fn parse(_args: impl IntoIterator<Item = OsString>) -> Result<Mode, UsageError> { unimplemented!() }
pub fn settings_from(_get: impl Fn(&str) -> Option<OsString>) -> Result<Settings, UsageError> { unimplemented!() }

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
