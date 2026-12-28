//! The glue both binaries share: settings, mode, then the outcome. The store arrives as an
//! argument, so `azukari` brings its agent and the test launcher brings memory.

use crate::agent::client::Paths;
use crate::agent::window::Prompter;
use crate::agent::{attach, client, commands, helper, server, watch};
use crate::check::check;
use crate::cli::{self, Mode, UsageError};
use crate::exec::hand_over;
use crate::get;
use crate::headers::render;
use crate::import::import;
use crate::import::old::Keyring;
use crate::log::{Level, Logger};
use crate::resolve::{ExecPlan, Wanted, plan_exec};
use crate::store::Keeper;
use crate::tui;
use serde_json::json;
use std::ffi::OsString;
use std::io::Write;
use std::process::ExitCode;

pub const HELP: &str = "\
azukari - keep secrets in KeePass files and hand each to the command that needs it

A file holds a reference instead of a secret, '[azukari:VARIABLE:ID]' or '[azukari:ID]'.
azukari asks in a window, once for everything requested together, and passes the value
to the command through its environment only.

Run a command:
  azukari [--env NAME]... [--optional NAME]... [--fd NAME]... [--] COMMAND [ARG]...
  azukari --headers NAME=VALUE...
  azukari get REF
  azukari check [--json] [--env NAME]... [FILE]...

  --env NAME      resolve the reference in the variable NAME (repeatable). Only the
                  variables named are resolved. Anything that cannot be exits 2 before
                  COMMAND starts, and so does a reference in COMMAND's arguments, which
                  every user could read
  --optional NAME like --env, and COMMAND starts without NAME when it is not released and
                  another one is. When none is released, nothing starts
  --fd NAME       resolve NAME into a sealed memfd; NAME becomes /proc/self/fd/N
  --headers ...   print a JSON header object (Claude Code's headersHelper); references
                  may appear anywhere in a value
  get             write one value to a pipe, exactly as stored; not to a terminal or file
  check           whether each reference exists, never reading a value or asking: those of
                  the FILEs, else of the --env names, else of the environment

Keep secrets:
  azukari tui [--answer-all]
  azukari init [--project DIR]
  azukari open | lock | status [--json]
  azukari list [--all] [--json] [--if-open]
  azukari add [PLACE] [FIELD]... [--stdin] [--json] [--code-only] VARIABLE
  azukari edit [PLACE] [FIELD]... [--new-value] REF
  azukari rm REF
  azukari import [--apply] [PLACE] [--env NAME]... [--code-only] FILE

  tui             all of this in the terminal. While it is open, what commands of the same
                  terminal ask for is answered there, without a window; --answer-all (the
                  default without a graphical screen): what every command asks for
  init            create the safe and choose its password; with --project, the
                  safe of the project in DIR too
  open, lock      open it now; close it and revoke every approval
  status          what is open, and what is approved
  list            the secrets of this project and the shared ones, without values; --all:
                  of every project; --if-open: never ask for the password
  add             keep a value typed in a window, or read from --stdin, and print its
                  reference; --code-only prints the form that shows only the ID
  edit            change its fields, move it to PLACE, or type a --new-value
  import          show the keys that FILE (a JSON file with mcpServers, or NAME=value
                  lines) holds in plain text, and its old secret:// references; with
                  --apply, keep them in the safe and leave references. --env NAME: these
                  variables instead of the ones that look like a key

For an application that shows azukari's questions itself:
  azukari attach [--folders]
                  print each question of what the application starts as a JSON line, and
                  read each answer from stdin; the first one asks the operator for the
                  password, in a window. --folders: it can show one question about several
                  folders; see the README

PLACE: --project DIR, or --shared for what every project uses. Without it: the project of
the current folder, or of FILE.
FIELD: --name, --service, --site, --note TEXT; --hosts A,B the hosts it may be sent to;
--expires 2027-01-31|never; --policy POLICY, how often it is asked for: session (once per
session, the default), project (once per folder and command, then remembered), each (every
time), each+password (every time, with the password). edit also takes --variable NAME.

The safe is a folder of KeePass files, ~/.local/share/azukari, one per project: a password
opens only the ones in use. KeePassXC opens agents.kdbx, and with it all the others.

Environment: AZUKARI_LOG (off, error, warn, info, debug; default error). Exit: 2 usage or
resolution error, 126 not executable or exec failed, 127 command not found, otherwise the
command's own status.
";

/// What `run` decided: exit now, or replace the process.
#[derive(Debug)]
pub enum Outcome {
    Exit(u8),
    Exec(ExecPlan),
}

pub fn main_with<S: Keeper, P: Prompter + 'static>(store: &S, prompter: P) -> ExitCode {
    // First, before any lookup: not dumpable. A panic (an abort, in release) would
    // otherwise hand systemd-coredump the decrypted values, and a same-uid parent could
    // read /proc/<pid>/mem; execve restores dumpability for the server (review H1).
    if let Err(error) = set_not_dumpable() {
        Logger::stderr(Level::Error).log(
            Level::Error,
            "not_dumpable_failed",
            json!({"detail": error.to_string()}),
        );
        return ExitCode::from(2);
    }
    // Closed fds 0-2 need nothing here: Rust's runtime reopens them on /dev/null before
    // main, so no descriptor of ours can take their numbers (review L6; the test
    // closed_stdio_is_reopened_on_dev_null_before_anything_else guards it).
    let level = match cli::log_level_from(|name| std::env::var_os(name)) {
        Ok(level) => level,
        Err(error) => {
            log_usage(&Logger::stderr(Level::Error), &error);
            return ExitCode::from(2);
        }
    };
    let logger = Logger::stderr(level);
    let mode = match cli::parse(std::env::args_os().skip(1)) {
        Ok(mode) => mode,
        Err(error) => {
            log_usage(&logger, &error);
            return ExitCode::from(2);
        }
    };
    let mut stdout = std::io::stdout().lock();
    match mode {
        Mode::Help => return ExitCode::from(write_out(&mut stdout, HELP.as_bytes(), &logger)),
        Mode::Version => {
            let version = format!("azukari {}\n", env!("CARGO_PKG_VERSION"));
            return ExitCode::from(write_out(&mut stdout, version.as_bytes(), &logger));
        }
        Mode::Agent { background } => {
            return ExitCode::from(agent(background, prompter, &logger, level));
        }
        Mode::Helper { parent, line } => {
            let error = helper::become_program(parent, &line);
            let detail = json!({"detail": error.to_string()});
            logger.log(Level::Error, "helper_failed", detail);
            return ExitCode::from(2);
        }
        Mode::Tui { all } => {
            let paths = Paths::from_env(|name| std::env::var_os(name));
            return ExitCode::from(tui::run(paths.as_ref(), all, stdout, &logger));
        }
        Mode::Attach { .. } => {
            let paths = Paths::from_env(|name| std::env::var_os(name));
            return ExitCode::from(attach::run(paths.as_ref(), stdout, &logger));
        }
        Mode::Safe(command) => {
            let paths = Paths::from_env(|name| std::env::var_os(name));
            let (code, text) = commands::run(&command, paths.as_ref(), &logger);
            let written = write_out(&mut stdout, text.as_bytes(), &logger);
            return ExitCode::from(code.max(written));
        }
        // Before the lookup: a value that may not be written is not asked for.
        Mode::Get(_) | Mode::Headers(_) if !get::is_private_output(&stdout) => {
            get::log_output_refused(&logger);
            return ExitCode::from(2);
        }
        _ => {}
    }
    let env: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let outcome = run(mode, env, store, &logger, &mut stdout);
    drop(stdout);
    match outcome {
        Outcome::Exit(code) => ExitCode::from(code),
        Outcome::Exec(plan) => ExitCode::from(hand_over(plan, &logger)),
    }
}

