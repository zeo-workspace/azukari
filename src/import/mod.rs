//! `import [--apply] [--env NAME]... FILE`: moves the keys a configuration file holds in
//! plain text to the safe, and what its old `secret://` references named; both leave a
//! reference in their place.
//!
//! - Without `--apply` it only shows what it would do: no safe is opened, no keyring read.
//! - With it, every value is stored **and read back** before the file changes; anything that
//!   fails leaves the file as it was. A second run takes up from there: a value already
//!   stored is used, not stored again.
//! - An old reference whose value is nowhere stays, and is listed; the rest still moves.
//! - No copy of the old file is kept: it would hold the keys in plain text, which is what
//!   the command exists to end. The read-back is what makes that safe.
//! - Output and logs name places, variables and references. Never a value, its length or
//!   a part of it.

pub mod document;
pub mod env_file;
pub mod file;
pub mod mcp_json;
pub mod old;
mod report;

use crate::agent::commands;
use crate::agent::vault::git_root;
use crate::cli::Where;
use crate::log::{Level, Logger};
use crate::reference::Reference;
use crate::resolve::{Reason, lookup};
use crate::secret::Home;
use crate::store::{Keeper, NewSecret, SecretValue};
use document::{Document, Kind, Move, Origin, spelled};
use mcp_json::JsonError;
use old::OldPlace;
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Request {
    pub apply: bool,
    /// The variables to move; empty: those that look like a key.
    pub names: Vec<String>,
    pub file: PathBuf,
    /// `None`: the project the file is in, or the shared safe when it is in none.
    pub home: Option<Where>,
    /// Write references without the variable.
    pub code_only: bool,
}

