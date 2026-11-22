//! From azukari's own environment to an exec plan: refuse references in argv (R3),
//! resolve every reference in env or fail closed (R4), bound each lookup (R11).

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
pub struct ExecPlan {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, EnvEntry)>,
    pub fds: Vec<(OsString, SecretValue)>,
}

impl fmt::Debug for ExecPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let fds: Vec<&OsString> = self.fds.iter().map(|(name, _)| name).collect();
        f.debug_struct("ExecPlan")
            .field("program", &self.program)
            .field("args", &self.args)
            .field("env", &self.env)
            .field("fds", &fds)
            .finish()
    }
}

/// Why a reference did not resolve.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Reason {
    NotFound,
    Store(StoreError),
    Timeout,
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

    fn detail(&self) -> Option<&str> {
        match self {
            Self::Store(error) => error.detail(),
            Self::NotFound | Self::Timeout | Self::EmptyOrLocked => None,
        }
    }
}

/// Why the command will not be started. Each names a variable or a reference, never a
/// value; a malformed or embedded reference is not echoed either, since it may be a
/// literal key with a scheme pasted in front.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Failure {
    ArgvReference {
        index: usize,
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
    FdNotInEnv {
        var: String,
    },
    FdNotReference {
        var: String,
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
}

impl Failure {
    pub fn code(&self) -> &'static str {
        match self {
            Self::ArgvReference { .. } => "reference_in_argv",
            Self::Malformed { .. } => "malformed_reference",
            Self::Embedded { .. } => "embedded_reference",
            Self::Unresolved { .. } => "unresolved",
            Self::NulInValue { .. } => "value_has_nul",
            Self::FdNotInEnv { .. } => "fd_not_in_env",
            Self::FdNotReference { .. } => "fd_not_a_reference",
            Self::NotSet { .. } => "not_set",
            Self::NotAReference { .. } => "not_a_reference",
            Self::DuplicateEnv { .. } => "duplicate_env",
        }
    }

    pub fn log(&self, logger: &Logger) {
        let fields = match self {
            Self::ArgvReference { index } => json!({
                "arg": index,
                "hint": "a reference in argv is readable by every user through /proc; put it in env and let the command read the variable",
            }),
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
                "ref": reference.to_string(),
                "reason": reason.code(),
                "detail": reason.detail(),
            }),
            Self::NulInValue { var, reference } => json!({
                "var": var,
                "ref": reference.to_string(),
                "reason": "the stored value holds a NUL byte, which no environment can carry",
            }),
            Self::FdNotInEnv { var }
            | Self::FdNotReference { var }
            | Self::NotSet { var }
            | Self::NotAReference { var }
            | Self::DuplicateEnv { var } => json!({"var": var}),
        };
        logger.log(Level::Error, self.code(), fields);
    }
}

/// One lookup under `timeout`; "not found" becomes a reason, like the errors.
pub async fn lookup<S: SecretStore>(
    store: &S,
    reference: &Reference,
    timeout: Duration,
) -> Result<SecretValue, Reason> {
    match tokio::time::timeout(timeout, store.lookup(reference)).await {
        Err(_) => Err(Reason::Timeout),
        Ok(Err(error)) => Err(Reason::Store(error)),
        Ok(Ok(None)) => Err(Reason::NotFound),
        Ok(Ok(Some(value))) => Ok(value),
    }
}

/// Refuses any argument carrying a scheme, anywhere in it (`--key=secret://…` too).
pub fn refuse_argv_references(command: &[OsString]) -> Result<(), Failure> {
    match command
        .iter()
        .position(|arg| reference::contains_scheme(arg.as_bytes()))
    {
        Some(index) => Err(Failure::ArgvReference { index }),
        None => Ok(()),
    }
}