fn agent<P: Prompter + 'static>(
    background: bool,
    prompter: P,
    logger: &Logger,
    level: Level,
) -> u8 {
    let failed = |detail: String| {
        logger.log(Level::Error, "agent_not_started", json!({"detail": detail}));
        2
    };
    if background {
        return client::detach().map_or_else(|error| failed(error.to_string()), |()| 0);
    }
    let Some(paths) = Paths::from_env(|name| std::env::var_os(name)) else {
        return failed("HOME and XDG_RUNTIME_DIR must be set".to_owned());
    };
    server::run(&paths.socket, paths.safe, prompter, level, |close| {
        watch::start(level, close);
    })
}

pub fn run<S: Keeper>(
    mode: Mode,
    env: Vec<(OsString, OsString)>,
    store: &S,
    logger: &Logger,
    stdout: &mut dyn Write,
) -> Outcome {
    match mode {
        Mode::Exec {
            names,
            optional,
            fds,
            command,
        } => {
            let wanted = Wanted {
                names: &names,
                optional: &optional,
                fds: &fds,
            };
            match plan_exec(command, &wanted, env, store, logger) {
                Ok(plan) => Outcome::Exec(plan),
                Err(_) => Outcome::Exit(2),
            }
        }
        Mode::Headers(specs) => match render(&specs, store, logger) {
            Ok(object) => Outcome::Exit(write_out(stdout, &object, logger)),
            Err(_) => Outcome::Exit(2),
        },
        Mode::Check { json, names, files } => {
            let report = check(&files, &names, &env, store);
            let text = if json {
                report.to_json()
            } else {
                report.to_text()
            };
            if write_out(stdout, &text, logger) != 0 {
                return Outcome::Exit(2);
            }
            Outcome::Exit(if report.ok() { 0 } else { 2 })
        }
        Mode::Get(reference) => match get::get(&reference, store, logger) {
            Some(value) => Outcome::Exit(write_out(stdout, &value, logger)),
            None => Outcome::Exit(2),
        },
        Mode::Import(request) => {
            Outcome::Exit(import(&request, store, &Keyring::default(), logger, stdout))
        }
        // Handled before a store is needed.
        Mode::Safe(_)
        | Mode::Tui { .. }
        | Mode::Attach { .. }
        | Mode::Agent { .. }
        | Mode::Helper { .. }
        | Mode::Help
        | Mode::Version => Outcome::Exit(0),
    }
}

/// Writes to stdout; the exit code to use (0, or 2 when stdout is gone).
fn write_out(stdout: &mut dyn Write, bytes: &[u8], logger: &Logger) -> u8 {
    match stdout.write_all(bytes).and_then(|()| stdout.flush()) {
        Ok(()) => 0,
        Err(error) => {
            logger.log(
                Level::Error,
                "stdout_failed",
                json!({"detail": error.to_string()}),
            );
            2
        }
    }
}

fn set_not_dumpable() -> std::io::Result<()> {
    rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable)
        .map_err(std::io::Error::from)
}

/// Positions and option names only: never the text of an argument (review L4).
fn log_usage(logger: &Logger, error: &UsageError) {
    let detail = match error {
        UsageError::UnknownOption { arg }
        | UsageError::ExtraArgument { arg }
        | UsageError::BadName { arg }
        | UsageError::DuplicateName { arg } => json!(arg),
        UsageError::MissingValue(option) => json!(option),
        UsageError::BadSetting { name, reason } => json!(format!("{name}: {reason}")),
        UsageError::NoCommand | UsageError::EmptyHeaders => json!(null),
    };
    logger.log(
        Level::Error,
        "usage",
        json!({"reason": error.code(), "detail": detail, "hint": "azukari --help"}),
    );
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
