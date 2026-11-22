//! `check` (stub).
use crate::store::SecretStore;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Default)]
pub struct Report;
impl Report {
    pub fn ok(&self) -> bool { unimplemented!() }
    pub fn to_json(&self) -> Vec<u8> { unimplemented!() }
    pub fn to_text(&self) -> Vec<u8> { unimplemented!() }
}

pub async fn check<S: SecretStore>(_files: &[PathBuf], _env: &[(OsString, OsString)], _store: &S, _timeout: Duration) -> Report { unimplemented!() }

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
