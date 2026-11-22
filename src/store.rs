//! The store seam (stub).
use crate::reference::Reference;
use std::future::Future;
use zeroize::Zeroizing;

pub type SecretValue = Zeroizing<Vec<u8>>;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum StoreError {
    Locked,
    Unavailable(String),
    Failed(String),
}

impl StoreError {
    pub fn code(&self) -> &'static str {
        unimplemented!()
    }
}

pub trait SecretStore {
    fn lookup(&self, reference: &Reference) -> impl Future<Output = Result<Option<SecretValue>, StoreError>>;
}

#[derive(Debug, Default)]
pub struct InMemorySecretStore;

impl InMemorySecretStore {
    pub fn new() -> Self { unimplemented!() }
    pub fn unavailable() -> Self { unimplemented!() }
    #[must_use]
    pub fn with_value(self, _s: &str, _a: &str, _v: &[u8]) -> Self { unimplemented!() }
    #[must_use]
    pub fn with_locked(self, _s: &str, _a: &str) -> Self { unimplemented!() }
    #[must_use]
    pub fn with_hang(self, _s: &str, _a: &str) -> Self { unimplemented!() }
    pub fn lookups(&self) -> usize { unimplemented!() }
}

impl SecretStore for InMemorySecretStore {
    async fn lookup(&self, _reference: &Reference) -> Result<Option<SecretValue>, StoreError> {
        unimplemented!()
    }
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
