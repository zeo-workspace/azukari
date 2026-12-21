//! Arguments and settings. Hand-written: a dozen modes with few options each do
//! not need a parser crate.
//!
//! ```text
//! azukari [--allow-plain-session] [--env NAME]... [--fd NAME]... [--] COMMAND [ARG]...
//! azukari [--allow-plain-session] --headers NAME=VALUE...
//! azukari check [--json] [--allow-plain-session] [--env NAME]... [FILE]...
//! azukari get [--allow-plain-session] REF
//! azukari import [--apply] [--allow-plain-session] [--env NAME]... FILE
//! azukari init | open | lock | status [--json]
//! azukari add [--policy POLICY] [--replace | --stdin] REF
//! azukari agent [--background]
//! azukari --help | --version
//! ```
//!
//! Errors name an argument by its position, never by its text: a token pasted where an
//! option was expected would otherwise be copied into the MCP client's log (review L4).

use crate::agent::commands::{Add, Command};
use crate::import::Request;
use crate::log::Level;
use crate::safe::Policy;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
/// Above this a "timeout" stops protecting the MCP client from a hung spawn.
const MAX_TIMEOUT_SECS: f64 = 300.0;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Mode {
    /// `names` are `--env` variables, resolved into the environment; `fds` are `--fd`
    /// variables, resolved into a memfd. Nothing else is resolved (review H2).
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
    /// One reference, as given: it is parsed when it is looked up.
    Get(OsString),
    Import(Request),
    /// Everything about the safe that the operator does by hand.
    Safe(Command),
    /// The gatekeeper itself. `background` starts it detached and returns.
    Agent {
        background: bool,
    },
    Help,
    Version,
}

