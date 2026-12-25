//! References: `[azukari:VARIABLE:ID]`, or `[azukari:ID]` to show the code alone.
//!
//! The ID is eight random characters, given when a secret is stored. It is not made from
//! the value: a hash of a value lets whoever reads the file test guesses against it. The
//! variable is there for people; only the ID decides which secret is meant, so both forms
//! of one ID are the same reference, and renaming the variable breaks nothing.
//!
//! In YAML and TOML it must be in quotes: brackets are a list there.

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Range;

const OPEN: &[u8] = b"[azukari:";
/// How azukari up to 0.3 wrote them. Recognised only to say what to do about it.
const OLD: &[u8] = b"secret://";
/// Digits and letters without `i`, `l`, `o` and `u`, which are misread or make words.
const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
const ID_LEN: usize = 8;
/// Longer than any variable's name worth writing.
const MAX_REFERENCE_LEN: usize = 256;

/// Which secret. Random, and unique in one person's safes.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Id(String);

impl Id {
    pub fn parse(text: &str) -> Option<Self> {
        (text.len() == ID_LEN && text.bytes().all(|b| ALPHABET.contains(&b)))
            .then(|| Self(text.to_owned()))
    }

    pub fn random() -> std::io::Result<Self> {
        let mut bytes = [0u8; ID_LEN];
        rustix::rand::getrandom(&mut bytes, rustix::rand::GetRandomFlags::empty())?;
        // 256 is a multiple of 32: every character is as likely as any other.
        Ok(Self(
            bytes
                .iter()
                .map(|byte| char::from(ALPHABET[usize::from(byte % 32)]))
                .collect(),
        ))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for Id {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Id {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| D::Error::custom("not an id"))
    }
}

/// Why a text is not a usable reference. The offending text is never in the message: a
/// token pasted in the wrong place would end up in a log.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum RefError {
    NotAReference,
    /// A `secret://` reference of azukari 0.3 or older.
    Old,
    TooLong,
    Unclosed,
    BadId,
    BadVariable,
}

impl RefError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotAReference => "not_a_reference",
            Self::Old => "old_reference",
            Self::TooLong => "too_long",
            Self::Unclosed => "unclosed",
            Self::BadId => "bad_id",
            Self::BadVariable => "bad_variable",
        }
    }
}

/// What to do about a `secret://` reference, wherever one is met.
pub const OLD_HINT: &str = "secret:// references ended with azukari 0.4; azukari import FILE \
     rewrites the ones in a file";

/// Equal when the ID is: the variable is a label.
#[derive(Clone, Debug)]
pub struct Reference {
    variable: Option<String>,
    id: Id,
}

impl Reference {
    /// `None` for the variable gives the form that shows only the code.
    pub fn new(id: Id, variable: Option<&str>) -> Self {
        Self {
            variable: variable.filter(|name| is_variable(name)).map(str::to_owned),
            id,
        }
    }

    pub fn id(&self) -> &Id {
        &self.id
    }

    pub fn variable(&self) -> Option<&str> {
        self.variable.as_deref()
    }

    /// The form for logs. The label is left out: a file can say anything there.
    pub fn short(&self) -> String {
        format!("[azukari:{}]", self.id)
    }
}

impl PartialEq for Reference {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Reference {}

impl PartialOrd for Reference {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Reference {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.id.cmp(&other.id)
    }
}

impl Hash for Reference {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl fmt::Display for Reference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.variable {
            Some(variable) => write!(f, "[azukari:{variable}:{}]", self.id),
            None => write!(f, "[azukari:{}]", self.id),
        }
    }
}

/// A name every shell and every program's environment takes.
pub fn is_variable(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Parses a whole text as one reference.
pub fn parse(text: &str) -> Result<Reference, RefError> {
    parse_bytes(text.as_bytes())
}

/// Parses raw bytes (an environment value) as one reference.
pub fn parse_bytes(bytes: &[u8]) -> Result<Reference, RefError> {
    if starts(bytes, OLD) {
        return Err(RefError::Old);
    }
    if !starts(bytes, OPEN) {
        return Err(RefError::NotAReference);
    }
    if bytes.len() > MAX_REFERENCE_LEN {
        return Err(RefError::TooLong);
    }
    let body = bytes[OPEN.len()..]
        .strip_suffix(b"]")
        .ok_or(RefError::Unclosed)?;
    let body = std::str::from_utf8(body).map_err(|_| RefError::BadVariable)?;
    let (variable, id) = match body.rsplit_once(':') {
        Some((variable, id)) => (Some(variable), id),
        None => (None, body),
    };
    if variable.is_some_and(|name| !is_variable(name)) {
        return Err(RefError::BadVariable);
    }
    let id = Id::parse(id).ok_or(RefError::BadId)?;
    Ok(Reference::new(id, variable))
}

fn starts(bytes: &[u8], word: &[u8]) -> bool {
    bytes
        .get(..word.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(word))
}

/// Whether `bytes` is meant as a reference, of the old form too, usable or not.
pub fn looks_like_one(bytes: &[u8]) -> bool {
    starts(bytes, OPEN) || starts(bytes, OLD)
}

/// Whether a reference of either form appears anywhere in `bytes`.
pub fn contains_one(bytes: &[u8]) -> bool {
    (0..bytes.len()).any(|index| looks_like_one(&bytes[index..]))
}

/// A reference found inside a larger text: its byte range and what parsing it gave.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Embedded {
    pub range: Range<usize>,
    pub parsed: Result<Reference, RefError>,
}

/// Every reference in a free text. One that does not parse is still reported, with its
/// error, so a caller can fail closed on it; so is one of the old form.
pub fn scan(text: &str) -> Vec<Embedded> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let rest = &bytes[index..];
        let length = if starts(rest, OPEN) {
            let run = run_of(&rest[OPEN.len()..], |b| {
                b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'-')
            });
            let end = OPEN.len() + run;
            end + usize::from(rest.get(end) == Some(&b']'))
        } else if starts(rest, OLD) {
            OLD.len() + run_of(&rest[OLD.len()..], is_old_byte)
        } else {
            index += 1;
            continue;
        };
        found.push(Embedded {
            range: index..index + length,
            parsed: parse_bytes(&rest[..length]),
        });
        index += length;
    }
    found
}

/// A byte that can be part of a `secret://` reference after its scheme.
fn is_old_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'@' | b'%' | b'/')
}

fn run_of(bytes: &[u8], keep: impl Fn(u8) -> bool) -> usize {
    bytes.iter().position(|&b| !keep(b)).unwrap_or(bytes.len())
}

#[cfg(test)]
#[path = "reference_tests.rs"]
mod tests;
