//! Where values come from. The binary wires the Secret Service (`oo7_store`); tests wire
//! `InMemorySecretStore`. A later `systemd-creds` backend fits the same trait.

use crate::reference::Reference;
use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use zeroize::Zeroizing;

/// A secret's bytes, wiped when dropped. (Red stub: Debug still prints bytes.)
#[derive(Clone, Debug)]
pub struct SecretValue(Zeroizing<Vec<u8>>);

impl SecretValue {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(Zeroizing::new(bytes))
    }
}

impl std::ops::Deref for SecretValue {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

/// Why a lookup could not answer. "Not found" is not an error: it is `Ok(None)`.
/// The strings carry diagnostics from the store (a D-Bus error), never a value.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum StoreError {
    /// The item or its collection is locked; azukari never prompts to unlock.
    Locked,
    /// The store cannot be reached (no session bus, no Secret Service provider).
    Unavailable(String),
    /// The store answered with an error.
    Failed(String),
    /// Several items match one reference.
    Ambiguous(usize),
    /// The provider refused the encrypted session.
    EncryptionRefused,
}

impl StoreError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Locked => "locked",
            Self::Unavailable(_) => "unavailable",
            Self::Failed(_) => "store_error",
            Self::Ambiguous(_) => "ambiguous",
            Self::EncryptionRefused => "encryption_refused",
        }
    }

    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::Locked | Self::Ambiguous(_) | Self::EncryptionRefused => None,
            Self::Unavailable(detail) | Self::Failed(detail) => Some(detail),
        }
    }
}

/// Looks a reference up by its `service` and `account` attributes.
pub trait SecretStore {
    fn lookup(
        &self,
        reference: &Reference,
    ) -> impl Future<Output = Result<Option<SecretValue>, StoreError>>;

    fn probe(&self, reference: &Reference) -> impl Future<Output = Result<bool, StoreError>>;
}

enum Entry {
    Value(SecretValue),
    Locked,
    Hang,
}

/// A store held in memory, for tests: values, locked items, and items whose lookup
/// never completes (the shape of a wallet prompt nobody answers).
#[derive(Default)]
pub struct InMemorySecretStore {
    entries: BTreeMap<(String, String), Entry>,
    unavailable: bool,
    lookups: AtomicUsize,
}

impl fmt::Debug for InMemorySecretStore {
    // Keys only: a value must not reach a log even through a test's assertion message.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InMemorySecretStore")
            .field("items", &self.entries.keys().collect::<Vec<_>>())
            .field("unavailable", &self.unavailable)
            .finish_non_exhaustive()
    }
}

impl InMemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// A store whose every lookup fails as if the session bus were down.
    pub fn unavailable() -> Self {
        Self {
            unavailable: true,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn with_value(self, service: &str, account: &str, value: &[u8]) -> Self {
        self.with(
            service,
            account,
            Entry::Value(SecretValue::new(value.to_vec())),
        )
    }

    #[must_use]
    pub fn with_locked(self, service: &str, account: &str) -> Self {
        self.with(service, account, Entry::Locked)
    }

    /// Red stub: behaves as a single value.
    #[must_use]
    pub fn with_ambiguous(self, service: &str, account: &str, _count: usize) -> Self {
        self.with(
            service,
            account,
            Entry::Value(SecretValue::new(b"x".to_vec())),
        )
    }

    pub fn probes(&self) -> usize {
        0
    }

    #[must_use]
    pub fn with_hang(self, service: &str, account: &str) -> Self {
        self.with(service, account, Entry::Hang)
    }

    fn with(mut self, service: &str, account: &str, entry: Entry) -> Self {
        self.entries
            .insert((service.to_owned(), account.to_owned()), entry);
        self
    }

    /// How many lookups were made, to prove deduplication and the no-reference path.
    pub fn lookups(&self) -> usize {
        self.lookups.load(Ordering::Relaxed)
    }
}

impl SecretStore for InMemorySecretStore {
    async fn lookup(&self, reference: &Reference) -> Result<Option<SecretValue>, StoreError> {
        self.lookups.fetch_add(1, Ordering::Relaxed);
        if self.unavailable {
            return Err(StoreError::Unavailable(
                "in-memory store set unavailable".into(),
            ));
        }
        let key = (
            reference.service().to_owned(),
            reference.account().to_owned(),
        );
        match self.entries.get(&key) {
            None => Ok(None),
            Some(Entry::Value(value)) => Ok(Some(value.clone())),
            Some(Entry::Locked) => Err(StoreError::Locked),
            Some(Entry::Hang) => std::future::pending().await,
        }
    }

    /// Red stub: reads the value.
    async fn probe(&self, reference: &Reference) -> Result<bool, StoreError> {
        self.lookup(reference).await.map(|v| v.is_some())
    }
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
