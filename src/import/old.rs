//! `secret://SERVICE/ACCOUNT`, the references of azukari up to 0.3: finding them in a file,
//! and reading from the keyring what they named. Only `import` knows them, to replace them.

use super::document::{Move, Origin, Skipped, tidy};
use crate::reference::{self, RefError, is_variable};
use crate::secret::Details;
use crate::store::SecretValue;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use zeroize::Zeroizing;

const SCHEME: usize = "secret://".len();
/// The service Zeo stored an MCP server's key under, as `SERVER.VARIABLE`.
const ZEO: &str = "zeo-mcp";

/// Every old reference in `text`, and the ones whose place cannot take a new one.
pub fn find(path: &Path, text: &str) -> (Vec<Move>, Vec<Skipped>) {
    let needs_quotes = path.extension().is_some_and(|extension| {
        ["yaml", "yml", "toml"]
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    });
    let (mut moves, mut skipped) = (Vec::new(), Vec::new());
    for found in reference::scan(text) {
        if found.parsed != Err(RefError::Old) {
            continue;
        }
        let Some((service, account)) = parse(&text[found.range.clone()]) else {
            continue;
        };
        let (before, after) = (&text[..found.range.start], &text[found.range.end..]);
        let place = format!("line {}", before.matches('\n').count() + 1);
        let details = describe(before, &service, &account);
        let quoted = if needs_quotes {
            match quotes(before, after) {
                Ok(quoted) => quoted,
                Err(reason) => {
                    skipped.push(Skipped {
                        place,
                        name: details.variable,
                        reason,
                    });
                    continue;
                }
            }
        } else {
            false
        };
        moves.push(Move {
            place,
            details,
            project: None,
            origin: Origin::Keyring { service, account },
            range: found.range,
            quoted,
        });
    }
    (moves, skipped)
}

/// The two parts of an old reference, decoded. `None` when it is not a whole one.
fn parse(text: &str) -> Option<(String, String)> {
    let (service, account) = text.get(SCHEME..)?.split_once('/')?;
    let (service, account) = (decode(service)?, decode(account)?);
    let is_part = |part: &str| !part.is_empty() && !part.chars().any(char::is_control);
    (!account.contains('/') && is_part(&service) && is_part(&account)).then_some((service, account))
}

fn decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        if first == b'%' {
            let hex = std::str::from_utf8(tail.get(..2)?).ok()?;
            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            rest = &tail[2..];
        } else {
            bytes.push(first);
            rest = tail;
        }
    }
    String::from_utf8(bytes).ok()
}

