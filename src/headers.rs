//! `--headers` (stub).
use crate::log::Logger;
use crate::reference::{RefError, Reference};
use crate::resolve::Reason;
use crate::store::SecretStore;
use std::ffi::OsString;
use std::time::Duration;
use zeroize::Zeroizing;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum HeaderFailure {
    NotUtf8 { index: usize },
    MissingEquals { index: usize },
    BadName { index: usize },
    Duplicate { name: String },
    Malformed { name: String, error: RefError },
    Unresolved { name: String, reference: Reference, reason: Reason },
    BadValue { name: String },
}
impl HeaderFailure { pub fn code(&self) -> &'static str { unimplemented!() } }

pub async fn render<S: SecretStore>(_specs: &[OsString], _store: &S, _timeout: Duration, _logger: &Logger) -> Result<Zeroizing<Vec<u8>>, HeaderFailure> { unimplemented!() }

#[cfg(test)]
#[path = "headers_tests.rs"]
mod tests;
