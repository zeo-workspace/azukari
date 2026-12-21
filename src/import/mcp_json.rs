//! JSON with `mcpServers`: a project's `.mcp.json`, and Claude Code's `~/.claude.json`,
//! which also has them per project.
//!
//! Read through `RawValue`, whose slices point into the original text: that gives the
//! byte range of each value, so a 600 KB file changes only where a key was.

use super::document::{Document, Edit, Kind, Move, Skipped, plain_component};
use crate::cli::{self, Mode, is_env_name};
use crate::plaintext::{
    argument_looks_secret, header_looks_secret, is_indirect, looks_like_secret,
};
use crate::reference::{self, Reference};
use crate::store::SecretValue;
use serde::de::{Deserialize, Deserializer, Error as _, MapAccess, Visitor};
use serde_json::value::RawValue;
use std::ffi::OsString;
use std::fmt;
use std::ops::Range;
use std::path::Path;
use zeroize::Zeroizing;

/// The service Zeo stores a moved MCP key under (its patch 0271); one name for both.
const SERVICE: &str = "zeo-mcp";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JsonError {
    /// Not JSON, or an object with the same key twice: which one counts is the reader's
    /// choice. The parser's own message is not kept: it can quote the text.
    Invalid,
    NoServers,
}

/// An object's members in order. A repeated key is an error.
struct Members<'a>(Vec<(String, &'a RawValue)>);

impl<'de> Deserialize<'de> for Members<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Collect;
        impl<'de> Visitor<'de> for Collect {
            type Value = Members<'de>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut seen = std::collections::HashSet::new();
                let mut members = Vec::new();
                while let Some((key, value)) = map.next_entry::<String, &'de RawValue>()? {
                    if !seen.insert(key.clone()) {
                        return Err(A::Error::custom("a key appears twice"));
                    }
                    members.push((key, value));
                }
                Ok(Members(members))
            }
        }
        deserializer.deserialize_map(Collect)
    }
}

impl<'a> Members<'a> {
    fn get(&self, key: &str) -> Option<&'a RawValue> {
        self.0.iter().find(|(name, _)| name == key).map(|(_, v)| *v)
    }

    /// The members of the object at `key`; `None` when it is absent or another type.
    fn object(&self, key: &str) -> Result<Option<Members<'a>>, JsonError> {
        self.get(key).map_or(Ok(None), object)
    }
}

fn object(raw: &RawValue) -> Result<Option<Members<'_>>, JsonError> {
    if !raw.get().starts_with('{') {
        return Ok(None);
    }
    serde_json::from_str(raw.get())
        .map(Some)
        .map_err(|_| JsonError::Invalid)
}

fn string(raw: &RawValue) -> Option<Zeroizing<String>> {
    serde_json::from_str::<String>(raw.get())
        .ok()
        .map(Zeroizing::new)
}

/// Where `raw`, a slice of `text`, sits in it.
fn range_in(text: &str, raw: &RawValue) -> Range<usize> {
    let start = raw.get().as_ptr().addr() - text.as_ptr().addr();
    start..start + raw.get().len()
}

pub fn scan(text: &str, only: &[String]) -> Result<Document, JsonError> {
    let root: Members<'_> = serde_json::from_str(text).map_err(|_| JsonError::Invalid)?;
    let mut document = Document::new(Kind::McpJson);
    let mut any = false;
    if let Some(servers) = root.object("mcpServers")? {
        any = true;
        scan_servers(text, &servers, "", only, &mut document)?;
    }
    if let Some(projects) = root.object("projects")? {
        any = true;
        for (path, project) in &projects.0 {
            let Some(project) = object(project)? else {
                continue;
            };
            if let Some(servers) = project.object("mcpServers")? {
                scan_servers(text, &servers, path, only, &mut document)?;
            }
        }
    }
    if any {
        Ok(document)
    } else {
        Err(JsonError::NoServers)
    }
}