/// The one spelling azukari 0.3 printed, so that two spellings are one secret.
fn canonical(service: &str, account: &str) -> String {
    let mut out = String::from("secret://");
    for (part, extra) in [(service, None), (account, Some(b'@'))] {
        if extra.is_some() {
            out.push('/');
        }
        for &byte in part.as_bytes() {
            if byte.is_ascii_alphanumeric()
                || matches!(byte, b'.' | b'_' | b'-')
                || Some(byte) == extra
            {
                out.push(char::from(byte));
            } else {
                // Writing to a String cannot fail.
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

fn describe(before: &str, service: &str, account: &str) -> Details {
    let variable = name_before(before)
        .or_else(|| account.rsplit('.').next().filter(|last| is_loud(last)))
        .map_or_else(|| made_up(service, account), str::to_owned);
    let (service_name, name) = if service == ZEO {
        let server = account.strip_suffix(&format!(".{variable}"));
        (server.unwrap_or(account), String::new())
    } else if account == variable {
        (service, String::new())
    } else {
        (service, format!("{service} {account}"))
    };
    tidy(Details {
        name,
        service: service_name.to_owned(),
        was: Some(canonical(service, account)),
        ..Details::for_variable(&variable)
    })
}

/// The name a value is given to: `"NAME": "`, `NAME=`, `NAME: `.
fn name_before(before: &str) -> Option<&str> {
    const QUOTES: [char; 2] = ['"', '\''];
    let head = before
        .trim_end_matches(QUOTES)
        .trim_end()
        .strip_suffix([':', '='])?
        .trim_end()
        .trim_end_matches(QUOTES);
    let start = head
        .rfind(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .map_or(0, |index| {
            index + head[index..].chars().next().map_or(1, char::len_utf8)
        });
    Some(&head[start..]).filter(|name| is_variable(name) && name.len() <= 200)
}

/// Written as variables are: `FIGMA_API_KEY`.
fn is_loud(name: &str) -> bool {
    is_variable(name) && !name.bytes().any(|b| b.is_ascii_lowercase())
}

fn made_up(service: &str, account: &str) -> String {
    let name: String = format!("{service}_{account}")
        .chars()
        .take(100)
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    if is_variable(&name) {
        name
    } else {
        format!("_{name}")
    }
}

/// Whether the reference needs quotes in YAML or TOML, where a bare `[` starts a list.
fn quotes(before: &str, after: &str) -> Result<bool, &'static str> {
    let line = before.rsplit('\n').next().unwrap_or("");
    if line.ends_with(['"', '\'']) {
        return Ok(false);
    }
    // In the middle of a text, a bracket is only a bracket.
    if !line.trim_end().is_empty() && !line.trim_end().ends_with([':', '-', '=', ',', '[', '{']) {
        return Ok(false);
    }
    let rest = after.split('\n').next().unwrap_or("").trim_end();
    if rest.is_empty() || rest.starts_with([',', ']', '}']) || rest.trim_start().starts_with('#') {
        Ok(true)
    } else {
        Err("put the whole text in quotes first: a bracket would start a list")
    }
}

/// Where the values of old references are.
pub trait OldPlace {
    /// `Err` says why there is none, for people.
    fn read(&self, service: &str, account: &str) -> Result<SecretValue, String>;
}

/// The Secret Service (`KWallet`, `GNOME`'s keyring), through libsecret's own program:
/// azukari stopped speaking to it with 0.4, and this is the way out.
#[derive(Debug)]
pub struct Keyring {
    pub program: PathBuf,
}

impl Default for Keyring {
    fn default() -> Self {
        Self {
            program: "/usr/bin/secret-tool".into(),
        }
    }
}

impl OldPlace for Keyring {
    fn read(&self, service: &str, account: &str) -> Result<SecretValue, String> {
        // First, because it also asks the operator to unlock the keyring.
        let value = self.run(&["lookup"], service, account)?;
        if value.is_empty() {
            return Err("not in the keyring".to_owned());
        }
        // `lookup` takes the first of several.
        let listed = self.run(&["search", "--all"], service, account)?;
        let items = listed
            .split(|&b| b == b'\n')
            .filter(|line| line.starts_with(b"[/"))
            .count();
        if items > 1 {
            return Err(format!("{items} items of the keyring match it"));
        }
        Ok(SecretValue::new(value.to_vec()))
    }
}

impl Keyring {
    #[expect(
        clippy::disallowed_methods,
        reason = "import is run by hand; there is no MCP pipe to protect"
    )]
    fn run(
        &self,
        action: &[&str],
        service: &str,
        account: &str,
    ) -> Result<Zeroizing<Vec<u8>>, String> {
        use std::io::Read;
        let mut child = Command::new(&self.program)
            .args(action)
            .args(["service", service, "account", account])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            // Its words may quote what it found.
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("secret-tool, which reads the keyring: {error}"))?;
        let mut out = Zeroizing::new(Vec::with_capacity(64 * 1024));
        let read = child
            .stdout
            .take()
            .map(|stdout| stdout.take(4 * 1024 * 1024).read_to_end(&mut out));
        let status = child.wait().map_err(|error| error.to_string())?;
        match read {
            Some(Err(error)) => Err(error.to_string()),
            _ if status.success() => Ok(out),
            // It says nothing else about a missing item either.
            _ => Err("not in the keyring, or the keyring did not answer".to_owned()),
        }
    }
}

/// Removes what a reference named, for the operator to run.
pub fn removal(service: &str, account: &str) -> String {
    let quote = |text: &str| format!("'{}'", text.replace('\'', r"'\''"));
    format!(
        "secret-tool clear service {} account {}",
        quote(service),
        quote(account)
    )
}

#[cfg(test)]
#[path = "old_tests.rs"]
mod tests;
