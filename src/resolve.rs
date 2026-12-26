//! From azukari's own environment to an exec plan. Only the variables named with
//! `--env` / `--fd` are resolved (review H2): an MCP client passes its whole environment
//! to every server it starts, so resolving everything would turn one ambient
//! reference into a secret in every wrapped server. References in argv are refused (R3);
//! every named reference resolves or nothing starts (R4), but for one: a variable named with
//! `--optional` that the operator did not release is left out, if they released another.

use crate::log::{Level, Logger};
use crate::reference::{self, RefError, Reference};
use crate::store::{SecretStore, SecretValue, StoreError};
use serde_json::json;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::time::Instant;

/// One variable of the child's environment.
pub enum EnvEntry {
    Plain(OsString),
    Secret(SecretValue),
}

impl fmt::Debug for EnvEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Plain(value) => f.debug_tuple("Plain").field(value).finish(),
            Self::Secret(_) => f.write_str("Secret(<redacted>)"),
        }
    }
}

/// Everything `exec` needs. `fds` are `--fd` variables: their value goes into a sealed
/// memfd and the variable gets its `/proc/self/fd/N` path at exec time.
#[derive(Debug)]
pub struct ExecPlan {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, EnvEntry)>,
    pub fds: Vec<(OsString, SecretValue)>,
}

/// The variables named on the command line.
#[derive(Clone, Copy, Default, Debug)]
pub struct Wanted<'a> {
    /// `--env` and `--optional`.
    pub names: &'a [OsString],
    /// The ones of `names` the command can start without.
    pub optional: &'a [OsString],
    pub fds: &'a [OsString],
}

/// Why a reference did not resolve.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Reason {
    NotFound,
    Store(StoreError),
    /// An entry made in `KeePassXC` whose password was cleared. An empty key is never handed
    /// over: many servers take it as "no login needed".
    Empty,
}

impl Reason {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::Store(error) => error.code(),
            Self::Empty => "empty",
        }
    }

    pub fn detail(&self) -> Option<String> {
        match self {
            Self::Store(error) => error.detail(),
            Self::NotFound => Some("no secret has this ID; azukari list shows them".into()),
            Self::Empty => None,
        }
    }
}

/// Why the command will not be started. Each names a variable or a redacted reference,
/// never a value; a malformed or embedded reference is not echoed either, since it may
/// be a literal key with a scheme pasted in front.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Failure {
    ArgvReference {
        index: usize,
    },
    NotSet {
        var: String,
    },
    NotAReference {
        var: String,
    },
    DuplicateEnv {
        var: String,
    },
    Malformed {
        var: String,
        error: RefError,
    },
    Embedded {
        var: String,
    },
    Unresolved {
        var: String,
        reference: Reference,
        reason: Reason,
    },
    NulInValue {
        var: String,
        reference: Reference,
    },
}

impl Failure {
    pub fn code(&self) -> &'static str {
        match self {
            Self::ArgvReference { .. } => "reference_in_argv",
            Self::NotSet { .. } => "not_set",
            Self::NotAReference { .. } => "not_a_reference",
            Self::DuplicateEnv { .. } => "duplicate_env",
            Self::Malformed { .. } => "malformed_reference",
            Self::Embedded { .. } => "embedded_reference",
            Self::Unresolved { .. } => "unresolved",
            Self::NulInValue { .. } => "value_has_nul",
        }
    }

    pub fn log(&self, logger: &Logger) {
        let fields = match self {
            Self::ArgvReference { index } => json!({
                "arg": index,
                "hint": "a reference in argv is readable by every user through /proc; put it in env, name it with --env, and let the command read the variable",
            }),
            Self::NotSet { var } => {
                json!({"var": var, "hint": "the variable named by --env/--fd is not set"})
            }
            Self::NotAReference { var } => json!({
                "var": var,
                "hint": "a variable named by --env/--fd must hold exactly one reference",
            }),
            Self::DuplicateEnv { var } => {
                json!({"var": var, "hint": "the variable appears twice in the environment"})
            }
            Self::Malformed {
                var,
                error: error @ RefError::Old,
            } => json!({"var": var, "reason": error.code(), "hint": reference::OLD_HINT}),
            Self::Malformed { var, error } => json!({"var": var, "reason": error.code()}),
            Self::Embedded { var } => json!({
                "var": var,
                "hint": "an env value must be exactly one reference",
            }),
            Self::Unresolved {
                var,
                reference,
                reason,
            } => json!({
                "var": var,
                "ref": reference.short(),
                "reason": reason.code(),
                "detail": reason.detail(),
            }),
            Self::NulInValue { var, reference } => json!({
                "var": var,
                "ref": reference.short(),
                "reason": "the stored value holds a NUL byte, which no environment can carry; use --fd",
            }),
        };
        logger.log(Level::Error, self.code(), fields);
    }
}

