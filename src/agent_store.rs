//! The store the binary uses: everything goes through the agent, which holds the safe and
//! asks the operator.

use crate::agent::broker::Answer;
use crate::agent::client::{CallError, Paths, call};
use crate::agent::wire::{Call, Reply, WireAnswer, WireNew};
use crate::reference::Reference;
use crate::secret::Home;
use crate::store::{Keeper, NewSecret, SecretStore, SecretValue, StoreError};
use zeroize::Zeroizing;

#[derive(Debug)]
pub struct AgentStore {
    paths: Option<Paths>,
}

impl AgentStore {
    /// `None` when there is no place for a safe: no home, or no runtime folder.
    pub fn new(paths: Option<Paths>) -> Self {
        Self { paths }
    }

    fn paths(&self) -> Result<&Paths, StoreError> {
        let paths = self.paths.as_ref().ok_or_else(|| {
            StoreError::Unavailable("HOME and XDG_RUNTIME_DIR must be set".to_owned())
        })?;
        if paths.safe.symlink_metadata().is_err() {
            return Err(StoreError::NoSafe);
        }
        Ok(paths)
    }

    /// Asks the agent, starting it if needed.
    fn ask(&self, request: &Call) -> Result<Reply, StoreError> {
        call(self.paths()?, request, true).map_err(|error| unreachable_agent(&error))
    }
}

impl SecretStore for AgentStore {
    /// Blocks until the operator answered.
    fn lookup(&self, references: &[Reference]) -> Vec<Result<Option<SecretValue>, StoreError>> {
        if references.is_empty() {
            return Vec::new();
        }
        let refs = texts(references);
        answers(references, self.ask(&Call::Release { refs }))
            .into_iter()
            .map(|answer| match answer?.into_answer() {
                Answer::Value(value) => Ok(Some(value)),
                Answer::Absent => Ok(None),
                other => Err(error_of(other)),
            })
            .collect()
    }

    /// Neither starts the agent nor opens anything.
    fn probe(&self, references: &[Reference]) -> Vec<Result<bool, StoreError>> {
        let refs = texts(references);
        let reply =
            self.paths()
                .and_then(|paths| match call(paths, &Call::Present { refs }, false) {
                    Err(CallError::NotRunning) => Err(StoreError::SafeClosed),
                    other => other.map_err(|error| unreachable_agent(&error)),
                });
        answers(references, reply)
            .into_iter()
            .map(|answer| match answer? {
                WireAnswer::Present => Ok(true),
                WireAnswer::Absent => Ok(false),
                other => Err(error_of(other.into_answer())),
            })
            .collect()
    }
}

impl Keeper for AgentStore {
    fn keep(&self, secrets: &[NewSecret]) -> Result<Vec<Reference>, StoreError> {
        let secrets_out = secrets
            .iter()
            .map(|one| {
                let text = std::str::from_utf8(&one.value)
                    .map_err(|_| StoreError::Failed("the safe keeps text only".to_owned()))?;
                Ok(WireNew {
                    home: one.home.clone(),
                    details: one.details.clone(),
                    value: Some(Zeroizing::new(text.to_owned())),
                })
            })
            .collect::<Result<_, _>>()?;
        match self.ask(&Call::Add {
            secrets: secrets_out,
        })? {
            Reply::Stored(stored) if stored.len() == secrets.len() => Ok(stored
                .into_iter()
                .zip(secrets)
                .map(|((id, _), one)| Reference::new(id, Some(&one.details.variable)))
                .collect()),
            other => Err(refused(&other)),
        }
    }

    fn once_was(
        &self,
        old: &[String],
        homes: &[Home],
    ) -> Result<Vec<Option<Reference>>, StoreError> {
        let request = Call::Was {
            old: old.to_vec(),
            homes: homes.to_vec(),
        };
        match self.ask(&request)? {
            Reply::Was(known) if known.len() == old.len() => Ok(known
                .into_iter()
                .map(|one| one.map(|(id, variable)| Reference::new(id, Some(&variable))))
                .collect()),
            other => Err(refused(&other)),
        }
    }
}

fn texts(references: &[Reference]) -> Vec<String> {
    references.iter().map(ToString::to_string).collect()
}

/// One answer per reference, whatever happened.
fn answers(
    references: &[Reference],
    reply: Result<Reply, StoreError>,
) -> Vec<Result<WireAnswer, StoreError>> {
    let error = match reply {
        Ok(Reply::Answers(answers)) if answers.len() == references.len() => {
            return answers.into_iter().map(Ok).collect();
        }
        Ok(other) => refused(&other),
        Err(error) => error,
    };
    references.iter().map(|_| Err(error.clone())).collect()
}

fn refused(reply: &Reply) -> StoreError {
    match reply {
        Reply::Refused { detail, .. } => StoreError::Failed(detail.clone()),
        Reply::Done(false) => StoreError::Denied,
        _ => other_question(),
    }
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
        Answer::Value(_) | Answer::Absent => other_question(),
    }
}

fn other_question() -> StoreError {
    StoreError::Failed("the agent answered another question".to_owned())
}
