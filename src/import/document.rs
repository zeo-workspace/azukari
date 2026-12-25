//! What `import` found in a file, and the text it would write. Edits are byte ranges of
//! the original: nothing else in the file is reformatted, reordered or rewritten.

use crate::reference::Reference;
use crate::secret::Details;
use crate::store::SecretValue;
use std::ops::Range;
use std::path::PathBuf;
use zeroize::Zeroizing;

/// Where the value to keep is now.
#[derive(Clone, Debug)]
pub enum Origin {
    /// In the file.
    Text(SecretValue),
    /// In the keyring, where azukari 0.3 looked for a `secret://` reference.
    Keyring { service: String, account: String },
}

/// A place in the file that a reference is to take.
#[derive(Debug)]
pub struct Move {
    /// Where it is, for people: `figma`, `line 3`.
    pub place: String,
    pub details: Details,
    /// The project the file itself names for it.
    pub project: Option<PathBuf>,
    pub origin: Origin,
    /// The text the reference replaces.
    pub range: Range<usize>,
    /// Whether the reference goes in quotes of its own.
    pub quoted: bool,
}

/// Looks like a key, and `import` cannot move it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Skipped {
    pub place: String,
    pub name: String,
    pub reason: &'static str,
}

#[derive(Debug)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// JSON with `mcpServers`: `.mcp.json`, `~/.claude.json`.
    McpJson,
    /// `NAME=value` lines.
    EnvFile,
    /// Anything else, read only for old references.
    Text,
}

#[derive(Debug)]
pub struct Document {
    pub kind: Kind,
    pub moves: Vec<Move>,
    pub skipped: Vec<Skipped>,
    /// Edits that do not depend on the final references: azukari in front of a command.
    pub wraps: Vec<Edit>,
}

impl Document {
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            moves: Vec::new(),
            skipped: Vec::new(),
            wraps: Vec::new(),
        }
    }

    /// The file's new text, with `references[i]` in the place of `moves[i]`, and the old
    /// text where there is none. `None` when an edit does not fit the text: a bug, refused
    /// rather than written.
    pub fn render(&self, text: &str, references: &[Option<String>]) -> Option<Zeroizing<String>> {
        if references.len() != self.moves.len() {
            return None;
        }
        let mut edits: Vec<(Range<usize>, String)> = self
            .wraps
            .iter()
            .map(|edit| (edit.range.clone(), edit.text.clone()))
            .collect();
        for (found, reference) in self.moves.iter().zip(references) {
            let Some(reference) = reference else { continue };
            // A reference has nothing to escape in JSON, YAML or TOML.
            let text = if found.quoted {
                format!("\"{reference}\"")
            } else {
                reference.clone()
            };
            edits.push((found.range.clone(), text));
        }
        edits.sort_by_key(|(range, _)| (range.start, range.end));
        let grown: usize = edits.iter().map(|(_, new)| new.len()).sum();
        let mut out = Zeroizing::new(String::with_capacity(text.len() + grown));
        let mut cursor = 0;
        for (range, new) in edits {
            out.push_str(text.get(cursor..range.start)?);
            out.push_str(&new);
            cursor = range.end;
        }
        out.push_str(text.get(cursor..)?);
        Some(out)
    }
}

/// How a reference is written: with its variable, or the ID alone.
pub fn spelled(reference: &Reference, code_only: bool) -> String {
    if code_only {
        reference.short()
    } else {
        reference.to_string()
    }
}

/// `details` with names that came from a file made fit to keep.
pub fn tidy(mut details: Details) -> Details {
    for text in [&mut details.name, &mut details.service, &mut details.site] {
        *text = one_line(text);
    }
    if details.check().is_err() {
        // Only the name of a group azukari keeps for itself is left to object to.
        details.service.clear();
    }
    details
}

fn one_line(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if out.len() + c.len_utf8() > 200 {
            break;
        }
        out.push(if c.is_control() { ' ' } else { c });
    }
    out.trim().to_owned()
}
