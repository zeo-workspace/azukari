//! Whether a value written in a configuration file looks like a key.
//!
//! The same rule as Zeo's Secrets page (its patch 0271), so that both report the same
//! variables. It is a proposal, not a proof: `import` shows what it found before it moves
//! anything, and `--env NAME` replaces the rule.

use crate::reference;

/// Words a secret's variable name is made of, whole or at its end (`APIKEY`, `GH_TOKEN`).
const NAME_HINTS: [&str; 8] = [
    "KEY",
    "TOKEN",
    "SECRET",
    "PASSWORD",
    "PASSWD",
    "PAT",
    "CREDENTIAL",
    "CREDENTIALS",
];

/// Prefixes that mark a credential whatever the variable is called.
const VALUE_PREFIXES: [&str; 14] = [
    "sk-",
    "sk_live_",
    "pk_live_",
    "ghp_",
    "gho_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "AKIA",
    "AIza",
    "figd_",
    "hf_",
    "npm_",
];

const MIN_LENGTH: usize = 8;

/// A reference, or a variable the reader of the file expands (`$X`, `${X}`): safe already.
pub fn is_indirect(value: &str) -> bool {
    let value = value.trim();
    reference::contains_scheme(value.as_bytes()) || value.starts_with('$') || value.contains("${")
}

pub fn has_key_prefix(value: &str) -> bool {
    VALUE_PREFIXES
        .iter()
        .any(|prefix| value.len() > prefix.len() && value.starts_with(prefix))
}

pub fn looks_like_secret(name: &str, value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() || is_indirect(value) {
        return false;
    }
    if has_key_prefix(value) {
        return true;
    }
    let name = name.to_ascii_uppercase();
    let named = NAME_HINTS.iter().any(|hint| {
        name.ends_with(hint)
            || name
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|part| part == *hint)
    });
    named && value.chars().count() >= MIN_LENGTH && !value.contains(char::is_whitespace)
}

/// An HTTP header that carries a credential: `Authorization` always, else the rule above.
pub fn header_looks_secret(name: &str, value: &str) -> bool {
    if value.trim().is_empty() || is_indirect(value) {
        return false;
    }
    name.eq_ignore_ascii_case("authorization") || looks_like_secret(name, value)
}

/// An argument that is, or ends in (`--key=…`), a known credential.
pub fn argument_looks_secret(argument: &str) -> bool {
    has_key_prefix(argument)
        || argument
            .split_once('=')
            .is_some_and(|(_, value)| has_key_prefix(value))
}

#[cfg(test)]
#[path = "plaintext_tests.rs"]
mod tests;
