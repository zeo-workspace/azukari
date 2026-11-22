//! The `secret://SERVICE/ACCOUNT` grammar.
//!
//! Borrowed from vaultexec (E2-secrets-more §"What to borrow"): `[A-Za-z0-9._-]` for the
//! service, the same plus `@` for the account, and `%XX` escapes for anything else.
//! vaultexec's `keyring://` alias is not taken (review, 2026-11-22): every scheme we
//! claim is one more way an unrelated value can look like ours. The two components become the Secret Service attributes
//! `service` and `account`, exactly what `secret-tool store … service S account A`
//! writes (R12).

use std::fmt;
use std::ops::Range;

/// Longest reference accepted, in bytes of its text. Real ones are a few dozen bytes;
/// the cap only bounds what a hostile environment can make the parser chew on.
pub const MAX_REFERENCE_LEN: usize = 1024;

const SCHEMES: [&[u8]; 1] = [b"secret://"];

/// A parsed reference: the decoded service and account.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Reference {
    service: String,
    account: String,
}

/// Why a text is not a valid reference. Offsets count bytes from the start of the text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RefError {
    NotAReference,
    MissingAccount,
    EmptyService,
    EmptyAccount,
    ExtraSegment,
    InvalidChar { offset: usize },
    BadEscape { offset: usize },
    NotUtf8,
    ControlChar,
    TooLong,
}

impl RefError {
    /// A stable identifier for logs and `check` output.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotAReference => "not_a_reference",
            Self::MissingAccount => "missing_account",
            Self::EmptyService => "empty_service",
            Self::EmptyAccount => "empty_account",
            Self::ExtraSegment => "extra_segment",
            Self::InvalidChar { .. } => "invalid_char",
            Self::BadEscape { .. } => "bad_escape",
            Self::NotUtf8 => "not_utf8",
            Self::ControlChar => "control_char",
            Self::TooLong => "too_long",
        }
    }
}

impl Reference {
    /// Builds a reference from already-decoded components.
    pub fn new(service: &str, account: &str) -> Result<Self, RefError> {
        if service.is_empty() {
            return Err(RefError::EmptyService);
        }
        if account.is_empty() {
            return Err(RefError::EmptyAccount);
        }
        // D-Bus strings cannot hold NUL, and a control character in an attribute is
        // a pasting accident, never a name somebody meant.
        if service.chars().chain(account.chars()).any(char::is_control) {
            return Err(RefError::ControlChar);
        }
        Ok(Self {
            service: service.to_owned(),
            account: account.to_owned(),
        })
    }

    pub fn service(&self) -> &str {
        &self.service
    }

    pub fn account(&self) -> &str {
        &self.account
    }

    /// The form logs and `check` show: the service, and the first eight hex digits of
    /// the account's sha256. A token pasted as the account is still a valid reference,
    /// so the account itself never reaches a log (review L5).
    pub fn redacted(&self) -> String {
        use sha2::{Digest, Sha256};
        use std::fmt::Write as _;
        let canonical = self.to_string();
        // The canonical form has exactly one '/' after the scheme: a '/' inside the
        // service is percent-encoded.
        let service_end = canonical.rfind('/').unwrap_or(canonical.len());
        let mut out = String::with_capacity(service_end + 18);
        out.push_str(&canonical[..service_end]);
        out.push_str("/<sha256:");
        for byte in Sha256::digest(self.account.as_bytes()).iter().take(4) {
            // Writing to a String cannot fail.
            let _ = write!(out, "{byte:02x}");
        }
        out.push('>');
        out
    }
}

/// The canonical spelling: lower-case `secret://`, every byte outside the character
/// class percent-encoded, so `parse(r.to_string()) == r`.
impl fmt::Display for Reference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("secret://")?;
        encode(f, &self.service, is_service_byte)?;
        f.write_str("/")?;
        encode(f, &self.account, is_account_byte)
    }
}

fn encode(f: &mut fmt::Formatter<'_>, text: &str, keep: fn(u8) -> bool) -> fmt::Result {
    for &byte in text.as_bytes() {
        if keep(byte) {
            write!(f, "{}", char::from(byte))?;
        } else {
            write!(f, "%{byte:02X}")?;
        }
    }
    Ok(())
}

