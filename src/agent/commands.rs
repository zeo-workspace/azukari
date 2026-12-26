//! The operator's own commands: `init`, `open`, `lock`, `status`, `list`, `add`, `edit` and
//! `rm`.

use super::client::{CallError, Connection, Paths, call, lock};
use super::show;
use super::wire::{Call, Reply, WireNew};
use crate::cli::Where;
use crate::get::parse_argument;
use crate::log::{Level, Logger};
use crate::reference::Reference;
use crate::secret::{Changes, Details, Home};
use serde_json::json;
use std::ffi::OsString;
use std::io::{Error, Read};
use std::path::PathBuf;
use zeroize::Zeroizing;

/// The longest value `add --stdin` takes.
const MAX_VALUE: u64 = 512 * 1024;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Command {
    Init {
        /// The first project, whose safe the same password makes.
        project: Option<PathBuf>,
    },
    Open,
    Lock,
    Status {
        json: bool,
    },
    List {
        json: bool,
        all: bool,
        /// Never ask for the password.
        if_open: bool,
    },
    Add(Add),
    Edit(Edit),
    Remove(OsString),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Add {
    pub variable: String,
    /// `None`: the project of the current folder.
    pub home: Option<Where>,
    pub fields: Changes,
    /// The value comes from stdin instead of the window.
    pub stdin: bool,
    pub json: bool,
    /// Print the reference without the variable.
    pub code_only: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Edit {
    pub reference: OsString,
    pub home: Option<Where>,
    pub changes: Changes,
    pub new_value: bool,
}

/// Why something was not done: a word for programs, and a sentence.
type Failure = (String, String);

fn failure(reason: &str, detail: impl Into<String>) -> Failure {
    (reason.to_owned(), detail.into())
}

/// The exit code, and what to print.
pub fn run(command: &Command, paths: Option<&Paths>, logger: &Logger) -> (u8, String) {
    match execute(command, paths, logger) {
        Ok(text) => (0, text),
        Err(Some((reason, detail))) => {
            logger.log(
                Level::Error,
                "not_done",
                json!({"reason": reason, "detail": detail}),
            );
            (2, String::new())
        }
        // Said already.
        Err(None) => (2, String::new()),
    }
}

fn execute(
    command: &Command,
    paths: Option<&Paths>,
    logger: &Logger,
) -> Result<String, Option<Failure>> {
    let paths = paths.ok_or_else(|| failure("no_place", "HOME and XDG_RUNTIME_DIR must be set"))?;
    // Without a safe there is nothing to ask an agent about, and nobody to ask a password.
    let exists = paths.safe.symlink_metadata().is_ok();
    if !exists
        && !matches!(
            command,
            Command::Init { .. } | Command::Lock | Command::Status { .. }
        )
    {
        return Err(Some(failure(
            "no_safe",
            "there is no safe yet; create one with azukari init",
        )));
    }
    let reply = match command {
        Command::Lock => lock(paths),
        Command::Status { .. } => call(paths, &Call::Status, false),
        Command::Init { project } => {
            let project = project.clone().map(Where::Project);
            let request = Call::Create {
                password: None,
                homes: project.iter().map(home).collect::<Result<_, _>>()?,
            };
            call(paths, &request, true)
        }
        Command::Open => call(paths, &Call::Open, true),
        // An agent started for this would have nothing open.
        Command::List { if_open, .. } => call(paths, &Call::List { if_open: *if_open }, !*if_open),
        Command::Add(add) => store(add, new_secret(add)?, paths),
        Command::Edit(edit) => {
            let request = Call::Edit {
                id: parse_argument(&edit.reference, logger)
                    .ok_or(None)?
                    .id()
                    .clone(),
                changes: edit.changes.clone(),
                home: edit.home.as_ref().map(home).transpose()?,
                new_value: edit.new_value,
            };
            call(paths, &request, true)
        }
        Command::Remove(reference) => {
            let id = parse_argument(reference, logger).ok_or(None)?.id().clone();
            call(paths, &Call::Remove { id }, true)
        }
    };
    match (command, reply) {
        (Command::Status { json }, Ok(Reply::Status(status))) => {
            Ok(show::status(Some(&status), *json, paths))
        }
        (Command::Status { json }, Err(CallError::NotRunning)) => {
            Ok(show::status(None, *json, paths))
        }
        (Command::List { json, all, .. }, Ok(Reply::Listing { places, secrets })) => {
            Ok(show::list(&places, &secrets, *json, *all))
        }
        (Command::List { if_open: true, .. }, Err(CallError::NotRunning)) => {
            Err(Some(failure("safe_closed", "the safe is closed")))
        }
        (Command::Add(add), Ok(Reply::Stored(stored))) => match stored.as_slice() {
            [(id, new)] => {
                let reference = Reference::new(id.clone(), Some(&add.variable));
                Ok(show::stored(&reference, *new, add.json, add.code_only))
            }
            _ => Err(Some(other_answer())),
        },
        (Command::Lock, Err(CallError::NotRunning)) => Ok("Nothing was open.\n".to_owned()),
        (_, Ok(Reply::Done(true))) => Ok(show::done(command, paths)),
        (_, reply) => Err(Some(match reply {
            Ok(Reply::Done(_)) => failure("cancelled", "the window was cancelled"),
            Ok(Reply::Refused { code, detail }) => failure(&code, detail),
            Ok(_) => other_answer(),
            Err(CallError::NotRunning) => failure("agent", "the agent is not running"),
            Err(CallError::Io(error)) => failure("agent", error.to_string()),
        })),
    }
}

fn other_answer() -> Failure {
    failure("agent", "the agent answered another question")
}

fn store(add: &Add, mut secret: WireNew, paths: &Paths) -> Result<Reply, CallError> {
    let mut agent = Connection::new(paths, true)?;
    // Only now: until the agent has seen who asks, others can read this process.
    if add.stdin {
        secret.value = Some(value_from_stdin()?);
    }
    agent.ask(&Call::Add {
        secrets: vec![secret],
    })
}

/// Without its value.
fn new_secret(add: &Add) -> Result<WireNew, Failure> {
    let mut details = Details::for_variable(&add.variable);
    add.fields.apply(&mut details);
    details
        .check()
        .map_err(|detail| failure("bad_field", detail))?;
    let home = match &add.home {
        Some(place) => home(place)?,
        None => Home::Around(current_folder()?),
    };
    Ok(WireNew {
        home,
        details,
        value: None,
    })
}

fn value_from_stdin() -> Result<Zeroizing<String>, Error> {
    let mut text = Zeroizing::new(String::with_capacity(8192));
    std::io::stdin()
        .take(MAX_VALUE + 1)
        .read_to_string(&mut text)
        .map_err(|error| Error::other(format!("the value on stdin: {error}")))?;
    if text.len() as u64 > MAX_VALUE {
        return Err(Error::other("the value is longer than 512 KiB"));
    }
    // `echo` and most files end in a line break that is not part of the key.
    let end = text.strip_suffix('\n').unwrap_or(&text);
    Ok(Zeroizing::new(
        end.strip_suffix('\r').unwrap_or(end).to_owned(),
    ))
}

/// The place the operator named. A project is known by its real folder, which is what the
/// agent sees of whoever asks.
pub fn home(place: &Where) -> Result<Home, Failure> {
    match place {
        Where::Shared => Ok(Home::Shared),
        Where::Project(folder) => {
            let real = folder
                .canonicalize()
                .map_err(|error| failure("project", format!("{}: {error}", folder.display())))?;
            if real.is_dir() {
                Ok(Home::Project(real))
            } else {
                Err(failure(
                    "project",
                    format!("{} is not a folder", folder.display()),
                ))
            }
        }
    }
}

fn current_folder() -> Result<PathBuf, Failure> {
    std::env::current_dir().map_err(|error| failure("folder", error.to_string()))
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