fn scan_servers(
    text: &str,
    servers: &Members<'_>,
    project: &str,
    only: &[String],
    document: &mut Document,
) -> Result<(), JsonError> {
    for (server, raw) in &servers.0 {
        let Some(entry) = object(raw)? else { continue };
        let place = if project.is_empty() {
            server.clone()
        } else {
            format!("{server} ({project})")
        };
        let skipped = |name: &str, reason| Skipped {
            place: place.clone(),
            name: name.to_owned(),
            reason,
        };
        for (name, value) in entry.object("headers")?.map_or_else(Vec::new, |m| m.0) {
            if string(value).is_some_and(|value| header_looks_secret(&name, &value)) {
                document
                    .skipped
                    .push(skipped(&name, "a header: use headersHelper with azukari"));
            }
        }
        let args = arguments(&entry);
        if args
            .iter()
            .flatten()
            .any(|argument| argument_looks_secret(argument))
        {
            document.skipped.push(skipped(
                "args",
                "in the command's arguments: only a variable can hold a reference",
            ));
        }

        let mut found = Vec::new();
        for (variable, raw) in entry.object("env")?.map_or_else(Vec::new, |m| m.0) {
            let Some(value) = string(raw) else { continue };
            let wanted = if only.is_empty() {
                looks_like_secret(&variable, &value)
            } else {
                only.contains(&variable) && !is_indirect(&value)
            };
            if !wanted {
                continue;
            }
            if !is_env_name(&variable) {
                document
                    .skipped
                    .push(skipped(&variable, "azukari cannot name this variable"));
            } else if value.is_empty() || value.contains('\0') {
                document
                    .skipped
                    .push(skipped(&variable, "the value is empty or holds a NUL byte"));
            } else {
                found.push((variable, value, range_in(text, raw)));
            }
        }
        if found.is_empty() {
            continue;
        }
        let names: Vec<&str> = found.iter().map(|(name, ..)| name.as_str()).collect();
        match wrap(text, &entry, args.as_deref(), &names) {
            Ok(edits) => document.wraps.extend(edits),
            Err(reason) => {
                for name in names {
                    document.skipped.push(skipped(name, reason));
                }
                continue;
            }
        }
        for (variable, value, range) in found {
            let account = plain_component(&format!("{server}.{variable}"));
            // Neither part can be empty or hold a control character here.
            let wanted = Reference::new(SERVICE, &account).map_err(|_| JsonError::Invalid)?;
            document.moves.push(Move {
                place: place.clone(),
                variable,
                wanted,
                value: SecretValue::new(value.as_bytes().to_vec()),
                range,
            });
        }
    }
    Ok(())
}

/// The entry's `args`: empty when absent, `None` when they are not all strings.
fn arguments(entry: &Members<'_>) -> Option<Vec<String>> {
    entry
        .get("args")
        .map_or(Some(Vec::new()), |raw| serde_json::from_str(raw.get()).ok())
}

/// The edits that start the entry's command through azukari, naming `names`.
fn wrap(
    text: &str,
    entry: &Members<'_>,
    args: Option<&[String]>,
    names: &[&str],
) -> Result<Vec<Edit>, &'static str> {
    let command_raw = entry.get("command").ok_or("the server has no command")?;
    let command = string(command_raw).ok_or("the server's command is not text")?;
    let args = args.ok_or("the server's arguments are not all text")?;
    let is_azukari = Path::new(command.as_str())
        .file_name()
        .is_some_and(|name| name == "azukari");

    let mut added: Vec<String> = Vec::new();
    let mut edits = Vec::new();
    let mut add_name = |name: &str| {
        added.push("\"--env\"".to_owned());
        // An environment variable's name needs no escaping.
        added.push(format!("\"{name}\""));
    };
    if is_azukari {
        let Ok(cli::Invocation {
            mode: Mode::Exec {
                names: known, fds, ..
            },
            ..
        }) = cli::parse(args.iter().map(OsString::from))
        else {
            return Err("azukari already starts it, in a way import does not change");
        };
        for name in names {
            if fds.iter().any(|fd| fd == name) {
                return Err("azukari already passes it with --fd");
            }
            if !known.iter().any(|known| known == name) {
                add_name(name);
            }
        }
    } else {
        // azukari refuses these, so the server would stop starting.
        if reference::contains_scheme(command.as_bytes())
            || args
                .iter()
                .any(|a| reference::contains_scheme(a.as_bytes()))
        {
            return Err("its arguments hold a reference, which azukari refuses");
        }
        for name in names {
            add_name(name);
        }
        added.push("\"--\"".to_owned());
        added.push(command_raw.get().to_owned());
        edits.push(Edit {
            range: range_in(text, command_raw),
            text: "\"azukari\"".to_owned(),
        });
    }
    if added.is_empty() {
        return Ok(edits);
    }
    edits.push(if let Some(raw) = entry.get("args") {
        insert_first(text, raw, &added)
    } else {
        let end = range_in(text, command_raw).end;
        Edit {
            range: end..end,
            text: format!(", \"args\": [{}]", added.join(", ")),
        }
    });
    Ok(edits)
}

/// `added` before the first element of the array `raw`, spaced as that element is.
fn insert_first(text: &str, raw: &RawValue, added: &[String]) -> Edit {
    let inner = raw.get().get(1..).unwrap_or("");
    let blank = &inner[..inner.len() - inner.trim_start().len()];
    let start = range_in(text, raw).start + 1;
    if inner.trim_start().starts_with(']') {
        return Edit {
            range: start..start,
            text: added.join(", "),
        };
    }
    let at = start + blank.len();
    let separator = format!(",{}", if blank.is_empty() { " " } else { blank });
    Edit {
        range: at..at,
        text: added.join(&separator) + &separator,
    }
}

#[cfg(test)]
#[path = "mcp_json_tests.rs"]
mod tests;
