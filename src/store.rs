//! Where values come from. The binary asks the agent (`agent_store`); tests keep them in
//! memory.

use crate::reference::Reference;
use crate::secret::{Details, Home};
use std::fmt;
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
/// The strings carry diagnostics, never a value.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum StoreError {
    /// `azukari init` was never run.
    NoSafe,
    /// The operator did not release it.
    Denied,
    /// The safe is closed, and this question does not open it.
    SafeClosed,
    /// The agent cannot be reached.
    Unavailable(String),
    Failed(String),
    /// Several entries have this ID, copied in `KeePassXC`. Which one is current cannot be
    /// known, so none is used.
    Ambiguous(usize),
}

impl StoreError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoSafe => "no_safe",
            Self::Denied => "denied",
            Self::SafeClosed => "safe_closed",
            Self::Unavailable(_) => "unavailable",
            Self::Failed(_) => "store_error",
            Self::Ambiguous(_) => "ambiguous",
        }
    }

    pub fn detail(&self) -> Option<String> {
        Some(match self {
            Self::NoSafe => "there is no safe yet; create one with azukari init".to_owned(),
            Self::Denied => "azukari asked, and it was not released".to_owned(),
            Self::SafeClosed => "open it with azukari open".to_owned(),
            Self::Unavailable(detail) | Self::Failed(detail) => detail.clone(),
            Self::Ambiguous(count) => {
                format!("{count} entries have this ID; delete the copies in KeePassXC")
            }
        })
    }
}

/// Answers for references. Each call takes all of them, because the operator is asked once
/// about everything that is needed together; the answers are in the order of the questions.
pub trait SecretStore {
    fn lookup(&self, references: &[Reference]) -> Vec<Result<Option<SecretValue>, StoreError>>;

    /// Whether each one exists, without its value and without asking the operator.
    fn probe(&self, references: &[Reference]) -> Vec<Result<bool, StoreError>>;
}

/// A value on its way into the safe.
#[derive(Clone, Debug)]
pub struct NewSecret {
    pub home: Home,
    pub details: Details,
    pub value: SecretValue,
}

/// A store that also takes values in, for `import`.
pub trait Keeper: SecretStore {
    /// Stores each value, or finds the secret that has it already. One reference per value,
    /// or an error, after which some may be stored: asking again finds those.
    fn keep(&self, secrets: &[NewSecret]) -> Result<Vec<Reference>, StoreError>;

    /// The secret that had each `secret://` reference. `homes` is where the ones not found
    /// are about to be stored: one password opens it all.
    fn once_was(
        &self,
        old: &[String],
        homes: &[Home],
    ) -> Result<Vec<Option<Reference>>, StoreError>;
}

#[cfg(any(test, feature = "test-support"))]
pub use memory::InMemorySecretStore;

#[cfg(any(test, feature = "test-support"))]
mod memory {
    use super::{Details, Home, Keeper, NewSecret, SecretStore, SecretValue, StoreError};
    use crate::reference::{Id, Reference};
    use std::cell::{Cell, RefCell};
    use std::fmt;

    #[derive(Clone)]
    enum Entry {
        Value(SecretValue),
        Fails(StoreError),
    }

    struct Kept {
        id: Id,
        home: Home,
        details: Details,
        entry: Entry,
    }

    /// A store held in memory, for tests. Compiled only for them and the `test-support`
    /// feature, never into a release.
    #[derive(Default)]
    pub struct InMemorySecretStore {
        kept: RefCell<Vec<Kept>>,
        /// Every answer is this error, as if the agent could not be reached.
        broken: Option<StoreError>,
        read_only: bool,
        garbles: bool,
        lookups: Cell<usize>,
        probes: Cell<usize>,
    }

