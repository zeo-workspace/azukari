//! Arguments and settings. Hand-written: a dozen modes with few options each do
//! not need a parser crate. `HELP` in `app.rs` shows them all.
//!
//! Errors name an argument by its position, never by its text: a token pasted where an
//! option was expected would otherwise be copied into the MCP client's log (review L4).

mod fields;
mod names;

use crate::agent::commands::Command;
use crate::import::Request;
use crate::log::Level;
use crate::reference::is_variable;
use fields::Fields;
use names::{Kind, Names};
use std::ffi::{OsStr, OsString};
use std::iter::Peekable;
use std::path::PathBuf;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Mode {
    /// `names` are `--env` variables, resolved into the environment; `fds` are `--fd`
    /// variables, resolved into a memfd. Nothing else is resolved (review H2). `optional` are
    /// the ones of `names` that `--optional` named: the command can start without them.
    Exec {
        names: Vec<OsString>,
        optional: Vec<OsString>,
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
    /// The interface in the terminal. With `all` it also shows what other sessions ask for,
    /// instead of a window.
    Tui {
        all: bool,
    },
    /// Passes azukari's questions to the application that started this, as JSON lines.
    /// `folders`: also one question about several folders.
    Attach {
        folders: bool,
    },
    /// The gatekeeper itself. `background` starts it detached and returns.
    Agent {
        background: bool,
    },
    /// What the agent starts goes through this first (`agent/helper.rs`). Not for the operator,
    /// so the help does not have it.
    Helper {
        parent: u32,
        line: Vec<OsString>,
    },
    Help,
    Version,
}

/// Which safe, as the operator names it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Where {
    Shared,
    /// The project in this folder.
    Project(PathBuf),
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

/// The arguments left, each with its position.
struct Args<I: Iterator<Item = OsString>> {
    rest: Peekable<std::iter::Enumerate<I>>,
    /// After `--`, nothing is an option.
    options_done: bool,
}

/// One argument of a subcommand.
enum Arg {
    /// `--name`, and its value when written `--name=value`.
    Option(String, Option<String>),
    Operand(OsString),
}

impl<I: Iterator<Item = OsString>> Args<I> {
    fn new(args: I) -> Self {
        Self {
            rest: args.enumerate().peekable(),
            options_done: false,
        }
    }

    fn raw(&mut self) -> Option<(usize, OsString)> {
        self.rest.next().map(|(index, value)| (index + 1, value))
    }

    fn is_next(&mut self, text: &str) -> bool {
        self.rest.peek().is_some_and(|(_, value)| value == text)
    }

    fn remaining(self) -> Vec<OsString> {
        self.rest.map(|(_, value)| value).collect()
    }

    /// The next one, told apart: an option starts with `-`, until `--`.
    fn step(&mut self) -> Option<(usize, Arg)> {
        loop {
            let (at, value) = self.raw()?;
            match value.to_str() {
                Some("--") if !self.options_done => self.options_done = true,
                Some(text) if !self.options_done && text.starts_with('-') && text != "-" => {
                    let option = match text.split_once('=') {
                        Some((name, value)) => Arg::Option(name.to_owned(), Some(value.to_owned())),
                        None => Arg::Option(text.to_owned(), None),
                    };
                    return Some((at, option));
                }
                _ => return Some((at, Arg::Operand(value))),
            }
        }
    }

    /// The value of the option `name`: the one after `=`, or the next argument.
    fn value(
        &mut self,
        name: &'static str,
        at: usize,
        inline: Option<String>,
    ) -> Result<(usize, OsString), UsageError> {
        match inline {
            Some(value) => Ok((at, value.into())),
            None => self.raw().ok_or(UsageError::MissingValue(name)),
        }
    }
}

/// Refuses `--json=yes`: an option without a value.
fn flag(at: usize, inline: Option<&String>) -> Result<bool, UsageError> {
    match inline {
        None => Ok(true),
        Some(_) => Err(UsageError::UnknownOption { arg: at }),
    }
}

const SUBCOMMANDS: [&str; 14] = [
    "check", "get", "import", "init", "open", "lock", "status", "list", "add", "edit", "rm",
    "agent", "tui", "attach",
];

pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Mode, UsageError> {
    let mut args = Args::new(args.into_iter());
    let subcommand = args.rest.peek().and_then(|(_, first)| {
        SUBCOMMANDS
            .into_iter()
            .find(|name| first.as_os_str() == OsStr::new(name))
    });
    let Some(subcommand) = subcommand else {
        return parse_launch(args);
    };
    args.raw();
    match subcommand {
        "check" => parse_check(args),
        "import" => parse_import(args),
        "get" => Ok(Mode::Get(only_operand(args, "get")?)),
        "init" => parse_init(args),
        "rm" => Ok(Mode::Safe(Command::Remove(only_operand(args, "rm")?))),
        "add" => parse_add(args),
        "edit" => parse_edit(args),
        "agent" if args.is_next("--helper") => parse_helper(args),
        other => parse_plain(other, args),
    }
}

/// `azukari [--env NAME | --optional NAME | --fd NAME]... [--] COMMAND [ARG]...`, and
/// `--headers`.
fn parse_launch(mut args: Args<impl Iterator<Item = OsString>>) -> Result<Mode, UsageError> {
    let mut names = Names::default();
    while let Some((arg, value)) = args.raw() {
        let option = value.to_str().filter(|text| text.starts_with('-'));
        let Some(option) = option else {
            let mut command = vec![value];
            command.extend(args.remaining());
            return exec_mode(names, command);
        };
        let (name, inline) = match option.split_once('=') {
            Some((name, inline)) => (name, Some(inline.to_owned())),
            None => (option, None),
        };
        match (name, &inline) {
            ("--env", _) => names.add(Kind::Env, args.value("--env", arg, inline)?)?,
            ("--optional", _) => {
                names.add(Kind::Optional, args.value("--optional", arg, inline)?)?;
            }
            ("--fd", _) => names.add(Kind::Fd, args.value("--fd", arg, inline)?)?,
            ("--", None) => return exec_mode(names, args.remaining()),
            ("-h" | "--help", None) => return Ok(Mode::Help),
            ("-V" | "--version", None) => return Ok(Mode::Version),
            ("--headers", None) => {
                let specs = args.remaining();
                if specs.is_empty() {
                    return Err(UsageError::EmptyHeaders);
                }
                return Ok(Mode::Headers(specs));
            }
            _ => return Err(UsageError::UnknownOption { arg }),
        }
    }
    Err(UsageError::NoCommand)
}

fn exec_mode(names: Names, command: Vec<OsString>) -> Result<Mode, UsageError> {
    if command.is_empty() {
        return Err(UsageError::NoCommand);
    }
    Ok(Mode::Exec {
        names: names.env,
        optional: names.optional,
        fds: names.fds,
        command,
    })
}

fn parse_check(mut args: Args<impl Iterator<Item = OsString>>) -> Result<Mode, UsageError> {
    let mut json = false;
    let mut names = Names::default();
    let mut files = Vec::new();
    while let Some((at, arg)) = args.step() {
        match arg {
            Arg::Option(name, inline) => match name.as_str() {
                "--json" => json = flag(at, inline.as_ref())?,
                "--env" => names.add(Kind::Env, args.value("--env", at, inline)?)?,
                _ => return Err(UsageError::UnknownOption { arg: at }),
            },
            Arg::Operand(file) => files.push(PathBuf::from(file)),
        }
    }
    Ok(Mode::Check {
        json,
        names: names.env,
        files,
    })
}

/// The commands that take a flag or two, and no operand.
fn parse_plain(
    name: &str,
    mut args: Args<impl Iterator<Item = OsString>>,
) -> Result<Mode, UsageError> {
    let known: &[&str] = match name {
        "status" => &["--json"],
        "list" => &["--json", "--all", "--if-open"],
        "agent" => &["--background"],
        "tui" => &["--answer-all"],
        "attach" => &["--folders"],
        _ => &[],
    };
    let mut given = [false; 3];
    while let Some((at, arg)) = args.step() {
        let Arg::Option(option, inline) = arg else {
            return Err(UsageError::ExtraArgument { arg: at });
        };
        let position = known.iter().position(|one| *one == option);
        match position.and_then(|index| given.get_mut(index)) {
            Some(slot) => *slot = flag(at, inline.as_ref())?,
            None => return Err(UsageError::UnknownOption { arg: at }),
        }
    }
    let [first, second, third] = given;
    Ok(match name {
        "open" => Mode::Safe(Command::Open),
        "lock" => Mode::Safe(Command::Lock),
        "status" => Mode::Safe(Command::Status { json: first }),
        "list" => Mode::Safe(Command::List {
            json: first,
            all: second,
            if_open: third,
        }),
        "tui" => Mode::Tui { all: first },
        "attach" => Mode::Attach { folders: first },
        _ => Mode::Agent { background: first },
    })
}

/// `azukari init [--project DIR]`
fn parse_init(mut args: Args<impl Iterator<Item = OsString>>) -> Result<Mode, UsageError> {
    let mut project = None;
    while let Some((at, arg)) = args.step() {
        match arg {
            Arg::Option(name, inline) if name == "--project" && project.is_none() => {
                project = Some(PathBuf::from(args.value("--project", at, inline)?.1));
            }
            Arg::Option(..) => return Err(UsageError::UnknownOption { arg: at }),
            Arg::Operand(_) => return Err(UsageError::ExtraArgument { arg: at }),
        }
    }
    Ok(Mode::Safe(Command::Init { project }))
}

/// `azukari agent --helper PARENT PROGRAM [ARG]...`
fn parse_helper(mut args: Args<impl Iterator<Item = OsString>>) -> Result<Mode, UsageError> {
    args.raw();
    let (arg, parent) = args.raw().ok_or(UsageError::MissingValue("--helper"))?;
    let parent = parent.to_str().and_then(|text| text.parse().ok());
    let line = args.remaining();
    match parent {
        Some(_) if line.is_empty() => Err(UsageError::NoCommand),
        Some(parent) => Ok(Mode::Helper { parent, line }),
        None => Err(UsageError::ExtraArgument { arg }),
    }
}

/// The one operand of a command without options.
fn only_operand(
    mut args: Args<impl Iterator<Item = OsString>>,
    command: &'static str,
) -> Result<OsString, UsageError> {
    let mut found = None;
    while let Some((at, arg)) = args.step() {
        match arg {
            Arg::Option(..) => return Err(UsageError::UnknownOption { arg: at }),
            Arg::Operand(_) if found.is_some() => {
                return Err(UsageError::ExtraArgument { arg: at });
            }
            Arg::Operand(value) => found = Some(value),
        }
    }
    found.ok_or(UsageError::MissingValue(command))
}

fn parse_import(mut args: Args<impl Iterator<Item = OsString>>) -> Result<Mode, UsageError> {
    let mut names = Names::default();
    let mut fields = Fields::default();
    let (mut apply, mut code_only, mut file) = (false, false, None);
    while let Some((at, arg)) = args.step() {
        match arg {
            Arg::Option(name, inline) => match name.as_str() {
                "--apply" => apply = flag(at, inline.as_ref())?,
                "--code-only" => code_only = flag(at, inline.as_ref())?,
                "--env" => names.add(Kind::Env, args.value("--env", at, inline)?)?,
                "--project" | "--shared" => fields.place(&name, at, inline, &mut args)?,
                _ => return Err(UsageError::UnknownOption { arg: at }),
            },
            Arg::Operand(_) if file.is_some() => {
                return Err(UsageError::ExtraArgument { arg: at });
            }
            Arg::Operand(value) => file = Some(PathBuf::from(value)),
        }
    }
    Ok(Mode::Import(Request {
        apply,
        names: names
            .env
            .iter()
            .map(|name| name.to_string_lossy().into_owned())
            .collect(),
        file: file.ok_or(UsageError::MissingValue("import"))?,
        home: fields.home,
        code_only,
    }))
}

fn parse_add(mut args: Args<impl Iterator<Item = OsString>>) -> Result<Mode, UsageError> {
    let mut fields = Fields::default();
    let (mut stdin, mut json, mut code_only, mut variable) = (false, false, false, None);
    while let Some((at, arg)) = args.step() {
        match arg {
            Arg::Option(name, inline) => match name.as_str() {
                "--stdin" => stdin = flag(at, inline.as_ref())?,
                "--json" => json = flag(at, inline.as_ref())?,
                "--code-only" => code_only = flag(at, inline.as_ref())?,
                _ => fields.take(&name, at, inline, &mut args)?,
            },
            Arg::Operand(_) if variable.is_some() => {
                return Err(UsageError::ExtraArgument { arg: at });
            }
            // Not echoed either: a value may have been typed in its place.
            Arg::Operand(value) => match value.into_string() {
                Ok(name) if is_variable(&name) => variable = Some(name),
                _ => return Err(UsageError::BadName { arg: at }),
            },
        }
    }
    if fields.changes.variable.is_some() {
        return Err(UsageError::BadSetting {
            name: "--variable",
            reason: "the variable is add's argument",
        });
    }
    Ok(Mode::Safe(Command::Add(crate::agent::commands::Add {
        variable: variable.ok_or(UsageError::MissingValue("add"))?,
        home: fields.home,
        fields: fields.changes,
        stdin,
        json,
        code_only,
    })))
}

fn parse_edit(mut args: Args<impl Iterator<Item = OsString>>) -> Result<Mode, UsageError> {
    let mut fields = Fields::default();
    let (mut new_value, mut reference) = (false, None);
    while let Some((at, arg)) = args.step() {
        match arg {
            Arg::Option(name, inline) if name == "--new-value" => {
                new_value = flag(at, inline.as_ref())?;
            }
            Arg::Option(name, inline) => fields.take(&name, at, inline, &mut args)?,
            Arg::Operand(_) if reference.is_some() => {
                return Err(UsageError::ExtraArgument { arg: at });
            }
            Arg::Operand(value) => reference = Some(value),
        }
    }
    let reference = reference.ok_or(UsageError::MissingValue("edit"))?;
    if fields.changes.is_empty() && fields.home.is_none() && !new_value {
        return Err(UsageError::BadSetting {
            name: "edit",
            reason: "say what to change: a field, --project, --shared or --new-value",
        });
    }
    Ok(Mode::Safe(Command::Edit(crate::agent::commands::Edit {
        reference,
        home: fields.home,
        changes: fields.changes,
        new_value,
    })))
}

/// Reads `AZUKARI_LOG`. A word that is no level is an error rather than a silent default,
/// which would be a lost diagnostic.
pub fn log_level_from(get: impl Fn(&str) -> Option<OsString>) -> Result<Level, UsageError> {
    match get("AZUKARI_LOG") {
        None => Ok(Level::default()),
        Some(raw) => raw
            .to_str()
            .and_then(Level::parse)
            .ok_or(UsageError::BadSetting {
                name: "AZUKARI_LOG",
                reason: "expected off, error, warn, info or debug",
            }),
    }
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