/// Every value, asked for together. "Not found" and an empty value become reasons too.
pub fn lookup<S: SecretStore>(
    store: &S,
    references: &[Reference],
    logger: &Logger,
) -> Vec<Result<SecretValue, Reason>> {
    let started = Instant::now();
    let answers: Vec<_> = store
        .lookup(references)
        .into_iter()
        .map(|answer| match answer {
            Err(error) => Err(Reason::Store(error)),
            Ok(None) => Err(Reason::NotFound),
            Ok(Some(value)) if value.is_empty() => Err(Reason::Empty),
            Ok(Some(value)) => Ok(value),
        })
        .collect();
    for (reference, answer) in references.iter().zip(&answers) {
        logger.log(
            Level::Info,
            "resolve",
            json!({
                "ref": reference.short(),
                "ok": answer.is_ok(),
                "ms": elapsed_ms(started),
            }),
        );
    }
    answers
}

/// Refuses any argument carrying a reference, anywhere in it (`--key=[azukari:…]` too).
pub fn refuse_argv_references(command: &[OsString]) -> Result<(), Failure> {
    match command
        .iter()
        .position(|arg| reference::contains_one(arg.as_bytes()))
    {
        Some(index) => Err(Failure::ArgvReference { index }),
        None => Ok(()),
    }
}

/// The reference a named variable holds: exactly one reference, or a failure.
pub fn named_reference(var: &str, value: &OsString) -> Result<Reference, Failure> {
    let bytes = value.as_bytes();
    if reference::looks_like_one(bytes) {
        return reference::parse_bytes(bytes).map_err(|error| Failure::Malformed {
            var: var.to_owned(),
            error,
        });
    }
    if reference::contains_one(bytes) {
        return Err(Failure::Embedded {
            var: var.to_owned(),
        });
    }
    Err(Failure::NotAReference {
        var: var.to_owned(),
    })
}

pub fn plan_exec<S: SecretStore>(
    command: Vec<OsString>,
    wanted: &Wanted<'_>,
    env: Vec<(OsString, OsString)>,
    store: &S,
    logger: &Logger,
) -> Result<ExecPlan, Failure> {
    let result = plan_inner(command, wanted, env, store, logger);
    if let Err(failure) = &result {
        failure.log(logger);
    }
    result
}

enum Slot {
    Plain(OsString),
    Env(Reference),
    /// The command can start without it.
    Optional(Reference),
    Fd(Reference),
}

impl Slot {
    fn reference(&self) -> Option<&Reference> {
        match self {
            Self::Plain(_) => None,
            Self::Env(reference) | Self::Optional(reference) | Self::Fd(reference) => {
                Some(reference)
            }
        }
    }
}

