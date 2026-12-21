//! What `import` found in a file, and the text it would write. Edits are byte ranges of
//! the original: nothing else in the file is reformatted, reordered or rewritten.

use crate::reference::Reference;
use crate::store::SecretValue;
use std::ops::Range;
use zeroize::Zeroizing;

/// A value to move.
#[derive(Debug)]
pub struct Move {
    /// Where it is, for people: `mcpServers.figma`, `line 3`.
    pub place: String,
    pub variable: String,
    /// The reference to store it under, unless another value already has that name.
    pub wanted: Reference,
    pub value: SecretValue,
    /// The text the reference replaces.
    pub range: Range<usize>,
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

    /// The file's new text, with `references[i]` in the place of `moves[i]`. `None` when an
    /// edit does not fit the text: a bug, refused rather than written.
    pub fn render(&self, text: &str, references: &[Reference]) -> Option<Zeroizing<String>> {
        if references.len() != self.moves.len() {
            return None;
        }
        let mut edits: Vec<(Range<usize>, String)> = self
            .wraps
            .iter()
            .map(|edit| (edit.range.clone(), edit.text.clone()))
            .collect();
        for (found, reference) in self.moves.iter().zip(references) {
            // The canonical spelling needs no escaping in JSON nor quoting in a shell.
            let reference = match self.kind {
                Kind::McpJson => format!("\"{reference}\""),
                Kind::EnvFile => reference.to_string(),
            };
            edits.push((found.range.clone(), reference));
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

/// `text` as one component of a reference, spelled without escapes: what is outside the
/// reference alphabet becomes `-`, as Zeo's Secrets page does.
pub fn plain_component(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect()
}
