//! The decision: what is released to whom. No sockets and no windows here; those come in
//! through `Prompter`, so every rule below has a test.

use super::grants::{Active, Grants, HOUR, Now, SESSION};
use super::peer::{Peer, Process};
use super::unpinned::unpinned;
use crate::reference::Reference;
use crate::safe::{Found, OWN_SERVICE, Policy, Rule, Safe, SafeError};
use crate::store::SecretValue;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use zeroize::Zeroizing;

/// An open safe closes by itself after this long.
const SAFE_LASTS: Duration = Duration::from_hours(8);
const PASSWORD_TRIES: u8 = 3;

/// One row of the window.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Item {
    pub reference: String,
    pub command: String,
    pub policy: Policy,
    /// The package that would be fetched in whatever version is current.
    pub unpinned: Option<String>,
    /// The code-loading variables that are set, which the command line does not show.
    pub loaders: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Question {
    pub program: String,
    pub folder: String,
    pub items: Vec<Item>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Once,
    Session,
    Hour,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Decision {
    /// Positions in `Question::items`.
    pub released: Vec<usize>,
    pub scope: Scope,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum PasswordFor {
    Create,
    Open { wrong: Option<u8> },
    Confirm { references: Vec<String> },
    NewValue { reference: String },
}

/// Asks the operator. `Ok(None)` is a no: cancelled, closed or not answered in time.
/// `Err` means nobody could be asked.
pub trait Prompter: Send + Sync {
    fn password(&self, what: &PasswordFor) -> Result<Option<Zeroizing<String>>, String>;
    fn approve(&self, question: &Question) -> Result<Option<Decision>, String>;
}

/// A distinct question, and every place in the answers that waits for it.
struct Asked {
    request: Request,
    policy: Policy,
    places: Vec<(usize, usize)>,
}

/// The answer for one reference.
#[derive(Clone, Debug)]
pub enum Answer {
    Value(SecretValue),
    Absent,
    Many(usize),
    Denied,
    /// The safe is closed, and this question does not open it.
    Closed,
    Failed(String),
}

/// One request waiting for a decision.
#[derive(Clone, Debug)]
pub struct Request {
    pub peer: Peer,
    pub references: Vec<Reference>,
}

#[derive(Default)]
struct State {
    safe: Option<(Safe, Now)>,
    grants: Grants,
    /// What each process stored itself, which it may read back to check.
    created: Vec<(Process, Reference)>,
    /// Counts closings: an answer given to a window that was open before one is void.
    closings: u64,
}

pub struct Broker<P> {
    path: PathBuf,
    prompter: P,
    now: fn() -> Now,
    state: Mutex<State>,
    /// One question on screen at a time.
    asking: Mutex<()>,
}

impl<P> std::fmt::Debug for Broker<P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Broker")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub struct Status {
    pub open: bool,
    pub secrets: usize,
    pub closes_in: Duration,
    pub active: Vec<Active>,
}

impl<P: Prompter> Broker<P> {
    pub fn new(path: PathBuf, prompter: P, now: fn() -> Now) -> Self {
        Self {
            path,
            prompter,
            now,
            state: Mutex::default(),
            asking: Mutex::default(),
        }
    }

    /// Every answer, if none needs the operator.
    pub fn known(&self, request: &Request) -> Option<Vec<Answer>> {
        let mut state = self.state();
        let now = self.tidy(&mut state);
        let State {
            safe: Some((safe, _)),
            grants,
            created,
            ..
        } = &mut *state
        else {
            return None;
        };
        safe.refresh().ok()?;
        request
            .references
            .iter()
            .map(
                |reference| match weigh(safe, grants, created, &request.peer, reference, now) {
                    Weighed::Answer(answer) => Some(answer),
                    Weighed::Ask(_) => None,
                },
            )
            .collect()
    }

    /// Decides for requests of one session together: at most one password, one window.
    pub fn decide(&self, batch: &[Request]) -> Vec<Vec<Answer>> {
        let _asking = hold(&self.asking);
        match self.ensure_open() {
            Ok(true) => {}
            Ok(false) => {
                let mut state = self.state();
                let now = (self.now)();
                for (request, reference) in each(batch) {
                    state.grants.refuse(&request.peer, reference, now);
                }
                return fill(batch, &Answer::Denied);
            }
            Err(detail) => return fill(batch, &Answer::Failed(detail)),
        }

        let mut answers: Vec<Vec<Option<Answer>>> = Vec::new();
        // Each distinct question once, and where its answer goes.
        let mut asked: Vec<Asked> = Vec::new();
        let closings;
        {
            let mut state = self.state();
            let now = self.tidy(&mut state);
            closings = state.closings;
            let State {
                safe: Some((safe, _)),
                grants,
                created,
                ..
            } = &*state
            else {
                return fill(batch, &Answer::Denied);
            };
            for (at, wanted) in batch.iter().enumerate() {
                let mut row = Vec::new();
                for (index, reference) in wanted.references.iter().enumerate() {
                    match weigh(safe, grants, created, &wanted.peer, reference, now) {
                        Weighed::Answer(answer) => row.push(Some(answer)),
                        Weighed::Ask(policy) => {
                            row.push(None);
                            let twin = asked.iter_mut().find(|known| {
                                known.request.peer.purpose == wanted.peer.purpose
                                    && known.request.references.first() == Some(reference)
                            });
                            if let Some(known) = twin {
                                known.places.push((at, index));
                            } else {
                                let one = Request {
                                    peer: wanted.peer.clone(),
                                    references: vec![reference.clone()],
                                };
                                asked.push(Asked {
                                    request: one,
                                    policy,
                                    places: vec![(at, index)],
                                });
                            }
                        }
                    }
                }
                answers.push(row);
            }
        }
        // The order the servers happened to start in would change from one time to the next.
        asked.sort_by(|a, b| a.request.references.cmp(&b.request.references));
        if !asked.is_empty() {
            let outcome = self.ask(&asked);
            self.settle(&asked, &outcome, closings, &mut answers);
        }
        answers
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|answer| answer.unwrap_or(Answer::Denied))
                    .collect()
            })
            .collect()
    }

    /// The window, then the password for the items that want one.
    fn ask(&self, asked: &[Asked]) -> Result<Decision, String> {
        let nothing = Decision {
            released: Vec::new(),
            scope: Scope::Once,
        };
        let Some(first) = asked.first() else {
            return Ok(nothing);
        };
        let question = Question {
            program: first.request.peer.session_name.clone(),
            folder: first.request.peer.purpose.folder.display().to_string(),
            items: asked
                .iter()
                .map(|one| item(&one.request, one.policy))
                .collect(),
        };
        let Some(mut decision) = self.prompter.approve(&question)? else {
            return Ok(nothing);
        };
        // The window is another program: take nothing from it that was not asked.
        decision.released.retain(|&index| index < asked.len());
        let strict: Vec<usize> = decision
            .released
            .iter()
            .copied()
            .filter(|&index| asked[index].policy == Policy::EachPassword)
            .collect();
        if !strict.is_empty() && !self.confirmed(&question, &strict)? {
            decision.released.retain(|index| !strict.contains(index));
        }
        Ok(decision)
    }

    fn confirmed(&self, question: &Question, strict: &[usize]) -> Result<bool, String> {
        let what = PasswordFor::Confirm {
            references: strict
                .iter()
                .map(|&index| question.items[index].reference.clone())
                .collect(),
        };
        let Some(password) = self.prompter.password(&what)? else {
            return Ok(false);
        };
        match &self.state().safe {
            Some((safe, _)) => safe.accepts(&password).map_err(|e| e.to_string()),
            None => Ok(false),
        }
    }

    /// Turns the operator's answer into grants, rules and values.
    fn settle(
        &self,
        asked: &[Asked],
        outcome: &Result<Decision, String>,
        closings: u64,
        answers: &mut [Vec<Option<Answer>>],
    ) {
        let mut state = self.state();
        let now = self.tidy(&mut state);
        let void = state.closings != closings;
        let State { safe, grants, .. } = &mut *state;
        let mut rules = Vec::new();
        let mut kept = Vec::new();
        for (index, one) in asked.iter().enumerate() {
            let request = &one.request;
            let Some(reference) = request.references.first() else {
                continue;
            };
            let answer = match (outcome, safe.as_ref()) {
                (Err(detail), _) => Answer::Failed(detail.clone()),
                (Ok(decision), Some((safe, _))) if !void && decision.released.contains(&index) => {
                    let lasts = match decision.scope {
                        Scope::Once => None,
                        Scope::Session => Some(SESSION),
                        Scope::Hour => Some(HOUR),
                    };
                    match (one.policy, lasts) {
                        (Policy::Each | Policy::EachPassword, _) | (_, None) => {}
                        (Policy::Project, Some(SESSION)) => {
                            rules.push(rule(&request.peer, reference));
                            kept.push((&request.peer, reference));
                        }
                        (Policy::Project | Policy::Session, Some(lasts)) => {
                            grants.give(&request.peer, reference, lasts, now);
                        }
                    }
                    safe.value(reference).map_or(Answer::Absent, Answer::Value)
                }
                (Ok(_), _) => {
                    grants.refuse(&request.peer, reference, now);
                    Answer::Denied
                }
            };
            for &(at, position) in &one.places {
                answers[at][position] = Some(answer.clone());
            }
        }
        // Not remembering is a nuisance, not a reason to withhold what was approved.
        if let Some((safe, _)) = safe
            && !rules.is_empty()
            && safe.remember(&rules).is_err()
        {
            for (peer, reference) in &kept {
                grants.give(peer, reference, SESSION, now);
            }
        }
    }

    /// Whether each reference is in the safe. Never opens it and never asks.
    pub fn present(&self, references: &[Reference]) -> Vec<Result<bool, Answer>> {
        let mut state = self.state();
        self.tidy(&mut state);
        let Some((safe, _)) = &mut state.safe else {
            return references.iter().map(|_| Err(Answer::Closed)).collect();
        };
        if let Err(error) = safe.refresh() {
            let failed = Answer::Failed(error.to_string());
            return references.iter().map(|_| Err(failed.clone())).collect();
        }
        references
            .iter()
            .map(|reference| match safe.find(reference) {
                Found::Nothing => Ok(false),
                Found::One(_) => Ok(true),
                Found::Many(count) => Err(Answer::Many(count)),
            })
            .collect()
    }

    pub fn create(&self) -> Result<bool, String> {
        let _asking = hold(&self.asking);
        // Before asking for a password that would not be used.
        if self.path.symlink_metadata().is_ok() {
            return Err(SafeError::AlreadyExists.to_string());
        }
        let Some(password) = self.prompter.password(&PasswordFor::Create)? else {
            return Ok(false);
        };
        let safe = Safe::create(&self.path, &password).map_err(|e| e.to_string())?;
        self.state().safe = Some((safe, (self.now)() + SAFE_LASTS));
        Ok(true)
    }

    pub fn open(&self) -> Result<bool, String> {
        let _asking = hold(&self.asking);
        self.ensure_open()
    }

    /// Stores a value; `None` asks the operator for it. `Ok(false)` is a cancelled window.
    pub fn store(
        &self,
        peer: &Peer,
        reference: &Reference,
        value: Option<Zeroizing<String>>,
        policy: Option<Policy>,
        replace: bool,
    ) -> Result<bool, String> {
        if reference.service() == OWN_SERVICE {
            return Err(format!(
                "{OWN_SERVICE} is the name azukari keeps for itself"
            ));
        }
        let _asking = hold(&self.asking);
        if !self.ensure_open()? {
            return Ok(false);
        }
        // A program may add a value, but only the operator's own typing replaces one.
        if replace && value.is_some() {
            return Err("a stored value is replaced only from the window".to_owned());
        }
        let value = if let Some(value) = value {
            value
        } else {
            let what = PasswordFor::NewValue {
                reference: reference.to_string(),
            };
            match self.prompter.password(&what)? {
                Some(value) => value,
                None => return Ok(false),
            }
        };
        if value.is_empty() {
            return Err("an empty value is not stored".to_owned());
        }
        let mut state = self.state();
        let Some((safe, _)) = &mut state.safe else {
            return Err("the safe was closed meanwhile".to_owned());
        };
        safe.put(reference, &value, policy, replace)
            .map_err(|e| e.to_string())?;
        state.created.push((peer.process, reference.clone()));
        Ok(true)
    }

    /// Closes the safe: the values leave memory. Approvals stay, and work again once the
    /// password reopens it.
    pub fn close(&self) {
        let mut state = self.state();
        state.safe = None;
        state.created.clear();
        state.closings += 1;
    }

    pub fn status(&self) -> Status {
        let mut state = self.state();
        let now = self.tidy(&mut state);
        Status {
            open: state.safe.is_some(),
            secrets: state.safe.as_ref().map_or(0, |(safe, _)| safe.len()),
            closes_in: state
                .safe
                .as_ref()
                .map_or(Duration::ZERO, |(_, until)| until.saturating_sub(now)),
            active: state.grants.active(now),
        }
    }

    /// Asks for the password if the safe is closed. `Ok(false)`: the operator cancelled.
    fn ensure_open(&self) -> Result<bool, String> {
        {
            let mut state = self.state();
            self.tidy(&mut state);
            if let Some((safe, _)) = &mut state.safe {
                match safe.refresh() {
                    Ok(()) => return Ok(true),
                    // Changed on disk, with another password: ask for that one.
                    Err(SafeError::WrongPassword) => state.safe = None,
                    Err(error) => return Err(error.to_string()),
                }
            }
        }
        if self.path.symlink_metadata().is_err() {
            return Err(SafeError::NotFound.to_string());
        }
        let mut wrong = None;
        for tried in 1..=PASSWORD_TRIES {
            let Some(password) = self.prompter.password(&PasswordFor::Open { wrong })? else {
                return Ok(false);
            };
            match Safe::open(&self.path, &password) {
                Ok(safe) => {
                    self.state().safe = Some((safe, (self.now)() + SAFE_LASTS));
                    return Ok(true);
                }
                Err(SafeError::WrongPassword) => wrong = Some(PASSWORD_TRIES - tried),
                Err(error) => return Err(error.to_string()),
            }
        }
        Ok(false)
    }

    /// Ends what ran out, and returns the time used for it.
    fn tidy(&self, state: &mut State) -> Now {
        let now = (self.now)();
        if state.safe.as_ref().is_some_and(|(_, until)| now >= *until) {
            state.safe = None;
            state.closings += 1;
        }
        state.grants.prune(now, super::peer::is_alive);
        state
            .created
            .retain(|(process, _)| super::peer::is_alive(*process));
        now
    }

    fn state(&self) -> MutexGuard<'_, State> {
        hold(&self.state)
    }
}

