//! `--headers NAME=VALUE…`: the JSON object Claude Code's `headersHelper` expects on
//! stdout (R7). References may sit anywhere inside a value (`Bearer [azukari:PAT:…]`),
//! because a header is not an environment variable: this is the one mode whose output
//! is the value, and stdout is the delivery.

use crate::log::{Level, Logger};
use crate::reference::{self, RefError, Reference};
use crate::resolve::{Reason, lookup};
use crate::store::{SecretStore, SecretValue};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use zeroize::Zeroizing;

/// Why no header object was printed. Names a header or an argument index, never a value.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum HeaderFailure {
    NotUtf8 {
        index: usize,
    },
    MissingEquals {
        index: usize,
    },
    BadName {
        index: usize,
    },
    Duplicate {
        name: String,
    },
    Malformed {
        name: String,
        error: RefError,
    },
    Unresolved {
        name: String,
        reference: Reference,
        reason: Reason,
    },
    BadValue {
        name: String,
    },
}

impl HeaderFailure {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotUtf8 { .. } => "header_not_utf8",
            Self::MissingEquals { .. } => "header_missing_equals",
            Self::BadName { .. } => "header_bad_name",
            Self::Duplicate { .. } => "header_duplicate",
            Self::Malformed { .. } => "malformed_reference",
            Self::Unresolved { .. } => "unresolved",
            Self::BadValue { .. } => "header_bad_value",
        }
    }

    fn log(&self, logger: &Logger) {
        let fields = match self {
            Self::NotUtf8 { index } | Self::MissingEquals { index } | Self::BadName { index } => {
                json!({"arg": index})
            }
            Self::Duplicate { name } => json!({"header": name}),
            Self::Malformed { name, error } => json!({"header": name, "reason": error.code()}),
            Self::Unresolved {
                name,
                reference,
                reason,
            } => {
                json!({"header": name, "ref": reference.short(), "reason": reason.code(), "detail": reason.detail()})
            }
            Self::BadValue { name } => json!({
                "header": name,
                "reason": "a header value must be text without control characters",
            }),
        };
        logger.log(Level::Error, self.code(), fields);
    }
}

pub fn render<S: SecretStore>(
    specs: &[OsString],
    store: &S,
    logger: &Logger,
) -> Result<Zeroizing<Vec<u8>>, HeaderFailure> {
    let result = render_inner(specs, store, logger);
    if let Err(failure) = &result {
        failure.log(logger);
    }
    result
}

struct Spec<'a> {
    name: &'a str,
    template: &'a str,
    references: Vec<(std::ops::Range<usize>, Reference)>,
}

fn render_inner<S: SecretStore>(
    specs: &[OsString],
    store: &S,
    logger: &Logger,
) -> Result<Zeroizing<Vec<u8>>, HeaderFailure> {
    let parsed = parse_specs(specs)?;

    let mut wanted: Vec<(&str, Reference)> = Vec::new();
    for spec in &parsed {
        for (_, reference) in &spec.references {
            if !wanted.iter().any(|(_, known)| known == reference) {
                wanted.push((spec.name, reference.clone()));
            }
        }
    }
    let references: Vec<Reference> = wanted.iter().map(|(_, one)| one.clone()).collect();
    let answers = if references.is_empty() {
        Vec::new()
    } else {
        lookup(store, &references, logger)
    };
    let values: BTreeMap<Reference, SecretValue> = wanted
        .into_iter()
        .zip(answers)
        .map(|((name, reference), answer)| match answer {
            Ok(value) => Ok((reference, value)),
            Err(reason) => Err(HeaderFailure::Unresolved {
                name: name.to_owned(),
                reference,
                reason,
            }),
        })
        .collect::<Result<_, _>>()?;

    // Sized up front: a JSON string escapes to at most six bytes per input byte, and a
    // buffer that never reallocates leaves no unwiped copy behind.
    let mut capacity = 3;
    let mut rendered: Vec<(&str, Zeroizing<String>)> = Vec::with_capacity(parsed.len());
    for spec in &parsed {
        let value = substitute(spec, &values)?;
        capacity += 6 * (spec.name.len() + value.len()) + 6;
        rendered.push((spec.name, value));
    }
    let mut out = Zeroizing::new(Vec::with_capacity(capacity));
    out.push(b'{');
    for (index, (name, value)) in rendered.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        write_json_string(&mut out, name);
        out.push(b':');
        write_json_string(&mut out, value);
    }
    out.extend_from_slice(b"}\n");
    Ok(out)
}

fn parse_specs(specs: &[OsString]) -> Result<Vec<Spec<'_>>, HeaderFailure> {
    let mut seen = BTreeSet::new();
    let mut parsed = Vec::with_capacity(specs.len());
    for (index, spec) in specs.iter().enumerate() {
        let text = spec.to_str().ok_or(HeaderFailure::NotUtf8 { index })?;
        let (name, template) = text
            .split_once('=')
            .ok_or(HeaderFailure::MissingEquals { index })?;
        if !is_token(name) {
            return Err(HeaderFailure::BadName { index });
        }
        if !seen.insert(name.to_ascii_lowercase()) {
            return Err(HeaderFailure::Duplicate {
                name: name.to_owned(),
            });
        }
        if !is_header_text(template) {
            return Err(HeaderFailure::BadValue {
                name: name.to_owned(),
            });
        }
        let mut references = Vec::new();
        for embedded in reference::scan(template) {
            let reference = embedded.parsed.map_err(|error| HeaderFailure::Malformed {
                name: name.to_owned(),
                error,
            })?;
            references.push((embedded.range, reference));
        }
        parsed.push(Spec {
            name,
            template,
            references,
        });
    }
    Ok(parsed)
}

fn substitute(
    spec: &Spec<'_>,
    values: &BTreeMap<Reference, SecretValue>,
) -> Result<Zeroizing<String>, HeaderFailure> {
    let bad = || HeaderFailure::BadValue {
        name: spec.name.to_owned(),
    };
    let mut total = spec.template.len();
    for (_, reference) in &spec.references {
        total += values.get(reference).map_or(0, |v| v.len());
    }
    let mut out = Zeroizing::new(String::with_capacity(total));
    let mut cursor = 0;
    for (range, reference) in &spec.references {
        out.push_str(&spec.template[cursor..range.start]);
        let value = values.get(reference).ok_or_else(bad)?;
        let text = std::str::from_utf8(value).map_err(|_| bad())?;
        if !is_header_text(text) {
            return Err(bad());
        }
        out.push_str(text);
        cursor = range.end;
    }
    out.push_str(&spec.template[cursor..]);
    Ok(out)
}

/// RFC 9110 §5.6.2 `token`: the characters a field name may use.
fn is_token(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

/// No control characters but tab: a CR or LF in a value would split the request.
fn is_header_text(text: &str) -> bool {
    !text.chars().any(|c| c.is_control() && c != '\t')
}

fn write_json_string(out: &mut Vec<u8>, text: &str) {
    // serde_json writes the escaped string straight into the buffer: no intermediate
    // String to leave behind. Writing to a Vec cannot fail.
    let _ = serde_json::to_writer(&mut *out, text);
}

#[cfg(test)]
#[path = "headers_tests.rs"]
mod tests;
