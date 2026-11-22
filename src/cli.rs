//! Arguments and settings. Hand-written: five modes and two options do not need a
//! parser crate.
//!
//! ```text
//! azukari [--fd NAME]... [--] COMMAND [ARG]...
//! azukari --headers NAME=VALUE...
//! azukari check [--json] [FILE]...
//! azukari --help | --version
//! ```

use crate::log::Level;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
/// Above this a "timeout" stops protecting the MCP client from a hung spawn.
const MAX_TIMEOUT_SECS: f64 = 300.0;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Mode {
    Exec {
        names: Vec<OsString>,
        fds: Vec<OsString>,
        command: Vec<OsString>,
    },
    Headers(Vec<OsString>),
    Check {
        json: bool,
        names: Vec<OsString>,
        files: Vec<PathBuf>,
    },
    Help,
    Version,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum UsageError {
    NoCommand,
    UnknownOption {
        arg: usize,
    },
    MissingValue(&'static str),
    EmptyHeaders,
    BadName {
        arg: usize,
    },
    DuplicateName {
        arg: usize,
    },
    BadSetting {
        name: &'static str,
        reason: &'static str,
    },
}

impl UsageError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoCommand => "no_command",
            Self::UnknownOption { .. } => "unknown_option",
            Self::MissingValue(_) => "missing_value",
            Self::EmptyHeaders => "no_headers",
            Self::BadName { .. } => "bad_name",
            Self::DuplicateName { .. } => "duplicate_name",
            Self::BadSetting { .. } => "bad_setting",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Settings {
    pub timeout: Duration,
    pub log_level: Level,
    pub allow_plain_session: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Invocation {
    pub mode: Mode,
    pub allow_plain_session: bool,
}

/// Red stub wrapper.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Invocation, UsageError> {
    parse_old(args).map(|mode| Invocation {
        mode,
        allow_plain_session: false,
    })
}

fn parse_old(args: impl IntoIterator<Item = OsString>) -> Result<Mode, UsageError> {
    let mut args = args.into_iter().peekable();
    if args.peek().is_some_and(|first| first == "check") {
        args.next();
        return parse_check(args);
    }
    let mut fds = Vec::new();
    while let Some(arg) = args.next() {
        let Some(text) = arg.to_str() else {
            // Not UTF-8, so not one of ours: it starts the command.
            return exec_mode(fds, std::iter::once(arg).chain(args).collect());
        };
        match text {
            "--" => return exec_mode(fds, args.collect()),
            "-h" | "--help" => return Ok(Mode::Help),
            "-V" | "--version" => return Ok(Mode::Version),
            "--headers" => {
                let specs: Vec<OsString> = args.collect();
                if specs.is_empty() {
                    return Err(UsageError::EmptyHeaders);
                }
                return Ok(Mode::Headers(specs));
            }
            "--fd" => {
                let name = args.next().ok_or(UsageError::MissingValue("--fd"))?;
                fds.push(fd_name(name)?);
            }
            _ if text.starts_with("--fd=") => {
                fds.push(fd_name(OsString::from(&text["--fd=".len()..]))?);
            }
            _ if text.starts_with('-') => return Err(UsageError::UnknownOption { arg: 0 }),
            _ => return exec_mode(fds, std::iter::once(arg).chain(args).collect()),
        }
    }
    Err(UsageError::NoCommand)
}

fn exec_mode(fds: Vec<OsString>, command: Vec<OsString>) -> Result<Mode, UsageError> {
    if command.is_empty() {
        return Err(UsageError::NoCommand);
    }
    Ok(Mode::Exec {
        names: vec![],
        fds,
        command,
    })
}

fn parse_check(args: impl Iterator<Item = OsString>) -> Result<Mode, UsageError> {
    let mut json = false;
    let mut files = Vec::new();
    let mut options_done = false;
    for arg in args {
        match arg.to_str() {
            Some("--") if !options_done => options_done = true,
            Some("--json") if !options_done => json = true,
            Some(text) if !options_done && text.starts_with('-') => {
                return Err(UsageError::UnknownOption { arg: 0 });
            }
            _ => files.push(PathBuf::from(arg)),
        }
    }
    Ok(Mode::Check {
        json,
        names: vec![],
        files,
    })
}

/// `--fd NAME` names an environment variable, so it follows POSIX's portable names.
fn fd_name(name: OsString) -> Result<OsString, UsageError> {
    let valid = name.to_str().is_some_and(|text| {
        let mut bytes = text.bytes();
        bytes
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
    });
    if valid {
        Ok(name)
    } else {
        let _ = name;
        Err(UsageError::BadName { arg: 0 })
    }
}

/// Reads `AZUKARI_TIMEOUT` (seconds, decimals allowed) and `AZUKARI_LOG`. A value that
/// does not parse is an error rather than a silent default: a typo in a timeout should
/// not turn into a five-second hang or a lost diagnostic.
pub fn settings_from(get: impl Fn(&str) -> Option<OsString>) -> Result<Settings, UsageError> {
    let timeout = match get("AZUKARI_TIMEOUT") {
        None => DEFAULT_TIMEOUT,
        Some(raw) => parse_timeout(&raw)?,
    };
    let log_level = match get("AZUKARI_LOG") {
        None => Level::default(),
        Some(raw) => raw
            .to_str()
            .and_then(Level::parse)
            .ok_or(UsageError::BadSetting {
                name: "AZUKARI_LOG",
                reason: "expected off, error, warn, info or debug",
            })?,
    };
    Ok(Settings {
        timeout,
        log_level,
        allow_plain_session: false,
    })
}

fn parse_timeout(raw: &std::ffi::OsStr) -> Result<Duration, UsageError> {
    let bad = UsageError::BadSetting {
        name: "AZUKARI_TIMEOUT",
        reason: "expected seconds, more than 0 and at most 300",
    };
    let text = raw.to_str().ok_or_else(|| bad.clone())?;
    // Digits and one dot only: f64's parser would also take "inf", "NaN" and "1e3".
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return Err(bad);
    }
    let seconds: f64 = text.parse().map_err(|_| bad.clone())?;
    if seconds <= 0.0 || seconds > MAX_TIMEOUT_SECS {
        return Err(bad);
    }
    Ok(Duration::from_secs_f64(seconds))
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