fn plan_inner<S: SecretStore>(
    command: Vec<OsString>,
    &Wanted {
        names,
        optional,
        fds,
    }: &Wanted<'_>,
    env: Vec<(OsString, OsString)>,
    store: &S,
    logger: &Logger,
) -> Result<ExecPlan, Failure> {
    refuse_argv_references(&command)?;

    // Classify every variable before the first lookup, so a named variable that is
    // missing, doubled or malformed fails without touching the store.
    let mut slots: Vec<(OsString, Slot)> = Vec::with_capacity(env.len());
    let mut unnamed = Vec::new();
    for (name, value) in env {
        let var = || name.to_string_lossy().into_owned();
        let as_fd = fds.contains(&name);
        if !as_fd && !names.contains(&name) {
            if reference::contains_one(value.as_bytes()) {
                unnamed.push(var());
            }
            slots.push((name, Slot::Plain(value)));
            continue;
        }
        if slots.iter().any(|(seen, _)| *seen == name) {
            return Err(Failure::DuplicateEnv { var: var() });
        }
        let reference = named_reference(&var(), &value)?;
        let slot = if as_fd {
            Slot::Fd(reference)
        } else if optional.contains(&name) {
            Slot::Optional(reference)
        } else {
            Slot::Env(reference)
        };
        slots.push((name, slot));
    }
    if let Some(missing) = names
        .iter()
        .chain(fds)
        .find(|wanted| !slots.iter().any(|(name, _)| name == *wanted))
    {
        return Err(Failure::NotSet {
            var: missing.to_string_lossy().into_owned(),
        });
    }
    if !unnamed.is_empty() {
        // Left untouched: the server sees the literal reference, as it would without
        // azukari. Named once, by variable only.
        logger.log(
            Level::Warn,
            "unnamed_reference",
            json!({
                "vars": unnamed,
                "hint": "not resolved: only variables named with --env or --fd are",
            }),
        );
    }

    let values = resolve_each_once(&slots, store, logger)?;

    let mut plan_env = Vec::with_capacity(slots.len());
    let mut plan_fds = Vec::new();
    for (name, slot) in slots {
        let (reference, to_fd) = match slot {
            Slot::Plain(value) => {
                plan_env.push((name, EnvEntry::Plain(value)));
                continue;
            }
            // Out of the environment, not empty in it: a program takes an empty key for one.
            Slot::Optional(reference) if !values.contains_key(&reference) => {
                let fields = json!({"var": name.to_string_lossy(), "ref": reference.short()});
                logger.log(Level::Warn, "left_out", fields);
                continue;
            }
            Slot::Env(reference) | Slot::Optional(reference) => (reference, false),
            Slot::Fd(reference) => (reference, true),
        };
        let var = name.to_string_lossy().into_owned();
        let Some(value) = values.get(&reference).cloned() else {
            // Unreachable: resolve_each_once returns every reference or fails. Fail
            // closed anyway.
            return Err(Failure::Unresolved {
                var,
                reference,
                reason: Reason::NotFound,
            });
        };
        if to_fd {
            // A memfd carries any byte (review M5): DER and PKCS#12 keys hold NULs.
            plan_fds.push((name, value));
        } else if value.contains(&0) {
            return Err(Failure::NulInValue { var, reference });
        } else {
            plan_env.push((name, EnvEntry::Secret(value)));
        }
    }
    let mut command = command.into_iter();
    let program = command.next().unwrap_or_default();
    Ok(ExecPlan {
        program,
        args: command.collect(),
        env: plan_env,
        fds: plan_fds,
    })
}

/// Looks each distinct reference up once, all together. One that fails is enough for
/// nothing to start (R4), unless the operator did not release it, every variable that holds
/// it is optional, and another was released. A secret that is missing is a mistake, not an
/// answer: it is never left out.
fn resolve_each_once<S: SecretStore>(
    slots: &[(OsString, Slot)],
    store: &S,
    logger: &Logger,
) -> Result<BTreeMap<Reference, SecretValue>, Failure> {
    let mut wanted: Vec<(&OsString, Reference)> = Vec::new();
    for (name, slot) in slots {
        let Some(reference) = slot.reference() else {
            continue;
        };
        if !wanted.iter().any(|(_, known)| known == reference) {
            wanted.push((name, reference.clone()));
        }
    }
    let references: Vec<Reference> = wanted.iter().map(|(_, one)| one.clone()).collect();
    if references.is_empty() {
        return Ok(BTreeMap::new());
    }
    let answers = lookup(store, &references, logger);
    let is_optional = |reference: &Reference| {
        slots
            .iter()
            .filter(|(_, slot)| slot.reference() == Some(reference))
            .all(|(_, slot)| matches!(slot, Slot::Optional(_)))
    };
    let some_released = answers.iter().any(Result::is_ok);
    let mut values = BTreeMap::new();
    let mut unresolved = Vec::new();
    for ((name, reference), answer) in wanted.into_iter().zip(answers) {
        match answer {
            Ok(value) => {
                values.insert(reference, value);
            }
            Err(Reason::Store(StoreError::Denied)) if some_released && is_optional(&reference) => {}
            Err(reason) => unresolved.push(Failure::Unresolved {
                var: name.to_string_lossy().into_owned(),
                reference,
                reason,
            }),
        }
    }
    // The caller logs the one it is handed. The others are told here, or a person who
    // refused three reads the name of one.
    let Some(last) = unresolved.pop() else {
        return Ok(values);
    };
    for failure in &unresolved {
        failure.log(logger);
    }
    Err(last)
}

pub fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
#[path = "resolve_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "resolve_names_tests.rs"]
mod tests_names;

#[cfg(test)]
#[path = "resolve_optional_tests.rs"]
mod tests_optional;