fn is_service_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
}

fn is_account_byte(byte: u8) -> bool {
    is_service_byte(byte) || byte == b'@'
}

/// A byte that can continue a reference token when scanning free text.
fn is_token_byte(byte: u8) -> bool {
    is_account_byte(byte) || matches!(byte, b'%' | b'/')
}

/// A reference found inside a larger text: its byte range and what parsing it gave.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Embedded {
    pub range: Range<usize>,
    pub parsed: Result<Reference, RefError>,
}

/// Parses a whole text as one reference.
pub fn parse(text: &str) -> Result<Reference, RefError> {
    parse_bytes(text.as_bytes())
}

/// Parses raw bytes (an environment value) as one reference.
pub fn parse_bytes(bytes: &[u8]) -> Result<Reference, RefError> {
    let Some(start) = scheme_len(bytes) else {
        return Err(RefError::NotAReference);
    };
    if bytes.len() > MAX_REFERENCE_LEN {
        return Err(RefError::TooLong);
    }
    let body = &bytes[start..];
    let Some(slash) = body.iter().position(|&b| b == b'/') else {
        return Err(RefError::MissingAccount);
    };
    let (service, account) = (&body[..slash], &body[slash + 1..]);
    if account.contains(&b'/') {
        return Err(RefError::ExtraSegment);
    }
    if service.is_empty() {
        return Err(RefError::EmptyService);
    }
    if account.is_empty() {
        return Err(RefError::EmptyAccount);
    }
    let service = decode(service, start, is_service_byte)?;
    let account = decode(account, start + slash + 1, is_account_byte)?;
    Reference::new(&service, &account)
}

/// Decodes one component; `base` is its offset in the whole text, for error reports.
fn decode(raw: &[u8], base: usize, allowed: fn(u8) -> bool) -> Result<String, RefError> {
    let mut out = Vec::with_capacity(raw.len());
    let mut index = 0;
    while index < raw.len() {
        let byte = raw[index];
        if byte == b'%' {
            let escape = raw
                .get(index + 1..index + 3)
                .and_then(|hex| std::str::from_utf8(hex).ok())
                .filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
                .and_then(|hex| u8::from_str_radix(hex, 16).ok());
            let Some(decoded) = escape else {
                return Err(RefError::BadEscape {
                    offset: base + index,
                });
            };
            out.push(decoded);
            index += 3;
        } else if allowed(byte) {
            out.push(byte);
            index += 1;
        } else {
            return Err(RefError::InvalidChar {
                offset: base + index,
            });
        }
    }
    String::from_utf8(out).map_err(|_| RefError::NotUtf8)
}

/// The length of the scheme `bytes` starts with, compared case-insensitively
/// (RFC 3986 §3.1), or `None`.
pub fn scheme_len(bytes: &[u8]) -> Option<usize> {
    SCHEMES
        .iter()
        .find(|scheme| {
            bytes
                .get(..scheme.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
        })
        .map(|scheme| scheme.len())
}

/// Whether a scheme appears anywhere in `bytes`.
pub fn contains_scheme(bytes: &[u8]) -> bool {
    (0..bytes.len()).any(|index| scheme_len(&bytes[index..]).is_some())
}

/// Every reference-looking token in a free text: the scheme followed by the longest run
/// of bytes that can belong to a reference. A token that does not parse is still
/// reported, with its error, so a caller can fail closed on it.
pub fn scan(text: &str) -> Vec<Embedded> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let Some(scheme) = scheme_len(&bytes[index..]) else {
            index += 1;
            continue;
        };
        let body = index + scheme;
        let end = bytes[body..]
            .iter()
            .position(|&b| !is_token_byte(b))
            .map_or(bytes.len(), |length| body + length);
        found.push(Embedded {
            range: index..end,
            parsed: parse_bytes(&bytes[index..end]),
        });
        index = end.max(index + 1);
    }
    found
}

#[cfg(test)]
#[path = "reference_tests.rs"]
mod tests;
