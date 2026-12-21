//! The store the binary uses: the agent's safe first, then the Secret Service.
//!
//! Without a safe (`azukari init` was never run) this is the Secret Service and nothing
//! else, as before. With one, a reference is looked for in the safe; only what is not
//! there comes from the keyring, so the two can live side by side while keys move over.
//! A value that is in both comes from the safe: the operator's rules for it hold.

use crate::agent::broker::Answer;
use crate::agent::client::{CallError, Paths, call};
use crate::agent::wire::{Call, Reply, WireAnswer};
use crate::reference::Reference;
use crate::store::{SecretStore, SecretValue, StoreError};
use std::cell::RefCell;
use std::collections::BTreeMap;

#[derive(Debug)]
pub struct GatedStore<S> {
    keyring: S,
    /// `None` when there is no safe.
    paths: Option<Paths>,
    /// Answers to `prepare`, each used by the lookup that follows.
    ready: RefCell<BTreeMap<Reference, Answer>>,
}

impl<S> GatedStore<S> {
    pub fn new(keyring: S, paths: Option<Paths>) -> Self {
        Self {
            keyring,
            paths: paths.filter(|paths| paths.safe.symlink_metadata().is_ok()),
            ready: RefCell::default(),
        }
    }
}

impl<S: SecretStore> SecretStore for GatedStore<S> {
    /// Blocks until the operator answered. Nothing else runs in this process meanwhile.
    async fn prepare(&self, references: &[Reference]) {
        let Some(paths) = &self.paths else { return };
        let mut wanted: Vec<Reference> = references.to_vec();
        wanted.sort();
        wanted.dedup();
        if wanted.is_empty() {
            return;
        }
        let answers = release(paths, &wanted);
        self.ready
            .borrow_mut()
            .extend(wanted.into_iter().zip(answers));
    }

    async fn lookup(&self, reference: &Reference) -> Result<Option<SecretValue>, StoreError> {
        let Some(paths) = &self.paths else {
            return self.keyring.lookup(reference).await;
        };
        let prepared = self.ready.borrow_mut().remove(reference);
        // `import` does not prepare: it looks for a free name in the place it writes to,
        // and what the keyring holds under that name does not matter there.
        let from_keyring = prepared.is_some();
        let answer = prepared.unwrap_or_else(|| {
            release(paths, std::slice::from_ref(reference))
                .pop()
                .unwrap_or_else(|| Answer::Failed("the agent gave no answer".to_owned()))
        });
        match answer {
            Answer::Value(value) => Ok(Some(value)),
            Answer::Absent if from_keyring => self.keyring.lookup(reference).await,
            Answer::Absent => Ok(None),
            other => Err(error_of(other)),
        }
    }

    async fn probe(&self, reference: &Reference) -> Result<bool, StoreError> {
        let Some(paths) = &self.paths else {
            return self.keyring.probe(reference).await;
        };
        let refs = vec![reference.to_string()];
        let in_safe = match call(paths, Call::Present { refs }, false) {
            Ok(Reply::Answers(mut answers)) => match answers.pop() {
                Some(WireAnswer::Present) => return Ok(true),
                Some(WireAnswer::Absent) => Ok(false),
                Some(other) => Err(error_of(other.into_answer())),
                None => Err(StoreError::Failed("the agent gave no answer".to_owned())),
            },
            Ok(other) => Err(refused(&other)),
            Err(CallError::NotRunning) => Err(StoreError::SafeClosed),
            Err(CallError::Io(error)) => Err(StoreError::Unavailable(error.to_string())),
        };
        match in_safe {
            Ok(_) => self.keyring.probe(reference).await,
            // A closed safe cannot say; the keyring may still have it.
            Err(StoreError::SafeClosed) => match self.keyring.probe(reference).await {
                Ok(true) => Ok(true),
                _ => Err(StoreError::SafeClosed),
            },
            Err(error) => Err(error),
        }
    }

    async fn create(&self, reference: &Reference, value: &SecretValue) -> Result<(), StoreError> {
        let Some(paths) = &self.paths else {
            return self.keyring.create(reference, value).await;
        };
        let text = std::str::from_utf8(value)
            .map_err(|_| StoreError::Failed("the safe keeps text only".to_owned()))?;
        let request = Call::Store {
            reference: reference.to_string(),
            value: Some(text.to_owned()),
            policy: None,
            replace: false,
        };
        match call(paths, request, true) {
            Ok(Reply::Done(true)) => Ok(()),
            Ok(Reply::Done(false)) => Err(StoreError::Denied),
            Ok(other) => Err(refused(&other)),
            Err(error) => Err(unreachable_agent(&error)),
        }
    }
}

/// One answer per reference, whatever happens.
fn release(paths: &Paths, references: &[Reference]) -> Vec<Answer> {
    let refs = references.iter().map(ToString::to_string).collect();
    let failure = match call(paths, Call::Release { refs }, true) {
        Ok(Reply::Answers(answers)) if answers.len() == references.len() => {
            return answers.into_iter().map(WireAnswer::into_answer).collect();
        }
        Ok(other) => refused(&other),
        Err(error) => unreachable_agent(&error),
    };
    let detail = failure.detail().unwrap_or_default();
    vec![Answer::Failed(detail); references.len()]
}

fn refused(reply: &Reply) -> StoreError {
    StoreError::Failed(match reply {
        Reply::Refused { detail, .. } => detail.clone(),
        _ => "the agent answered another question".to_owned(),
    })
}

fn unreachable_agent(error: &CallError) -> StoreError {
    StoreError::Unavailable(match error {
        CallError::NotRunning => "the agent is not running".to_owned(),
        CallError::Io(error) => format!("the agent: {error}"),
    })
}

fn error_of(answer: Answer) -> StoreError {
    match answer {
        Answer::Denied => StoreError::Denied,
        Answer::Closed => StoreError::SafeClosed,
        Answer::Many(count) => StoreError::Ambiguous(count),
        Answer::Failed(detail) => StoreError::Failed(detail),
        Answer::Value(_) | Answer::Absent => {
            StoreError::Failed("the agent answered another question".to_owned())
        }
    }
}