/// Returns the exit code: 0, or 2 when something failed or was left behind.
pub fn import<S: Keeper>(
    request: &Request,
    store: &S,
    old: &dyn OldPlace,
    logger: &Logger,
    out: &mut dyn Write,
) -> u8 {
    match run(request, store, old, logger, out) {
        Ok(0) => 0,
        Ok(left) => {
            logger.log(
                Level::Error,
                "left_behind",
                json!({"file": request.file.display().to_string(), "references": left}),
            );
            2
        }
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
    /// The place given with `--project`.
    Place(String),
    Store(Reason),
    /// The store took the value and gave back another.
    Mismatch {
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
            Self::Place(detail) => ("no_place", json!({"detail": detail})),
            Self::Store(reason) => (
                "not_stored",
                json!({"reason": reason.code(), "detail": reason.detail()}),
            ),
            Self::Mismatch { place, variable } => (
                "not_stored",
                json!({"place": place, "var": variable, "reason": "read_back_differs"}),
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

/// How many old references stay in the file.
fn run<S: Keeper>(
    request: &Request,
    store: &S,
    old: &dyn OldPlace,
    logger: &Logger,
    out: &mut dyn Write,
) -> Result<usize, Failure> {
    let source = file::read(&request.file).map_err(Failure::File)?;
    let document = scan(&source.path, &source.text, &request.names).map_err(Failure::Json)?;
    let usual = match &request.home {
        Some(place) => commands::home(place).map_err(|(_, detail)| Failure::Place(detail))?,
        None => home_of_file(&source.path),
    };
    let homes: Vec<Home> = document
        .moves
        .iter()
        .map(|found| match (&found.project, &request.home) {
            (Some(project), None) => Home::Around(project.clone()),
            _ => usual.clone(),
        })
        .collect();
    say(
        out,
        &report::plan(&request.file, &source, &document, &homes),
    )?;
    if document.moves.is_empty() {
        return Ok(0);
    }
    if !request.apply {
        say(
            out,
            "\nNothing was changed. Run it again with --apply to do this.\n",
        )?;
        return Ok(0);
    }

    let kept = keep_all(&document.moves, &homes, store, old, logger)?;
    let references: Vec<Option<String>> = kept
        .iter()
        .map(|one| {
            let reference = one.as_ref().ok()?;
            Some(spelled(reference, request.code_only))
        })
        .collect();
    let left = references.iter().filter(|one| one.is_none()).count();
    if left < references.len() {
        let text = document
            .render(&source.text, &references)
            .ok_or(Failure::Render)?;
        check_new_text(&source.path, &text, &document, &request.names, left)?;
        file::replace(&source, &text).map_err(Failure::File)?;
    }
    say(
        out,
        &report::done(&document.moves, &kept, request.code_only),
    )?;
    Ok(left)
}

/// The new text must read as the same kind of file, with none of these keys left.
fn check_new_text(
    path: &Path,
    text: &str,
    document: &Document,
    names: &[String],
    left: usize,
) -> Result<(), Failure> {
    let in_text = |found: &&Move| matches!(found.origin, Origin::Text(_));
    let moved: Vec<String> = document
        .moves
        .iter()
        .filter(in_text)
        .map(|found| found.details.variable.clone())
        .collect();
    let names = if moved.is_empty() { names } else { &moved };
    let after = scan(path, text, names).map_err(|_| Failure::Render)?;
    let texts = after.moves.iter().filter(in_text).count();
    if texts > 0 || after.moves.len() != left || after.kind != document.kind {
        return Err(Failure::Render);
    }
    Ok(())
}

/// A reference for each move, or why its value was not found.
fn keep_all<S: Keeper>(
    moves: &[Move],
    homes: &[Home],
    store: &S,
    old: &dyn OldPlace,
    logger: &Logger,
) -> Result<Vec<Result<Reference, String>>, Failure> {
    let failed = |error| Failure::Store(Reason::Store(error));
    // The same old reference twice in a file is one secret.
    let mut names: Vec<String> = moves.iter().filter_map(|m| m.details.was.clone()).collect();
    names.sort();
    names.dedup();
    let known = if names.is_empty() {
        Vec::new()
    } else {
        store.once_was(&names, homes).map_err(failed)?
    };

    let mut new: Vec<NewSecret> = Vec::new();
    // For each move: a reference there is already, or a position in `new`.
    let mut planned: Vec<Result<Planned, String>> = Vec::new();
    for (found, home) in moves.iter().zip(homes) {
        let was = found.details.was.as_ref();
        let at = was.and_then(|was| names.binary_search(was).ok());
        if let Some(reference) = at.and_then(|at| known.get(at).cloned().flatten()) {
            planned.push(Ok(Planned::Known(reference)));
            continue;
        }
        if let Some(twin) = new
            .iter()
            .position(|one| was.is_some() && one.details.was.as_ref() == was)
        {
            planned.push(Ok(Planned::New(twin)));
            continue;
        }
        let value = match &found.origin {
            Origin::Text(value) => Ok(value.clone()),
            Origin::Keyring { service, account } => old.read(service, account),
        };
        planned.push(value.map(|value: SecretValue| {
            new.push(NewSecret {
                home: home.clone(),
                details: found.details.clone(),
                value,
            });
            Planned::New(new.len() - 1)
        }));
    }

    let stored = if new.is_empty() {
        Vec::new()
    } else {
        store.keep(&new).map_err(failed)?
    };
    let back = if stored.is_empty() {
        Vec::new()
    } else {
        lookup(store, &stored, logger)
    };
    for (one, back) in new.iter().zip(back) {
        if *back.map_err(Failure::Store)? != *one.value {
            let place = moves
                .iter()
                .find(|found| found.details == one.details)
                .map(|found| found.place.clone());
            return Err(Failure::Mismatch {
                place: place.unwrap_or_default(),
                variable: one.details.variable.clone(),
            });
        }
    }
    Ok(planned
        .into_iter()
        .map(|one| match one? {
            Planned::Known(reference) => Ok(reference),
            Planned::New(at) => stored
                .get(at)
                .cloned()
                .ok_or_else(|| "it was not stored".to_owned()),
        })
        .collect())
}

enum Planned {
    Known(Reference),
    New(usize),
}

fn say(out: &mut dyn Write, text: &str) -> Result<(), Failure> {
    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .map_err(Failure::Output)
}

fn scan(path: &Path, text: &str, names: &[String]) -> Result<Document, JsonError> {
    let (moves, skipped) = old::find(path, text);
    let is_json = text.trim_start().starts_with('{')
        || path
            .extension()
            .is_some_and(|extension| extension == "json" || extension == "jsonc");
    let read = if is_json {
        mcp_json::scan(text, names)
    } else {
        Ok(env_file::scan(text, &site_for(path), names))
    };
    let mut document = match read {
        Ok(document) => document,
        // Zeo's settings, which are JSON with comments and have no mcpServers.
        Err(_) if !moves.is_empty() || !skipped.is_empty() => Document::new(Kind::Text),
        // One of ours already.
        Err(_) if crate::reference::contains_one(text.as_bytes()) => Document::new(Kind::Text),
        Err(error) => return Err(error),
    };
    document.moves.extend(moves);
    document.skipped.extend(skipped);
    document.moves.sort_by_key(|found| found.range.start);
    Ok(document)
}

/// What the keys of a program's own folder are for: `~/.config/bentoo/secrets` gives
/// `bentoo`. In a project, the safe's name says it.
fn site_for(path: &Path) -> String {
    let Some(folder) = path.parent().filter(|_| home_of_file(path) == Home::Shared) else {
        return String::new();
    };
    folder.file_name().map_or_else(String::new, |name| {
        name.to_string_lossy().trim_start_matches('.').to_owned()
    })
}

/// The project a file is in, or the shared safe: a program's configuration is of no project.
fn home_of_file(path: &Path) -> Home {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    path.parent()
        .filter(|folder| git_root(folder, home.as_deref()).is_some())
        .map_or(Home::Shared, |folder| Home::Around(folder.to_owned()))
}

#[cfg(test)]
mod damaged_tests;

#[cfg(test)]
#[path = "import_tests.rs"]
mod tests;
