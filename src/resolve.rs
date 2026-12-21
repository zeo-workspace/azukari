//! From azukari's own environment to an exec plan. Only the variables named with
//! `--env` / `--fd` are resolved (review H2): an MCP client passes its whole environment
//! to every server it starts, so resolving everything would turn one ambient
//! `secret://` reference into a secret in every wrapped server. References in argv are
//! refused (R3); every named reference resolves or nothing starts (R4); each lookup is
//! bounded (R11).

use crate::log::{Level, Logger};
use crate::reference::{self, RefError, Reference};
use crate::store::{SecretStore, SecretValue, StoreError};
use serde_json::json;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::time::{Duration, Instant};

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

/// Why a reference did not resolve.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Reason {
    NotFound,
    Store(StoreError),
    Timeout,
    /// The store answered with an empty value. ksecretd 6.32 does that for an item of a
    /// locked collection instead of `IsLocked` (measured 2026-11-22), and `is_locked` can
    /// race with a lock; an empty key is never handed over.
    EmptyOrLocked,
}

impl Reason {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::Store(error) => error.code(),
            Self::Timeout => "timeout",
            Self::EmptyOrLocked => "empty_or_locked",
        }
    }

    pub fn detail(&self) -> Option<String> {
        match self {
            Self::Store(error) => error.detail(),
            Self::EmptyOrLocked => {
                Some("the store returned an empty value; its collection may be locked".into())
            }
            Self::NotFound | Self::Timeout => None,
        }
    }

    /// The whole store is unusable, not just this item.
    pub fn is_store_wide(&self) -> bool {
        match self {
            Self::Timeout => true,
            Self::Store(error) => error.is_store_wide(),
            Self::NotFound | Self::EmptyOrLocked => false,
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
                "hint": "a variable named by --env/--fd must hold exactly one secret:// reference",
            }),
            Self::DuplicateEnv { var } => {
                json!({"var": var, "hint": "the variable appears twice in the environment"})
            }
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
                "ref": reference.redacted(),
                "reason": reason.code(),
                "detail": reason.detail(),
            }),
            Self::NulInValue { var, reference } => json!({
                "var": var,
                "ref": reference.redacted(),
                "reason": "the stored value holds a NUL byte, which no environment can carry; use --fd",
            }),
        };
        logger.log(Level::Error, self.code(), fields);
    }
}

/// One lookup under `timeout`; "not found" and an empty value become reasons too.
pub async fn lookup<S: SecretStore>(
    store: &S,
    reference: &Reference,
    timeout: Duration,
) -> Result<SecretValue, Reason> {
    match tokio::time::timeout(timeout, store.lookup(reference)).await {
        Err(_) => Err(Reason::Timeout),
        Ok(Err(error)) => Err(Reason::Store(error)),
        Ok(Ok(None)) => Err(Reason::NotFound),
        Ok(Ok(Some(value))) if value.is_empty() => Err(Reason::EmptyOrLocked),
        Ok(Ok(Some(value))) => Ok(value),
    }
}

/// Refuses any argument carrying the scheme, anywhere in it (`--key=secret://…` too).
pub fn refuse_argv_references(command: &[OsString]) -> Result<(), Failure> {
    match command
        .iter()
        .position(|arg| reference::contains_scheme(arg.as_bytes()))
    {
        Some(index) => Err(Failure::ArgvReference { index }),
        None => Ok(()),
    }
}

/// The reference a named variable holds: exactly one reference, or a failure.
pub fn named_reference(var: &str, value: &OsString) -> Result<Reference, Failure> {
    let bytes = value.as_bytes();
    if reference::scheme_len(bytes).is_some() {
        return reference::parse_bytes(bytes).map_err(|error| Failure::Malformed {
            var: var.to_owned(),
            error,
        });
    }
    if reference::contains_scheme(bytes) {
        return Err(Failure::Embedded {
            var: var.to_owned(),
        });
    }
    Err(Failure::NotAReference {
        var: var.to_owned(),
    })
}

pub async fn plan_exec<S: SecretStore>(
    command: Vec<OsString>,
    names: &[OsString],
    fds: &[OsString],
    env: Vec<(OsString, OsString)>,
    store: &S,
    timeout: Duration,
    logger: &Logger,
) -> Result<ExecPlan, Failure> {
    let result = plan_inner(command, names, fds, env, store, timeout, logger).await;
    if let Err(failure) = &result {
        failure.log(logger);
    }
    result
}

enum Slot {
    Plain(OsString),
    Env(Reference),
    Fd(Reference),
}

async fn plan_inner<S: SecretStore>(
    command: Vec<OsString>,
    names: &[OsString],
    fds: &[OsString],
    env: Vec<(OsString, OsString)>,
    store: &S,
    timeout: Duration,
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
            if reference::contains_scheme(value.as_bytes()) {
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

    let values = resolve_each_once(&slots, store, timeout, logger).await?;

    let mut plan_env = Vec::with_capacity(slots.len());
    let mut plan_fds = Vec::new();
    for (name, slot) in slots {
        let (reference, to_fd) = match slot {
            Slot::Plain(value) => {
                plan_env.push((name, EnvEntry::Plain(value)));
                continue;
            }
            Slot::Env(reference) => (reference, false),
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

/// Looks each distinct reference up once, in order of first use, stopping at the first
/// failure: no partial start (R4), and no second five-second wait on a hung bus.
async fn resolve_each_once<S: SecretStore>(
    slots: &[(OsString, Slot)],
    store: &S,
    timeout: Duration,
    logger: &Logger,
) -> Result<BTreeMap<Reference, SecretValue>, Failure> {
    let wanted: Vec<Reference> = slots
        .iter()
        .filter_map(|(_, slot)| match slot {
            Slot::Env(reference) | Slot::Fd(reference) => Some(reference.clone()),
            Slot::Plain(_) => None,
        })
        .collect();
    store.prepare(&wanted).await;
    let mut values = BTreeMap::new();
    for (name, slot) in slots {
        let (Slot::Env(reference) | Slot::Fd(reference)) = slot else {
            continue;
        };
        if values.contains_key(reference) {
            continue;
        }
        let started = Instant::now();
        let result = lookup(store, reference, timeout).await;
        logger.log(
            Level::Info,
            "resolve",
            json!({
                "ref": reference.redacted(),
                "ok": result.is_ok(),
                "ms": elapsed_ms(started),
            }),
        );
        match result {
            Ok(value) => {
                values.insert(reference.clone(), value);
            }
            Err(reason) => {
                return Err(Failure::Unresolved {
                    var: name.to_string_lossy().into_owned(),
                    reference: reference.clone(),
                    reason,
                });
            }
        }
    }
    Ok(values)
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
