//! Where values come from. The binary wires the Secret Service (`oo7_store`); tests wire
//! `InMemorySecretStore`. A later `systemd-creds` backend fits the same trait.

use crate::reference::Reference;
use std::fmt;
use std::future::Future;
use zeroize::Zeroizing;

/// A secret's bytes, wiped when dropped. A newtype so that no `{:?}` anywhere can print
/// them: `Zeroizing`'s own `Debug` would (review I1).
#[derive(Clone)]
pub struct SecretValue(Zeroizing<Vec<u8>>);

impl SecretValue {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(Zeroizing::new(bytes))
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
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
    /// The operator did not release it.
    Denied,
    /// azukari's safe is closed, and this question does not open it.
    SafeClosed,
    /// The store cannot be reached (no session bus, no Secret Service provider).
    Unavailable(String),
    /// The store answered with an error.
    Failed(String),
    /// Several items carry these attributes. Which one is current cannot be known (a
    /// stale copy left beside a rotated key), so none is used (operator, 2026-11-22).
    Ambiguous(usize),
    /// The provider would only open a plain session, and plain was not allowed.
    EncryptionRefused,
}

impl StoreError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Locked => "locked",
            Self::Denied => "denied",
            Self::SafeClosed => "safe_closed",
            Self::Unavailable(_) => "unavailable",
            Self::Failed(_) => "store_error",
            Self::Ambiguous(_) => "ambiguous",
            Self::EncryptionRefused => "encryption_refused",
        }
    }

    pub fn detail(&self) -> Option<String> {
        match self {
            Self::Locked => None,
            Self::Denied => Some("not released in azukari's window".to_owned()),
            Self::SafeClosed => Some("open it with azukari open".to_owned()),
            Self::Unavailable(detail) | Self::Failed(detail) => Some(detail.clone()),
            Self::Ambiguous(count) => Some(format!(
                "{count} items match; remove the duplicate so exactly one remains"
            )),
            Self::EncryptionRefused => Some(
                "the Secret Service refused an encrypted session; pass --allow-plain-session \
                 to accept a plain one"
                    .to_owned(),
            ),
        }
    }

    /// The store itself is gone or hung: asking it again about another reference
    /// would only fail the same way, slower.
    pub fn is_store_wide(&self) -> bool {
        matches!(self, Self::Unavailable(_) | Self::EncryptionRefused)
    }
}

/// Looks a reference up by its `service` and `account` attributes.
pub trait SecretStore {
    /// Told once, before a run's lookups, everything it will read, so that a store that
    /// asks the operator asks one time. Not bound by the lookup timeout.
    fn prepare(&self, _references: &[Reference]) -> impl Future<Output = ()> {
        std::future::ready(())
    }

    /// The value of the one item that matches.
    fn lookup(
        &self,
        reference: &Reference,
    ) -> impl Future<Output = Result<Option<SecretValue>, StoreError>>;

    /// Whether exactly one unlocked item matches, without reading its value: `check`
    /// must not fetch secrets (a provider may ask the operator about every read).
    fn probe(&self, reference: &Reference) -> impl Future<Output = Result<bool, StoreError>>;

    /// Stores a new item. The caller looked first and found none; an item that appears in
    /// between is not replaced, and the next lookup answers `Ambiguous`.
    fn create(
        &self,
        reference: &Reference,
        value: &SecretValue,
    ) -> impl Future<Output = Result<(), StoreError>>;
}

#[cfg(any(test, feature = "test-support"))]
pub use memory::InMemorySecretStore;

#[cfg(any(test, feature = "test-support"))]
mod memory {
    use super::{SecretStore, SecretValue, StoreError};
    use crate::reference::Reference;
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::fmt;
    use std::future::Future;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Clone)]
    enum Entry {
        Value(SecretValue),
        Locked,
        Hang,
        Ambiguous(usize),
    }

    /// A store held in memory, for tests: values, locked items, ambiguous ones, and
    /// items whose lookup never completes (a wallet prompt nobody answers). Compiled
    /// only for tests and the `test-support` feature, never into a release.
    #[derive(Default)]
    pub struct InMemorySecretStore {
        entries: RefCell<BTreeMap<(String, String), Entry>>,
        unavailable: bool,
        read_only: bool,
        garbles: bool,
        lookups: AtomicUsize,
        probes: AtomicUsize,
    }

    impl fmt::Debug for InMemorySecretStore {
        // Keys only: a value must not reach a log even through an assertion message.
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("InMemorySecretStore")
                .field("items", &self.entries.borrow().keys().collect::<Vec<_>>())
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

        #[must_use]
        pub fn with_hang(self, service: &str, account: &str) -> Self {
            self.with(service, account, Entry::Hang)
        }

        /// `count` items carrying the same attributes.
        #[must_use]
        pub fn with_ambiguous(self, service: &str, account: &str, count: usize) -> Self {
            self.with(service, account, Entry::Ambiguous(count))
        }

        /// A store that answers lookups and refuses new items.
        #[must_use]
        pub fn read_only(mut self) -> Self {
            self.read_only = true;
            self
        }

        /// A store that keeps something else than what it was given.
        #[must_use]
        pub fn garbling(mut self) -> Self {
            self.garbles = true;
            self
        }

        fn with(self, service: &str, account: &str, entry: Entry) -> Self {
            self.entries
                .borrow_mut()
                .insert((service.to_owned(), account.to_owned()), entry);
            self
        }

        /// How many values were read, to prove deduplication and the no-reference path.
        pub fn lookups(&self) -> usize {
            self.lookups.load(Ordering::Relaxed)
        }

        /// How many existence probes were made.
        pub fn probes(&self) -> usize {
            self.probes.load(Ordering::Relaxed)
        }

        async fn find(&self, reference: &Reference) -> Result<Option<SecretValue>, StoreError> {
            if self.unavailable {
                return Err(StoreError::Unavailable(
                    "in-memory store set unavailable".into(),
                ));
            }
            let key = (
                reference.service().to_owned(),
                reference.account().to_owned(),
            );
            let entry = self.entries.borrow().get(&key).cloned();
            match entry {
                None => Ok(None),
                Some(Entry::Value(value)) => Ok(Some(value)),
                Some(Entry::Locked) => Err(StoreError::Locked),
                Some(Entry::Ambiguous(count)) => Err(StoreError::Ambiguous(count)),
                Some(Entry::Hang) => std::future::pending().await,
            }
        }
    }

    impl SecretStore for InMemorySecretStore {
        async fn lookup(&self, reference: &Reference) -> Result<Option<SecretValue>, StoreError> {
            self.lookups.fetch_add(1, Ordering::Relaxed);
            self.find(reference).await
        }

        async fn probe(&self, reference: &Reference) -> Result<bool, StoreError> {
            self.probes.fetch_add(1, Ordering::Relaxed);
            self.find(reference).await.map(|found| found.is_some())
        }

        fn create(
            &self,
            reference: &Reference,
            value: &SecretValue,
        ) -> impl Future<Output = Result<(), StoreError>> {
            if self.read_only {
                let refused = StoreError::Failed("in-memory store set read-only".into());
                return std::future::ready(Err(refused));
            }
            let kept = if self.garbles {
                SecretValue::new(b"something else".to_vec())
            } else {
                value.clone()
            };
            let key = (
                reference.service().to_owned(),
                reference.account().to_owned(),
            );
            self.entries.borrow_mut().insert(key, Entry::Value(kept));
            std::future::ready(Ok(()))
        }
    }
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