enum Weighed {
    Answer(Answer),
    Ask(Policy),
}

fn weigh(
    safe: &Safe,
    grants: &Grants,
    created: &[(Process, Reference)],
    peer: &Peer,
    reference: &Reference,
    now: Now,
) -> Weighed {
    if reference.service() == OWN_SERVICE {
        return Weighed::Answer(Answer::Denied);
    }
    let policy = match safe.find(reference) {
        Found::Nothing => return Weighed::Answer(Answer::Absent),
        Found::Many(count) => return Weighed::Answer(Answer::Many(count)),
        // Remembered for good only when azukari itself starts what was approved.
        Found::One(Policy::Project) if !peer.purpose.handed => Policy::Session,
        Found::One(policy) => policy,
    };
    let own = created
        .iter()
        .any(|(process, known)| *process == peer.process && known == reference);
    let allowed = own
        || match policy {
            Policy::Each | Policy::EachPassword => false,
            Policy::Session => grants.allows(peer, reference, now),
            Policy::Project => {
                grants.allows(peer, reference, now) || safe.rules().contains(&rule(peer, reference))
            }
        };
    if allowed {
        return Weighed::Answer(safe.value(reference).map_or(Answer::Absent, Answer::Value));
    }
    if grants.just_refused(peer, reference, now) {
        return Weighed::Answer(Answer::Denied);
    }
    Weighed::Ask(policy)
}

