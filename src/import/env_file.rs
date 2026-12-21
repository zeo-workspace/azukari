//! `NAME=value` files (`.env`, a program's `secrets`), read strictly: a line whose value
//! a shell or a dotenv reader could take in two ways is reported, never guessed.

use super::document::{Document, Kind, Move, Skipped, plain_component};
use crate::cli::is_env_name;
use crate::plaintext::looks_like_secret;
use crate::reference::Reference;
use crate::store::SecretValue;

/// `service` names the references: `secret://SERVICE/NAME`.
pub fn scan(text: &str, service: &str, only: &[String]) -> Document {
    let mut document = Document::new(Kind::EnvFile);
    let mut start = 0;
    for (index, line) in text.split_inclusive('\n').enumerate() {
        let line_start = start;
        start += line.len();
        let Some((name, raw, offset)) = assignment(line) else {
            continue;
        };
        let (value, readable) = match unquote(raw) {
            Some(value) => (value, true),
            None => (raw, false),
        };
        let wanted = if only.is_empty() {
            looks_like_secret(name, value)
        } else {
            only.iter().any(|only| only == name) && !crate::plaintext::is_indirect(value)
        };
        if !wanted {
            continue;
        }
        let place = format!("line {}", index + 1);
        let mut skip = |reason| {
            document.skipped.push(Skipped {
                place: place.clone(),
                name: name.to_owned(),
                reason,
            });
        };
        if !readable {
            skip("its quoting can be read in more than one way");
            continue;
        }
        if value.is_empty() {
            skip("the value is empty");
            continue;
        }
        let Ok(wanted) = Reference::new(&plain_component(service), name) else {
            skip("no reference can be made of its name");
            continue;
        };
        let from = line_start + offset;
        document.moves.push(Move {
            place,
            variable: name.to_owned(),
            wanted,
            value: SecretValue::new(value.as_bytes().to_vec()),
            range: from..from + raw.len(),
        });
    }
    document
}

/// The name, the text right of `=` without its trailing blanks, and where that starts.
/// A leading blank stays, and makes the value ambiguous: a shell reads `A= b` as an empty
/// `A` for the command `b`.
fn assignment(line: &str) -> Option<(&str, &str, usize)> {
    let trimmed = line.trim_start();
    let trimmed = trimmed
        .strip_prefix("export ")
        .map_or(trimmed, str::trim_start);
    let (name, rest) = trimmed.split_once('=')?;
    if !is_env_name(name) {
        return None;
    }
    Some((name, rest.trim_end(), line.len() - rest.len()))
}

/// The value `raw` stands for when every reader agrees on it.
fn unquote(raw: &str) -> Option<&str> {
    if let Some(inner) = raw.strip_prefix('\'') {
        return inner.strip_suffix('\'').filter(|v| !v.contains('\''));
    }
    if let Some(inner) = raw.strip_prefix('"') {
        return inner
            .strip_suffix('"')
            .filter(|v| !v.contains(['"', '\\', '$', '`']));
    }
    (!raw.contains(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '"' | '\'' | '\\' | '$' | '`' | '#' | ';' | '&' | '|' | '<' | '>' | '(' | ')'
            )
    }))
    .then_some(raw)
}

#[cfg(test)]
#[path = "env_file_tests.rs"]
mod tests;
