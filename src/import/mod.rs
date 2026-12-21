//! `import [--apply] [--env NAME]... FILE`: moves the keys a configuration file holds in
//! plain text to the Secret Service, and leaves references in their place.
//!
//! - Without `--apply` it only shows what it would do, and never touches the keyring.
//! - With it, every key is stored **and read back** before the file changes; anything that
//!   fails leaves the file as it was. A second run takes up from there: a key already
//!   stored with the same value is used, not stored again.
//! - A stored item is never overwritten: another value under the same name sends the new
//!   one beside it, as `-2`.
//! - No copy of the old file is kept: it would hold the keys in plain text, which is what
//!   the command exists to end. The read-back is what makes that safe.
//! - Output and logs name places, variables and references. Never a value, its length or
//!   a part of it.

pub mod document;
pub mod env_file;
pub mod file;
pub mod mcp_json;

use crate::check::escape;
use crate::log::{Level, Logger};
use crate::reference::Reference;
use crate::resolve::{Reason, lookup};
use crate::store::{SecretStore, SecretValue, StoreError};
use document::{Document, Kind, Move};
use file::Source;
use mcp_json::JsonError;
use serde_json::json;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Names tried for one key before giving up: `x`, `x-2`, … `x-20`.
const MAX_NAMES: usize = 20;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Request {
    pub apply: bool,
    /// The variables to move; empty: those that look like a key.
    pub names: Vec<OsString>,
    pub file: PathBuf,
}

/// Returns the exit code: 0, or 2 when something failed and the file did not change.
pub async fn import<S: SecretStore>(
    request: &Request,
    store: &S,
    timeout: Duration,
    logger: &Logger,
    out: &mut dyn Write,
) -> u8 {
    match run(request, store, timeout, logger, out).await {
        Ok(()) => 0,
        Err(failure) => {
            failure.log(&request.file, logger);
            2
        }
    }
}

#[derive(Debug)]
enum Failure {
    File(file::FileError),
    Json(JsonError),
    Store {
        place: String,
        variable: String,
        reason: Reason,
    },
    /// The store took the value and gave back another.
    Mismatch {
        place: String,
        variable: String,
    },
    TooManyNames {
        place: String,
        variable: String,
    },
    Render,
    Output(std::io::Error),
}

impl Failure {
    fn log(&self, path: &Path, logger: &Logger) {
        let (event, mut fields) = match self {
            Self::File(error) => (error.code(), json!({"detail": error.detail()})),
            Self::Json(JsonError::Invalid) => (
                "not_json",
                json!({"detail": "not valid JSON, or an object with the same key twice"}),
            ),
            Self::Json(JsonError::NoServers) => (
                "no_mcp_servers",
                json!({"detail": "a JSON file must have mcpServers"}),
            ),
            Self::Store {
                place,
                variable,
                reason,
            } => (
                "not_stored",
                json!({"place": place, "var": variable, "reason": reason.code(), "detail": reason.detail()}),
            ),
            Self::Mismatch { place, variable } => (
                "not_stored",
                json!({"place": place, "var": variable, "reason": "read_back_differs"}),
            ),
            Self::TooManyNames { place, variable } => (
                "not_stored",
                json!({"place": place, "var": variable, "reason": "names_taken"}),
            ),
            Self::Render => ("internal", json!({"detail": "the new text did not check"})),
            Self::Output(error) => ("stdout_failed", json!({"detail": error.to_string()})),
        };
        if let Some(fields) = fields.as_object_mut() {
            fields.insert("file".into(), json!(path.display().to_string()));
            fields.insert(
                "hint".into(),
                json!("the file was not changed; keys already stored are found again by a new run"),
            );
        }
        logger.log(Level::Error, event, fields);
    }
}

async fn run<S: SecretStore>(
    request: &Request,
    store: &S,
    timeout: Duration,
    logger: &Logger,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let source = file::read(&request.file).map_err(Failure::File)?;
    let names: Vec<String> = request
        .names
        .iter()
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    let document = scan(&source, &names).map_err(Failure::Json)?;
    say(out, &plan_text(&request.file, &source, &document))?;
    if document.moves.is_empty() {
        return Ok(());
    }
    if !request.apply {
        return say(
            out,
            "\nNothing was changed. Run it again with --apply to do this.\n",
        );
    }

    let mut references = Vec::with_capacity(document.moves.len());
    for found in &document.moves {
        let reference = place(found, store, timeout).await?;
        logger.log(
            Level::Info,
            "stored",
            json!({"var": found.variable, "ref": reference.redacted()}),
        );
        references.push(reference);
    }
    let text = document
        .render(&source.text, &references)
        .ok_or(Failure::Render)?;
    // The new text must read as the same kind of file, with none of these keys left.
    let moved: Vec<String> = document.moves.iter().map(|m| m.variable.clone()).collect();
    let after = scan_text(&source.path, &text, &moved).map_err(|_| Failure::Render)?;
    if !after.moves.is_empty() {
        return Err(Failure::Render);
    }
    file::replace(&source, &text).map_err(Failure::File)?;

    let mut done = String::from("\nDone. The keys are in the keyring, each read back:\n");
    for (found, reference) in document.moves.iter().zip(&references) {
        // Writing to a String cannot fail.
        let _ = writeln!(done, "  {}  {reference}", found.variable);
    }
    done.push_str(
        "Copies made before (backups, git history) still hold the old text: replace those keys.\n",
    );
    say(out, &done)
}

