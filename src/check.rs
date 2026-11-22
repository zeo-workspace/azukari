//! `check [--json] [FILE…]`: whether each reference resolves, without its value (R9).
//! With no file it checks azukari's own environment — exactly what an exec would
//! resolve, so it doubles as a health command. With files it scans their text for
//! references (any format: JSON, JSONC, TOML), reporting each by file and line.

use crate::reference::{self, Reference};
use crate::resolve::{Failure, Reason, elapsed_ms, env_reference, lookup};
use crate::store::SecretStore;
use serde::Serialize;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub source: String,
    /// Canonical reference; `None` when the text did not parse, since a malformed
    /// reference may be a literal key.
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
            let _ = writeln!(out, "{:<12} {reference}  {}", item.status, item.source);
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

enum Found {
    Reference(Reference),
    Problem(&'static str, Option<String>),
}

pub async fn check<S: SecretStore>(
    files: &[PathBuf],
    _names: &[OsString],
    env: &[(OsString, OsString)],
    store: &S,
    timeout: Duration,
) -> Report {
    let found = if files.is_empty() {
        from_env(env)
    } else {
        from_files(files)
    };
    let mut cache: BTreeMap<Reference, (&'static str, u64, Option<String>)> = BTreeMap::new();
    let mut items = Vec::with_capacity(found.len());
    for (source, found) in found {
        let item = match found {
            Found::Problem(status, detail) => Item {
                source,
                reference: None,
                status,
                ms: None,
                detail,
            },
            Found::Reference(reference) => {
                if !cache.contains_key(&reference) {
                    let started = Instant::now();
                    // The value, if any, is dropped (and wiped) right here.
                    let outcome = match lookup(store, &reference, timeout).await {
                        Ok(_) => ("ok", None),
                        Err(reason) => (reason.code(), reason_detail(&reason)),
                    };
                    cache.insert(
                        reference.clone(),
                        (outcome.0, elapsed_ms(started), outcome.1),
                    );
                }
                let (status, ms, detail) =
                    cache.get(&reference).cloned().unwrap_or(("ok", 0, None));
                Item {
                    source,
                    reference: Some(reference.to_string()),
                    status,
                    ms: Some(ms),
                    detail,
                }
            }
        };
        items.push(item);
    }
    Report { items }
}

fn reason_detail(reason: &Reason) -> Option<String> {
    match reason {
        Reason::Store(error) => error.detail().map(str::to_owned),
        Reason::NotFound | Reason::Timeout | Reason::EmptyOrLocked => None,
    }
}

fn from_env(env: &[(OsString, OsString)]) -> Vec<(String, Found)> {
    let mut found = Vec::new();
    for (name, value) in env {
        let var = name.to_string_lossy().into_owned();
        let entry = match env_reference(&var, value) {
            Ok(Some(reference)) => Found::Reference(reference),
            Ok(None) => continue,
            Err(Failure::Malformed { error, .. }) => {
                Found::Problem("malformed", Some(error.code().to_owned()))
            }
            Err(failure) => Found::Problem("embedded", Some(failure.code().to_owned())),
        };
        found.push((format!("env:{var}"), entry));
    }
    found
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