/// `arg` counts like argv: 1 is the first argument after the program name.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum UsageError {
    NoCommand,
    UnknownOption {
        arg: usize,
    },
    MissingValue(&'static str),
    EmptyHeaders,
    /// More operands than the mode takes.
    ExtraArgument {
        arg: usize,
    },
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
            Self::ExtraArgument { .. } => "extra_argument",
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
    /// From `--allow-plain-session`; the environment never sets it.
    pub allow_plain_session: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Invocation {
    pub mode: Mode,
    pub allow_plain_session: bool,
}

/// The names given with `--env` and `--fd`, each at most once across both.
#[derive(Default)]
struct Names {
    env: Vec<OsString>,
    fds: Vec<OsString>,
}

impl Names {
    fn add(&mut self, fd: bool, name: OsString, arg: usize) -> Result<(), UsageError> {
        if !name.to_str().is_some_and(is_env_name) {
            return Err(UsageError::BadName { arg });
        }
        if self.env.contains(&name) || self.fds.contains(&name) {
            return Err(UsageError::DuplicateName { arg });
        }
        if fd {
            self.fds.push(name);
        } else {
            self.env.push(name);
        }
        Ok(())
    }
}

/// `--env NAME`, `--env=NAME`, `--fd NAME`, `--fd=NAME`: whether `text` is one of them,
/// and its inline value. `Some((fd, None))` takes the value from the next argument.
fn name_option(text: &str) -> Option<(bool, Option<&str>)> {
    match text {
        "--env" => Some((false, None)),
        "--fd" => Some((true, None)),
        _ => text
            .strip_prefix("--env=")
            .map(|v| (false, Some(v)))
            .or_else(|| text.strip_prefix("--fd=").map(|v| (true, Some(v)))),
    }
}

pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Invocation, UsageError> {
    let mut args = args
        .into_iter()
        .enumerate()
        .map(|(i, a)| (i + 1, a))
        .peekable();
    let subcommand = args.peek().and_then(|(_, first)| {
        [
            "check", "get", "import", "init", "open", "lock", "status", "add", "agent",
        ]
        .into_iter()
        .find(|name| first == name)
    });
    if let Some(subcommand) = subcommand {
        args.next();
        return match subcommand {
            "check" => parse_check(args),
            "get" => parse_get(args),
            "import" => parse_import(args),
            "add" => parse_add(args),
            other => parse_plain(other, args),
        };
    }
    let mut names = Names::default();
    let mut allow_plain_session = false;
    let done = |mode| {
        Ok(Invocation {
            mode,
            allow_plain_session: false,
        })
    };
    while let Some((arg, value)) = args.next() {
        let Some(text) = value.to_str() else {
            // Not UTF-8, so not one of ours: it starts the command.
            let command = std::iter::once(value).chain(args.map(|(_, a)| a)).collect();
            return exec_mode(names, command, allow_plain_session);
        };
        if let Some((fd, inline)) = name_option(text) {
            let option = if fd { "--fd" } else { "--env" };
            let (name, at) = match inline {
                Some(name) => (OsString::from(name), arg),
                None => match args.next() {
                    Some((at, name)) => (name, at),
                    None => return Err(UsageError::MissingValue(option)),
                },
            };
            names.add(fd, name, at)?;
            continue;
        }
        match text {
            "--" => return exec_mode(names, args.map(|(_, a)| a).collect(), allow_plain_session),
            "-h" | "--help" => return done(Mode::Help),
            "-V" | "--version" => return done(Mode::Version),
            "--allow-plain-session" => allow_plain_session = true,
            "--headers" => {
                let specs: Vec<OsString> = args.map(|(_, a)| a).collect();
                if specs.is_empty() {
                    return Err(UsageError::EmptyHeaders);
                }
                return Ok(Invocation {
                    mode: Mode::Headers(specs),
                    allow_plain_session,
                });
            }
            _ if text.starts_with('-') => return Err(UsageError::UnknownOption { arg }),
            _ => {
                let command = std::iter::once(value).chain(args.map(|(_, a)| a)).collect();
                return exec_mode(names, command, allow_plain_session);
            }
        }
    }
    Err(UsageError::NoCommand)
}

fn exec_mode(
    names: Names,
    command: Vec<OsString>,
    allow_plain_session: bool,
) -> Result<Invocation, UsageError> {
    if command.is_empty() {
        return Err(UsageError::NoCommand);
    }
    Ok(Invocation {
        mode: Mode::Exec {
            names: names.env,
            fds: names.fds,
            command,
        },
        allow_plain_session,
    })
}

fn parse_check(
    mut args: impl Iterator<Item = (usize, OsString)>,
) -> Result<Invocation, UsageError> {
    let mut json = false;
    let mut allow_plain_session = false;
    let mut names = Names::default();
    let mut files = Vec::new();
    let mut options_done = false;
    while let Some((arg, value)) = args.next() {
        let text = if options_done { None } else { value.to_str() };
        match text {
            Some("--") => options_done = true,
            Some("--json") => json = true,
            Some("--allow-plain-session") => allow_plain_session = true,
            Some(option) if name_option(option).is_some_and(|(fd, _)| !fd) => {
                let (name, at) =
                    if let Some(name) = name_option(option).and_then(|(_, inline)| inline) {
                        (OsString::from(name), arg)
                    } else {
                        let (at, name) = args.next().ok_or(UsageError::MissingValue("--env"))?;
                        (name, at)
                    };
                names.add(false, name, at)?;
            }
            Some(option) if option.starts_with('-') => {
                return Err(UsageError::UnknownOption { arg });
            }
            _ => files.push(PathBuf::from(value)),
        }
    }
    Ok(Invocation {
        mode: Mode::Check {
            json,
            names: names.env,
            files,
        },
        allow_plain_session,
    })
}

/// The commands that take one option or none.
fn parse_plain(
    name: &str,
    args: impl Iterator<Item = (usize, OsString)>,
) -> Result<Invocation, UsageError> {
    let option = match name {
        "status" => Some("--json"),
        "agent" => Some("--background"),
        _ => None,
    };
    let mut given = false;
    for (arg, value) in args {
        match value.to_str() {
            Some(text) if Some(text) == option => given = true,
            Some(text) if text.starts_with('-') => return Err(UsageError::UnknownOption { arg }),
            _ => return Err(UsageError::ExtraArgument { arg }),
        }
    }
    let mode = match name {
        "init" => Mode::Safe(Command::Init),
        "open" => Mode::Safe(Command::Open),
        "lock" => Mode::Safe(Command::Lock),
        "status" => Mode::Safe(Command::Status { json: given }),
        _ => Mode::Agent { background: given },
    };
    Ok(Invocation {
        mode,
        allow_plain_session: false,
    })
}

fn parse_add(mut args: impl Iterator<Item = (usize, OsString)>) -> Result<Invocation, UsageError> {
    let bad_policy = UsageError::BadSetting {
        name: "--policy",
        reason: "expected project, session, each or each+password",
    };
    let (mut policy, mut replace, mut stdin, mut reference) = (None, false, false, None);
    while let Some((arg, value)) = args.next() {
        match value.to_str() {
            Some("--replace") => replace = true,
            Some("--stdin") => stdin = true,
            Some(text) if text == "--policy" || text.starts_with("--policy=") => {
                let word = match text.strip_prefix("--policy=") {
                    Some(word) => OsString::from(word),
                    None => args.next().ok_or(UsageError::MissingValue("--policy"))?.1,
                };
                let known = word.to_str().and_then(Policy::parse);
                policy = Some(known.ok_or_else(|| bad_policy.clone())?);
            }
            Some(text) if text.starts_with('-') => return Err(UsageError::UnknownOption { arg }),
            _ if reference.is_some() => return Err(UsageError::ExtraArgument { arg }),
            _ => reference = Some(value),
        }
    }
    if replace && stdin {
        return Err(UsageError::BadSetting {
            name: "--replace",
            reason: "a stored value is replaced only from the window, without --stdin",
        });
    }
    Ok(Invocation {
        mode: Mode::Safe(Command::Add(Add {
            reference: reference.ok_or(UsageError::MissingValue("add"))?,
            policy,
            replace,
            stdin,
        })),
        allow_plain_session: false,
    })
}

fn parse_get(args: impl Iterator<Item = (usize, OsString)>) -> Result<Invocation, UsageError> {
    let mut allow_plain_session = false;
    let mut reference = None;
    let mut options_done = false;
    for (arg, value) in args {
        match value.to_str() {
            Some("--") if !options_done => options_done = true,
            Some("--allow-plain-session") if !options_done => allow_plain_session = true,
            Some(option) if !options_done && option.starts_with('-') => {
                return Err(UsageError::UnknownOption { arg });
            }
            _ if reference.is_some() => return Err(UsageError::ExtraArgument { arg }),
            _ => reference = Some(value),
        }
    }
    Ok(Invocation {
        mode: Mode::Get(reference.ok_or(UsageError::MissingValue("get"))?),
        allow_plain_session,
    })
}

fn parse_import(
    mut args: impl Iterator<Item = (usize, OsString)>,
) -> Result<Invocation, UsageError> {
    let mut apply = false;
    let mut allow_plain_session = false;
    let mut names = Names::default();
    let mut file = None;
    let mut options_done = false;
    while let Some((arg, value)) = args.next() {
        let text = if options_done { None } else { value.to_str() };
        match text {
            Some("--") => options_done = true,
            Some("--apply") => apply = true,
            Some("--allow-plain-session") => allow_plain_session = true,
            Some(option) if name_option(option).is_some_and(|(fd, _)| !fd) => {
                let (name, at) =
                    if let Some(name) = name_option(option).and_then(|(_, inline)| inline) {
                        (OsString::from(name), arg)
                    } else {
                        let (at, name) = args.next().ok_or(UsageError::MissingValue("--env"))?;
                        (name, at)
                    };
                names.add(false, name, at)?;
            }
            Some(option) if option.starts_with('-') => {
                return Err(UsageError::UnknownOption { arg });
            }
            _ if file.is_some() => return Err(UsageError::ExtraArgument { arg }),
            _ => file = Some(PathBuf::from(value)),
        }
    }
    Ok(Invocation {
        mode: Mode::Import(Request {
            apply,
            names: names.env,
            file: file.ok_or(UsageError::MissingValue("import"))?,
        }),
        allow_plain_session,
    })
}

/// POSIX's portable environment variable names: `[A-Za-z_][A-Za-z0-9_]*`.
pub fn is_env_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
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