fn item(request: &Request, policy: Policy) -> Item {
    let purpose = &request.peer.purpose;
    // The files that run, not the word that was typed.
    let mut command: Vec<String> = purpose
        .interpreter
        .iter()
        .chain([&purpose.program])
        .map(|file| file.display().to_string())
        .collect();
    command.extend(purpose.command.iter().skip(1).cloned());
    Item {
        reference: request
            .references
            .first()
            .map(ToString::to_string)
            .unwrap_or_default(),
        command: command.join(" "),
        policy,
        unpinned: unpinned(&purpose.command),
        loaders: purpose.loaders.clone(),
    }
}

fn rule(peer: &Peer, reference: &Reference) -> Rule {
    Rule {
        folder: peer.purpose.folder.display().to_string(),
        program: peer.purpose.program.display().to_string(),
        interpreter: peer
            .purpose
            .interpreter
            .as_ref()
            .map(|file| file.display().to_string()),
        command: peer.purpose.command.clone(),
        environment: peer.purpose.environment.clone(),
        reference: reference.to_string(),
    }
}

fn each(batch: &[Request]) -> impl Iterator<Item = (&Request, &Reference)> {
    batch
        .iter()
        .flat_map(|request| request.references.iter().map(move |r| (request, r)))
}

fn fill(batch: &[Request], answer: &Answer) -> Vec<Vec<Answer>> {
    batch
        .iter()
        .map(|request| vec![answer.clone(); request.references.len()])
        .collect()
}

/// A thread that panicked holds no half-made change here: every one is a single
/// assignment. (A release build aborts on a panic anyway.)
fn hold<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
#[path = "broker_tests.rs"]
mod tests;
