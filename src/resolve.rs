//! Env references to an exec plan (stub).
use crate::log::Logger;
use crate::reference::{RefError, Reference};
use crate::store::{SecretStore, SecretValue, StoreError};
use std::ffi::OsString;
use std::time::Duration;

pub enum EnvEntry { Plain(OsString), Secret(SecretValue) }
impl std::fmt::Debug for EnvEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("EnvEntry") }
}

#[derive(Debug)]
pub struct ExecPlan {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, EnvEntry)>,
    pub fds: Vec<(OsString, SecretValue)>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Reason { NotFound, Store(StoreError), Timeout }
impl Reason { pub fn code(&self) -> &'static str { unimplemented!() } }

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Failure {
    ArgvReference { index: usize },
    Malformed { var: String, error: RefError },
    Embedded { var: String },
    Unresolved { var: String, reference: Reference, reason: Reason },
    NulInValue { var: String, reference: Reference },
    FdNotInEnv { var: String },
    FdNotReference { var: String },
}
impl Failure { pub fn code(&self) -> &'static str { unimplemented!() } }

pub async fn lookup<S: SecretStore>(_store: &S, _reference: &Reference, _timeout: Duration) -> Result<SecretValue, Reason> { unimplemented!() }

pub async fn plan_exec<S: SecretStore>(
    _command: Vec<OsString>,
    _fds: &[OsString],
    _env: Vec<(OsString, OsString)>,
    _store: &S,
    _timeout: Duration,
    _logger: &Logger,
) -> Result<ExecPlan, Failure> { unimplemented!() }

#[cfg(test)]
#[path = "resolve_tests.rs"]
mod tests;
