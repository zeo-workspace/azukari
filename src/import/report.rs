//! What `import` prints: places, variables and references, never a value.

use super::document::{Document, Kind, Move, Origin, spelled};
use super::file::Source;
use super::old::removal;
use crate::agent::vault::project_root;
use crate::check::escape;
use crate::reference::Reference;
use crate::secret::Home;
use std::fmt::Write as _;
use std::path::Path;

pub fn plan(given: &Path, source: &Source, document: &Document, homes: &[Home]) -> String {
    let mut text = String::new();
    // Writing to a String cannot fail, here and below.
    let _ = writeln!(text, "{}", escape(&given.display().to_string()));
    if document.moves.is_empty() {
        text.push_str("  no key in plain text that can be moved\n");
    }
    for (found, home) in document.moves.iter().zip(homes) {
        let now = match &found.origin {
            Origin::Text(_) => "in plain text",
            Origin::Keyring { .. } => found.details.was.as_deref().unwrap_or("in the keyring"),
        };
        let variable = &found.details.variable;
        let _ = writeln!(
            text,
            "  {}  {variable}\n    - {now}\n    + [azukari:{variable}:…]  {}",
            escape(&found.place),
            place(home),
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
    let from_text = |found: &Move| matches!(found.origin, Origin::Text(_));
    if document.moves.iter().any(from_text) {
        text.push('\n');
        text.push_str(match document.kind {
            Kind::McpJson => {
                "Each server above will start through azukari (azukari --env NAME -- command).\n"
            }
            Kind::EnvFile | Kind::Text => {
                "The program that reads this file will see the reference, not the key: start it \
                 with\nazukari --env NAME, or have it call azukari get.\n"
            }
        });
    }
    let is_claude = source.path.file_name().is_some_and(|n| n == ".claude.json");
    if is_claude && !document.moves.is_empty() {
        text.push_str(
            "Close Claude Code first: it saves this file while it runs and could put a key back.\n",
        );
    }
    text
}

/// Which safe, in words.
fn place(home: &Home) -> String {
    let folder = match home {
        Home::Shared => return "in the shared safe".to_owned(),
        Home::Project(folder) => folder.clone(),
        Home::Around(folder) => project_root(folder, None).unwrap_or_else(|| folder.clone()),
    };
    format!("in the safe of {}", escape(&folder.display().to_string()))
}

pub fn done(moves: &[Move], kept: &[Result<Reference, String>], code_only: bool) -> String {
    let mut text = String::new();
    let (mut from_text, mut old) = (false, Vec::new());
    if kept.iter().any(Result::is_ok) {
        text.push_str("\nDone. Each value is in the safe, and was read back:\n");
    }
    for (found, kept) in moves.iter().zip(kept) {
        let Ok(reference) = kept else { continue };
        let _ = writeln!(
            text,
            "  {}  {}",
            found.details.variable,
            spelled(reference, code_only)
        );
        match &found.origin {
            Origin::Text(_) => from_text = true,
            Origin::Keyring { service, account } => old.push(removal(service, account)),
        }
    }
    let left: Vec<_> = moves
        .iter()
        .zip(kept)
        .filter_map(|(found, kept)| Some((found, kept.as_ref().err()?)))
        .collect();
    if !left.is_empty() {
        text.push_str("\nLeft as they were:\n");
    }
    for (found, reason) in left {
        let was = found.details.was.as_deref().unwrap_or_default();
        let _ = writeln!(
            text,
            "  {}  {was}: {}",
            escape(&found.place),
            escape(reason)
        );
    }
    if from_text {
        text.push_str(
            "\nCopies made before (backups, git history) still hold the old text: replace those \
             keys.\n",
        );
    }
    if !old.is_empty() {
        old.sort();
        old.dedup();
        text.push_str(
            "\nThe keyring still has its copies. When every file that used them was imported and \
             works:\n",
        );
        for command in old {
            let _ = writeln!(text, "  {}", escape(&command));
        }
    }
    text
}
