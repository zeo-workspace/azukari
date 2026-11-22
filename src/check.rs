//! `check [--json] [--env NAME]... [FILE…]`: whether each reference resolves, without
//! its value (R9). It probes — search and lock state — and never reads a secret
//! (review M1): under `KeePassXC` every read is a confirmation prompt, and a health
//! command that raises prompts trains the operator to approve unexpected ones.
//!
//! Sources: the files given (references scanned out of their text, by line, in any
//! format); else the variables named with `--env` (exactly what an exec would
//! resolve); else every reference in the environment.

use crate::reference::{self, Reference};
use crate::resolve::{Failure, Reason, elapsed_ms, named_reference};
use crate::store::SecretStore;
use serde::Serialize;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub source: String,
    /// Redacted reference (service and a hash of the account); `None` when the text did
    /// not parse, since a malformed reference may be a literal key.
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ms: Option<u64>,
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
/// (review I5). JSON output is escaped by `serde_json` already.
fn escape(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() {
                c.escape_unicode().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

enum Found {
    Reference(Reference),
    Problem(&'static str, Option<String>),
}

#[derive(Clone)]
struct Outcome {
    status: &'static str,
    ms: u64,
    detail: Option<String>,
}

pub async fn check<S: SecretStore>(
    files: &[PathBuf],
    names: &[OsString],
    env: &[(OsString, OsString)],
    store: &S,
    timeout: Duration,
) -> Report {
    let found = if !files.is_empty() {
        from_files(files)
    } else if !names.is_empty() {
        from_names(names, env)
    } else {
        from_env(env)
    };
    let mut cache: BTreeMap<Reference, Outcome> = BTreeMap::new();
    // Once the store itself is gone or hung, every later reference gets the same
    // answer without asking again: one timeout in total, not one per reference (L2).
    let mut store_down: Option<Outcome> = None;
    let mut items = Vec::with_capacity(found.len());
    for (source, found) in found {
        let reference = match found {
            Found::Problem(status, detail) => {
                items.push(Item {
                    source,
                    reference: None,
                    status,
                    ms: None,
                    detail,
                });
                continue;
            }
            Found::Reference(reference) => reference,
        };
        let outcome = if let Some(known) = cache.get(&reference) {
            known.clone()
        } else if let Some(down) = &store_down {
            down.clone()
        } else {
            let started = Instant::now();
            let result = probe(store, &reference, timeout).await;
            let outcome = match &result {
                Ok(()) => Outcome {
                    status: "ok",
                    ms: elapsed_ms(started),
                    detail: None,
                },
                Err(reason) => Outcome {
                    status: reason.code(),
                    ms: elapsed_ms(started),
                    detail: reason.detail(),
                },
            };
            if result.as_ref().is_err_and(Reason::is_store_wide) {
                store_down = Some(outcome.clone());
            }
            cache.insert(reference.clone(), outcome.clone());
            outcome
        };
        items.push(Item {
            source,
            reference: Some(reference.redacted()),
            status: outcome.status,
            ms: Some(outcome.ms),
            detail: outcome.detail,
        });
    }
    Report { items }
}

async fn probe<S: SecretStore>(
    store: &S,
    reference: &Reference,
    timeout: Duration,
) -> Result<(), Reason> {
    match tokio::time::timeout(timeout, store.probe(reference)).await {
        Err(_) => Err(Reason::Timeout),
        Ok(Err(error)) => Err(Reason::Store(error)),
        Ok(Ok(false)) => Err(Reason::NotFound),
        Ok(Ok(true)) => Ok(()),
    }
}

fn problem(failure: &Failure) -> Found {
    match failure {
        Failure::Malformed { error, .. } => {
            Found::Problem("malformed", Some(error.code().to_owned()))
        }
        Failure::Embedded { .. } => Found::Problem("embedded", None),
        Failure::NotAReference { .. } => Found::Problem("not_a_reference", None),
        // Any other failure is a problem too: fail closed, never "ok".
        other => Found::Problem("invalid", Some(other.code().to_owned())),
    }
}

fn from_env(env: &[(OsString, OsString)]) -> Vec<(String, Found)> {
    let mut found = Vec::new();
    for (name, value) in env {
        if !reference::contains_scheme(value.as_bytes()) {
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
                    Err(error) => Found::Problem("malformed", Some(error.code().to_owned())),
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