    impl fmt::Debug for InMemorySecretStore {
        // IDs only: a value must not reach a log even through an assertion message.
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            let ids: Vec<Id> = self
                .kept
                .borrow()
                .iter()
                .map(|one| one.id.clone())
                .collect();
            f.debug_struct("InMemorySecretStore")
                .field("items", &ids)
                .field("broken", &self.broken)
                .finish_non_exhaustive()
        }
    }

    impl InMemorySecretStore {
        pub fn new() -> Self {
            Self::default()
        }

        /// A store whose every answer is `error`.
        pub fn broken(error: StoreError) -> Self {
            Self {
                broken: Some(error),
                ..Self::default()
            }
        }

        #[must_use]
        pub fn with_value(self, reference: &str, value: &[u8]) -> Self {
            self.with(reference, Entry::Value(SecretValue::new(value.to_vec())))
        }

        #[must_use]
        pub fn with_error(self, reference: &str, error: StoreError) -> Self {
            self.with(reference, Entry::Fails(error))
        }

        /// A value that came from a `secret://` reference.
        #[must_use]
        pub fn with_old(self, reference: &str, old: &str, value: &[u8]) -> Self {
            let store = self.with_value(reference, value);
            if let Some(one) = store.kept.borrow_mut().last_mut() {
                one.details.was = Some(old.to_owned());
            }
            store
        }

        /// A store that answers lookups and refuses new values.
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

        fn with(self, reference: &str, entry: Entry) -> Self {
            let reference = match crate::reference::parse(reference) {
                Ok(reference) => reference,
                Err(error) => panic!("{reference}: {error:?}"),
            };
            self.kept.borrow_mut().push(Kept {
                id: reference.id().clone(),
                home: Home::Shared,
                details: Details::for_variable(reference.variable().unwrap_or("KEY")),
                entry,
            });
            self
        }

        /// How many values were asked for, to prove deduplication and the no-reference path.
        pub fn lookups(&self) -> usize {
            self.lookups.get()
        }

        pub fn probes(&self) -> usize {
            self.probes.get()
        }

        /// What was stored: its reference, where, and everything known about it.
        pub fn contents(&self) -> Vec<(Reference, Home, Details)> {
            self.kept
                .borrow()
                .iter()
                .map(|one| {
                    (
                        Reference::new(one.id.clone(), Some(&one.details.variable)),
                        one.home.clone(),
                        one.details.clone(),
                    )
                })
                .collect()
        }

        fn find(&self, reference: &Reference) -> Result<Option<SecretValue>, StoreError> {
            if let Some(error) = &self.broken {
                return Err(error.clone());
            }
            let kept = self.kept.borrow();
            match kept.iter().find(|one| one.id == *reference.id()) {
                None => Ok(None),
                Some(one) => match &one.entry {
                    Entry::Value(value) => Ok(Some(value.clone())),
                    Entry::Fails(error) => Err(error.clone()),
                },
            }
        }
    }

    impl SecretStore for InMemorySecretStore {
        fn lookup(&self, references: &[Reference]) -> Vec<Result<Option<SecretValue>, StoreError>> {
            self.lookups.set(self.lookups.get() + references.len());
            references.iter().map(|one| self.find(one)).collect()
        }

        fn probe(&self, references: &[Reference]) -> Vec<Result<bool, StoreError>> {
            self.probes.set(self.probes.get() + references.len());
            references
                .iter()
                .map(|one| self.find(one).map(|found| found.is_some()))
                .collect()
        }
    }

    impl Keeper for InMemorySecretStore {
        fn keep(&self, secrets: &[NewSecret]) -> Result<Vec<Reference>, StoreError> {
            if let Some(error) = &self.broken {
                return Err(error.clone());
            }
            if self.read_only {
                return Err(StoreError::Failed("read only".to_owned()));
            }
            secrets.iter().map(|one| self.keep_one(one)).collect()
        }

        fn once_was(
            &self,
            old: &[String],
            _: &[Home],
        ) -> Result<Vec<Option<Reference>>, StoreError> {
            if let Some(error) = &self.broken {
                return Err(error.clone());
            }
            let contents = self.contents();
            Ok(old
                .iter()
                .map(|old| {
                    contents
                        .iter()
                        .find(|(_, _, details)| details.was.as_ref() == Some(old))
                        .map(|(reference, ..)| reference.clone())
                })
                .collect())
        }
    }

    impl InMemorySecretStore {
        fn keep_one(&self, new: &NewSecret) -> Result<Reference, StoreError> {
            let label = Some(new.details.variable.as_str());
            let mut kept = self.kept.borrow_mut();
            let same = kept.iter().find(|one| {
                one.home == new.home
                    && one.details.variable == new.details.variable
                    && matches!(&one.entry, Entry::Value(known) if **known == *new.value)
            });
            if let Some(same) = same {
                return Ok(Reference::new(same.id.clone(), label));
            }
            let id = Id::random().map_err(|e| StoreError::Failed(e.to_string()))?;
            let stored = if self.garbles {
                SecretValue::new(b"something else".to_vec())
            } else {
                new.value.clone()
            };
            kept.push(Kept {
                id: id.clone(),
                home: new.home.clone(),
                details: new.details.clone(),
                entry: Entry::Value(stored),
            });
            Ok(Reference::new(id, label))
        }
    }
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