fn say(out: &mut dyn Write, text: &str) -> Result<(), Failure> {
    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .map_err(Failure::Output)
}

fn scan(source: &Source, names: &[String]) -> Result<Document, JsonError> {
    scan_text(&source.path, &source.text, names)
}

fn scan_text(path: &Path, text: &str, names: &[String]) -> Result<Document, JsonError> {
    if text.trim_start().starts_with('{') {
        mcp_json::scan(text, names)
    } else {
        Ok(env_file::scan(text, &service_for(path), names))
    }
}

/// The folder an env file is in names its keys: `~/.config/bentoo/secrets` gives `bentoo`.
fn service_for(path: &Path) -> String {
    path.parent()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().trim_start_matches('.').to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "env".to_owned())
}

/// Stores the key under its name, or the first free one after it, and reads it back.
async fn place<S: SecretStore>(
    found: &Move,
    store: &S,
    timeout: Duration,
) -> Result<Reference, Failure> {
    let failed = |reason| Failure::Store {
        place: found.place.clone(),
        variable: found.variable.clone(),
        reason,
    };
    for number in 1..=MAX_NAMES {
        let reference = numbered(&found.wanted, number);
        match lookup(store, &reference, timeout).await {
            Ok(value) if *value == *found.value => return Ok(reference),
            Ok(_) | Err(Reason::Store(StoreError::Ambiguous(_))) => {}
            Err(Reason::NotFound) => {
                create(store, &reference, &found.value, timeout)
                    .await
                    .map_err(failed)?;
                let back = lookup(store, &reference, timeout).await.map_err(failed)?;
                if *back != *found.value {
                    return Err(Failure::Mismatch {
                        place: found.place.clone(),
                        variable: found.variable.clone(),
                    });
                }
                return Ok(reference);
            }
            Err(reason) => return Err(failed(reason)),
        }
    }
    Err(Failure::TooManyNames {
        place: found.place.clone(),
        variable: found.variable.clone(),
    })
}

fn numbered(wanted: &Reference, number: usize) -> Reference {
    if number == 1 {
        return wanted.clone();
    }
    // Valid with the suffix when it was valid without it.
    Reference::new(wanted.service(), &format!("{}-{number}", wanted.account()))
        .unwrap_or_else(|_| wanted.clone())
}

async fn create<S: SecretStore>(
    store: &S,
    reference: &Reference,
    value: &SecretValue,
    timeout: Duration,
) -> Result<(), Reason> {
    match tokio::time::timeout(timeout, store.create(reference, value)).await {
        Err(_) => Err(Reason::Timeout),
        Ok(result) => result.map_err(Reason::Store),
    }
}

fn plan_text(given: &Path, source: &Source, document: &Document) -> String {
    let mut text = String::new();
    // Writing to a String cannot fail, here and below.
    let _ = writeln!(text, "{}", escape(&given.display().to_string()));
    if document.moves.is_empty() {
        text.push_str("  no key in plain text that can be moved\n");
    }
    for found in &document.moves {
        let _ = writeln!(
            text,
            "  {}  {}\n    - in plain text\n    + {}",
            escape(&found.place),
            found.variable,
            found.wanted
        );
    }
    if !document.skipped.is_empty() {
        text.push_str("\nNot moved, look at these yourself:\n");
        for skipped in &document.skipped {
            let _ = writeln!(
                text,
                "  {}  {}: {}",
                escape(&skipped.place),
                escape(&skipped.name),
                skipped.reason
            );
        }
    }
    if document.moves.is_empty() {
        return text;
    }
    text.push('\n');
    text.push_str(match document.kind {
        Kind::McpJson => {
            "Each server above will start through azukari (azukari --env NAME -- command).\n"
        }
        Kind::EnvFile => {
            "The program that reads this file will see the reference, not the key: start it with\n\
             azukari --env NAME, or have it call azukari get.\n"
        }
    });
    if source.path.file_name().is_some_and(|n| n == ".claude.json") {
        text.push_str(
            "Close Claude Code first: it saves this file while it runs and could put a key back.\n",
        );
    }
    text.push_str("A name the keyring already uses for another value gets -2 at its end.\n");
    text
}

#[cfg(test)]
#[path = "import_tests.rs"]
mod tests;
