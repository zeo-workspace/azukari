//! `check [--json] [--env NAME]... [FILE…]`: whether each reference resolves, without
//! its value (R9). It neither opens the safe nor asks the operator (review M1): a health
//! command that raises windows trains them to approve unexpected ones.
//!
//! Sources: the files given (references scanned out of their text, by line, in any
//! format); else the variables named with `--env` (exactly what an exec would
//! resolve); else every reference in the environment.

use crate::reference::{self, OLD_HINT, RefError, Reference};
use crate::resolve::{Failure, Reason, named_reference};
use crate::store::SecretStore;
use serde::Serialize;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub source: String,
    /// `None` when the text did not parse: it may be a literal key.
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Default)]
pub struct Report {
    pub items: Vec<Item>,
}

#[derive(Serialize)]
struct JsonReport<'a> {
    ok: bool,
    checked: usize,
    items: &'a [Item],
}

impl Report {
    pub fn ok(&self) -> bool {
        self.items.iter().all(|item| item.status == "ok")
    }

    pub fn to_json(&self) -> Vec<u8> {
        let report = JsonReport {
            ok: self.ok(),
            checked: self.items.len(),
            items: &self.items,
        };
        let mut out = serde_json::to_vec(&report).unwrap_or_default();
        out.push(b'\n');
        out
    }

    pub fn to_text(&self) -> Vec<u8> {
        use std::fmt::Write as _;
        // Writing to a String cannot fail.
        let mut out = String::new();
        for item in &self.items {
            let reference = item.reference.as_deref().unwrap_or("-");
            let _ = writeln!(
                out,
                "{:<16} {reference}  {}",
                item.status,
                escape(&item.source)
            );
        }
        let failing = self.items.iter().filter(|item| item.status != "ok").count();
        let _ = writeln!(
            out,
            "{} reference(s) checked, {failing} failing",
            self.items.len()
        );
        out.into_bytes()
    }
}

/// Control characters as `\u{…}`: an env name or a path must not drive the terminal
/// (review I5), and a command must not be shown in another order than it runs or with a part
/// that cannot be seen. JSON output is escaped by `serde_json` already.
pub fn escape(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() || is_unseen(c) {
                c.escape_unicode().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// Marks that turn the text around or take no room. Not the two joiners (U+200C, U+200D):
/// scripts and emoji need them.
fn is_unseen(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{200b}'
        | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
        | '\u{3164}' | '\u{feff}' | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}'
        | '\u{e0000}'..='\u{e0fff}')
}

enum Found {
    Reference(Reference),
    Problem(&'static str, Option<String>),
}

pub fn check<S: SecretStore>(
    files: &[PathBuf],
    names: &[OsString],
    env: &[(OsString, OsString)],
    store: &S,
) -> Report {
    let found = if !files.is_empty() {
        from_files(files)
    } else if !names.is_empty() {
        from_names(names, env)
    } else {
        from_env(env)
    };
    let mut wanted: Vec<Reference> = found
        .iter()
        .filter_map(|(_, one)| match one {
            Found::Reference(reference) => Some(reference.clone()),
            Found::Problem(..) => None,
        })
        .collect();
    wanted.sort();
    wanted.dedup();
    let answers = if wanted.is_empty() {
        Vec::new()
    } else {
        store.probe(&wanted)
    };
    let outcomes: BTreeMap<Reference, (&'static str, Option<String>)> = wanted
        .into_iter()
        .zip(answers.into_iter().map(|answer| {
            let reason = match answer {
                Ok(true) => return ("ok", None),
                Ok(false) => Reason::NotFound,
                Err(error) => Reason::Store(error),
            };
            (reason.code(), reason.detail())
        }))
        .collect();
    let items = found
        .into_iter()
        .map(|(source, found)| match found {
            Found::Problem(status, detail) => Item {
                source,
                reference: None,
                status,
                detail,
            },
            Found::Reference(reference) => {
                let (status, detail) = outcomes
                    .get(&reference)
                    .cloned()
                    .unwrap_or(("not_checked", None));
                Item {
                    source,
                    reference: Some(reference.to_string()),
                    status,
                    detail,
                }
            }
        })
        .collect();
    Report { items }
}

fn malformed(error: &RefError) -> Found {
    let detail = if *error == RefError::Old {
        OLD_HINT
    } else {
        error.code()
    };
    Found::Problem("malformed", Some(detail.to_owned()))
}

fn problem(failure: &Failure) -> Found {
    match failure {
        Failure::Malformed { error, .. } => malformed(error),
        Failure::Embedded { .. } => Found::Problem("embedded", None),
        Failure::NotAReference { .. } => Found::Problem("not_a_reference", None),
        // Any other failure is a problem too: fail closed, never "ok".
        other => Found::Problem("invalid", Some(other.code().to_owned())),
    }
}

fn from_env(env: &[(OsString, OsString)]) -> Vec<(String, Found)> {
    let mut found = Vec::new();
    for (name, value) in env {
        if !reference::contains_one(value.as_bytes()) {
            continue;
        }
        let var = name.to_string_lossy().into_owned();
        let entry = match named_reference(&var, value) {
            Ok(reference) => Found::Reference(reference),
            Err(failure) => problem(&failure),
        };
        found.push((format!("env:{var}"), entry));
    }
    found
}

fn from_names(names: &[OsString], env: &[(OsString, OsString)]) -> Vec<(String, Found)> {
    names
        .iter()
        .map(|name| {
            let var = name.to_string_lossy().into_owned();
            let values: Vec<&OsString> = env
                .iter()
                .filter(|(k, _)| k == name)
                .map(|(_, v)| v)
                .collect();
            let entry = match values.as_slice() {
                [] => Found::Problem("not_set", None),
                [value] => match named_reference(&var, value) {
                    Ok(reference) => Found::Reference(reference),
                    Err(failure) => problem(&failure),
                },
                _ => Found::Problem("duplicate_env", None),
            };
            (format!("env:{var}"), entry)
        })
        .collect()
}

fn from_files(files: &[PathBuf]) -> Vec<(String, Found)> {
    let mut found = Vec::new();
    for path in files {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                found.push((
                    path.display().to_string(),
                    Found::Problem("unreadable", Some(error.to_string())),
                ));
                continue;
            }
        };
        let text = String::from_utf8_lossy(&bytes);
        for (number, line) in text.lines().enumerate() {
            for embedded in reference::scan(line) {
                let source = format!("{}:{}", path.display(), number + 1);
                let entry = match embedded.parsed {
                    Ok(reference) => Found::Reference(reference),
                    Err(error) => malformed(&error),
                };
                found.push((source, entry));
            }
        }
    }
    found
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
