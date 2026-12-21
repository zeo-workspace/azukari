//! The glue both binaries share: settings, mode, runtime, then the outcome. The store
//! arrives as a constructor, so `azukari` wires oo7 and the test launcher wires memory.

use crate::agent::broker::Prompter;
use crate::agent::client::Paths;
use crate::agent::{client, commands, server, watch};
use crate::check::check;
use crate::cli::{self, Mode, Settings, UsageError};
use crate::exec::hand_over;
use crate::get;
use crate::headers::render;
use crate::import::import;
use crate::log::{Level, Logger};
use crate::resolve::{ExecPlan, plan_exec};
use crate::store::SecretStore;
use serde_json::json;
use std::ffi::OsString;
use std::io::Write;
use std::process::ExitCode;

pub const HELP: &str = "\
azukari - hand a command its secrets from the Secret Service, then get out of the way

Usage:
  azukari [--allow-plain-session] [--env NAME]... [--fd NAME]... [--] COMMAND [ARG]...
  azukari [--allow-plain-session] --headers NAME=VALUE...
  azukari check [--json] [--allow-plain-session] [--env NAME]... [FILE]...
  azukari get [--allow-plain-session] REF
  azukari import [--apply] [--allow-plain-session] [--env NAME]... FILE
  azukari init | open | lock | status [--json]
  azukari add [--policy POLICY] [--replace | --stdin] REF

Each variable named with --env must hold a reference, secret://SERVICE/ACCOUNT; it is
replaced by the one item stored with the attributes service=SERVICE account=ACCOUNT
(as `secret-tool store` writes them), then azukari execs COMMAND. Variables not named
are passed through untouched, references included. Anything unresolved, locked,
ambiguous (two matching items) or empty exits 2 before the command starts. A
reference in the command's arguments is refused: arguments are readable by every user.

  --env NAME             resolve NAME into the environment (repeatable)
  --fd NAME              resolve NAME into a sealed memfd; NAME becomes /proc/self/fd/N
  --allow-plain-session  accept a Secret Service that refuses the encrypted session
  --headers ...          print a JSON header object (Claude Code's headersHelper);
                         references may appear anywhere in a value
  check [--json]         report whether each reference resolves, never reading a value:
                         the FILEs' references, else the --env names, else the env's
  get REF                write one value to a pipe, exactly as stored; refuses a terminal
                         and a file
  import FILE            show the keys FILE holds in plain text (a JSON file with
                         mcpServers, or NAME=value lines); with --apply, move them to the
                         safe, or to the keyring if there is none, and leave references.
                         --env NAME: move these variables instead of the ones that look
                         like a key

With a safe of its own, azukari asks before it releases a key, in one window for
everything requested together. Without one, keys come from the keyring, unasked.

  init                   create the safe, a KeePass file, and choose its password
  open, lock             open it now; close it and revoke every approval
  status [--json]        whether it is open, and what is approved
  add REF                keep a value, typed in a window; --stdin reads it instead,
                         --replace puts a new value in place of the old one
  --policy POLICY        session (asked once per session, the default), project (once per
                         folder and command, then remembered), each (every time),
                         each+password (every time, with the safe's password)

Environment: AZUKARI_TIMEOUT (seconds per lookup, default 5), AZUKARI_LOG (off, error,
warn, info, debug; default error). Exit: 2 usage or resolution error, 126 not executable or exec failed, 127
command not found, otherwise the command's own status.
";

/// What `run` decided: exit now, or replace the process.
#[derive(Debug)]
pub enum Outcome {
    Exit(u8),
    Exec(ExecPlan),
}

pub fn main_with<S: SecretStore, P: Prompter + 'static>(
    make_store: impl FnOnce(&Settings) -> S,
    prompter: P,
) -> ExitCode {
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
    // main, so no runtime or D-Bus fd can take their numbers (review L6; the test
    // closed_stdio_is_reopened_on_dev_null_before_anything_else guards it).
    let settings = match cli::settings_from(|name| std::env::var_os(name)) {
        Ok(settings) => settings,
        Err(error) => {
            log_usage(&Logger::stderr(Level::Error), &error);
            return ExitCode::from(2);
        }
    };
    let logger = Logger::stderr(settings.log_level);
    let (mode, settings) = match cli::parse(std::env::args_os().skip(1)) {
        Ok(invocation) => (
            invocation.mode,
            Settings {
                allow_plain_session: invocation.allow_plain_session,
                ..settings
            },
        ),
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
            return ExitCode::from(agent(background, prompter, &logger, settings.log_level));
        }
        Mode::Safe(command) => {
            let paths = Paths::from_env(|name| std::env::var_os(name));
            let (code, text) = commands::run(&command, paths.as_ref(), &logger);
            let written = write_out(&mut stdout, text.as_bytes(), &logger);
            return ExitCode::from(code.max(written));
        }
        // Before the lookup: a value that may not be written is not fetched.
        Mode::Get(_) if !get::is_private_output(&stdout) => {
            get::log_output_refused(&logger);
            return ExitCode::from(2);
        }
        _ => {}
    }
    let env: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let outcome = execute(mode, env, make_store, &settings, &logger, &mut stdout);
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

/// Builds the store and a current-thread runtime, runs the mode, and tears both down
/// before returning, so the exec that may follow inherits no D-Bus connection and no
/// runtime threads. The store is dropped *inside* the runtime: oo7's `dbus::Service`
/// closes its session from `Drop` with `tokio::spawn`, which panics outside one.
pub fn execute<S: SecretStore>(
    mode: Mode,
    env: Vec<(OsString, OsString)>,
    make_store: impl FnOnce(&Settings) -> S,
    settings: &Settings,
    logger: &Logger,
    stdout: &mut dyn Write,
) -> Outcome {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            logger.log(
                Level::Error,
                "runtime_failed",
                json!({"detail": error.to_string()}),
            );
            return Outcome::Exit(2);
        }
    };
    let store = make_store(settings);
    let outcome = runtime.block_on(async move {
        let outcome = run(mode, env, &store, settings, logger, stdout).await;
        drop(store);
        outcome
    });
    drop(runtime);
    outcome
}

pub async fn run<S: SecretStore>(
    mode: Mode,
    env: Vec<(OsString, OsString)>,
    store: &S,
    settings: &Settings,
    logger: &Logger,
    stdout: &mut dyn Write,
) -> Outcome {
    match mode {
        Mode::Exec {
            names,
            fds,
            command,
        } => match plan_exec(command, &names, &fds, env, store, settings.timeout, logger).await {
            Ok(plan) => Outcome::Exec(plan),
            Err(_) => Outcome::Exit(2),
        },
        Mode::Headers(specs) => match render(&specs, store, settings.timeout, logger).await {
            Ok(object) => Outcome::Exit(write_out(stdout, &object, logger)),
            Err(_) => Outcome::Exit(2),
        },
        Mode::Check { json, names, files } => {
            let report = check(&files, &names, &env, store, settings.timeout).await;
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
        Mode::Get(reference) => match get::get(&reference, store, settings.timeout, logger).await {
            Some(value) => Outcome::Exit(write_out(stdout, &value, logger)),
            None => Outcome::Exit(2),
        },
        Mode::Import(request) => {
            Outcome::Exit(import(&request, store, settings.timeout, logger, stdout).await)
        }
        // Handled before a store exists.
        Mode::Safe(_) | Mode::Agent { .. } | Mode::Help | Mode::Version => Outcome::Exit(0),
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