/// The reference an env value holds, if any. `Ok(None)` is a plain value.
pub fn env_reference(var: &str, value: &OsString) -> Result<Option<Reference>, Failure> {
    let bytes = value.as_bytes();
    if reference::scheme_len(bytes).is_some() {
        return reference::parse_bytes(bytes)
            .map(Some)
            .map_err(|error| Failure::Malformed {
                var: var.to_owned(),
                error,
            });
    }
    if reference::contains_scheme(bytes) {
        return Err(Failure::Embedded {
            var: var.to_owned(),
        });
    }
    Ok(None)
}

pub async fn plan_exec<S: SecretStore>(
    command: Vec<OsString>,
    _names: &[OsString],
    fds: &[OsString],
    env: Vec<(OsString, OsString)>,
    store: &S,
    timeout: Duration,
    logger: &Logger,
) -> Result<ExecPlan, Failure> {
    let result = plan_inner(command, fds, env, store, timeout, logger).await;
    if let Err(failure) = &result {
        failure.log(logger);
    }
    result
}

async fn plan_inner<S: SecretStore>(
    command: Vec<OsString>,
    fds: &[OsString],
    env: Vec<(OsString, OsString)>,
    store: &S,
    timeout: Duration,
    logger: &Logger,
) -> Result<ExecPlan, Failure> {
    refuse_argv_references(&command)?;

    // Classify every variable before the first lookup, so a malformed reference fails
    // without touching the store.
    let mut slots: Vec<(OsString, Slot)> = Vec::with_capacity(env.len());
    for (name, value) in env {
        let var = name.to_string_lossy().into_owned();
        match env_reference(&var, &value)? {
            Some(reference) => slots.push((name, Slot::Reference(reference))),
            None if fds.contains(&name) => return Err(Failure::FdNotReference { var }),
            None => slots.push((name, Slot::Plain(value))),
        }
    }
    if let Some(missing) = fds
        .iter()
        .find(|fd| !slots.iter().any(|(name, _)| name == *fd))
    {
        return Err(Failure::FdNotInEnv {
            var: missing.to_string_lossy().into_owned(),
        });
    }

    let values = resolve_each_once(&slots, store, timeout, logger).await?;

    let mut plan_env = Vec::with_capacity(slots.len());
    let mut plan_fds = Vec::new();
    for (name, slot) in slots {
        match slot {
            Slot::Plain(value) => plan_env.push((name, EnvEntry::Plain(value))),
            Slot::Reference(reference) => {
                let Some(value) = values.get(&reference).cloned() else {
                    // resolve_each_once returned every reference or failed.
                    return Err(Failure::Unresolved {
                        var: name.to_string_lossy().into_owned(),
                        reference,
                        reason: Reason::NotFound,
                    });
                };
                if fds.contains(&name) {
                    plan_fds.push((name, value));
                } else {
                    plan_env.push((name, EnvEntry::Secret(value)));
                }
            }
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

enum Slot {
    Plain(OsString),
    Reference(Reference),
}

/// Looks each distinct reference up once, in order of first use, stopping at the first
/// failure: no partial start (R4), and no second five-second wait on a hung bus.
async fn resolve_each_once<S: SecretStore>(
    slots: &[(OsString, Slot)],
    store: &S,
    timeout: Duration,
    logger: &Logger,
) -> Result<BTreeMap<Reference, SecretValue>, Failure> {
    let mut values = BTreeMap::new();
    for (name, slot) in slots {
        let Slot::Reference(reference) = slot else {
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
                "ref": reference.to_string(),
                "ok": result.is_ok(),
                "ms": elapsed_ms(started),
            }),
        );
        let var = || name.to_string_lossy().into_owned();
        match result {
            Ok(value) if value.contains(&0) => {
                return Err(Failure::NulInValue {
                    var: var(),
                    reference: reference.clone(),
                });
            }
            Ok(value) => {
                values.insert(reference.clone(), value);
            }
            Err(reason) => {
                return Err(Failure::Unresolved {
                    var: var(),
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
