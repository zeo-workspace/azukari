//! The decision: what is released to whom. No sockets and no windows here; those come in
//! through `Prompter`, so every rule below has a test. What the operator changes by hand
//! (add, edit, remove) is in `manage.rs`, and who gives the password in `unlock.rs`.

use super::grants::{Active, Grants, HOUR, Now, SESSION};
use super::peer::{Peer, Process, is_alive};
use super::table::Table;
use super::vault::{Vault, Wanted};
use super::weigh::{Weighed, rule, weigh};
use super::window::{Item, Prompter, Question, Scope};
use crate::reference::{Id, Reference};
use crate::safe::SafeError;
use crate::secret::Policy;
use crate::store::SecretValue;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// A distinct question, and every place in the answers that waits for it.
struct Asked {
    peer: Peer,
    id: Id,
    policy: Policy,
    item: Item,
    places: Vec<(usize, usize)>,
}

/// What the operator released of what was asked, by position.
struct Released {
    asked: Vec<usize>,
    scope: Scope,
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

/// A value a process brought itself, so it may read it back to check. The value's hash is
/// here because the secret's value can change later, and the new one is not theirs.
pub(super) struct Created {
    pub process: Process,
    pub id: Id,
    pub hash: [u8; 32],
}

pub(super) struct State {
    pub vault: Vault,
    pub grants: Grants,
    /// What each process stored itself.
    pub created: Vec<Created>,
    /// Counts closings: an answer given to a window that was open before one is void.
    pub closings: u64,
}

pub struct Broker<P> {
    pub(super) prompter: P,
    pub(super) now: fn() -> Now,
    state: Mutex<State>,
    /// One question on screen at a time.
    asking: Mutex<()>,
}

impl<P> std::fmt::Debug for Broker<P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Broker").finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub struct Status {
    pub open: bool,
    /// The name of each open compartment, and how long it stays so.
    pub places: Vec<(String, Duration)>,
    pub secrets: usize,
    pub active: Vec<(Active, String)>,
}

impl<P: Prompter> Broker<P> {
    pub fn new(path: PathBuf, prompter: P, now: fn() -> Now) -> Self {
        Self {
            prompter,
            now,
            state: Mutex::new(State {
                vault: Vault::new(path),
                grants: Grants::default(),
                created: Vec::new(),
                closings: 0,
            }),
            asking: Mutex::default(),
        }
    }

    /// Every answer, if none needs the operator.
    pub fn known(&self, request: &Request) -> Option<Vec<Answer>> {
        let mut state = self.state();
        let now = self.tidy(&mut state);
        if !state.vault.is_open() {
            return None;
        }
        state.vault.refresh().ok()?;
        request
            .references
            .iter()
            .map(
                |reference| match weigh(&state, &request.peer, reference.id(), now) {
                    Weighed::Answer(answer) => Some(answer),
                    Weighed::Ask(..) | Weighed::Closed => None,
                },
            )
            .collect()
    }

    /// Decides for requests of one session together: at most one password, one window. Typing the password takes a while, and a project that opens goes on asking:
    /// `late` gives what arrived meanwhile, and its answers come last. It is told whether the safe
    /// was closed until now: then others waited for the password too, and only now go on.
    pub fn decide(
        &self,
        mut batch: Vec<Request>,
        late: impl FnOnce(bool) -> Vec<Request>,
    ) -> Vec<Vec<Answer>> {
        // Before the turn: whoever has it may be the one that opens the safe.
        let was_closed = !self.state().vault.is_open();
        let mut turn = Some(self.ask_alone());
        let Some(session) = batch.first().map(|request| request.peer.session) else {
            return Vec::new();
        };
        let mut opened = self.ensure_open(session, &wanted(&batch));
        let just_opened = was_closed && opened == Ok(true);
        if just_opened {
            // Who waits for it only to list goes on now, and may ask for what it finds.
            turn = None;
        }
        let late = late(just_opened);
        let _turn = turn.unwrap_or_else(|| self.ask_alone());
        if !late.is_empty() {
            batch.extend(late);
            if opened == Ok(true) {
                opened = self.ensure_open(session, &wanted(&batch));
            }
        }
        let batch = batch.as_slice();
        match opened {
            Ok(true) => {}
            Ok(false) => {
                let mut state = self.state();
                let now = (self.now)();
                for (request, id) in each(batch) {
                    state.grants.refuse(&request.peer, id, now);
                }
                return fill(batch, &Answer::Denied);
            }
            Err(detail) => return fill(batch, &Answer::Failed(detail)),
        }

        let (mut answers, mut asked, closings) = self.sort_out(batch);
        // The order the servers happened to start in would change from one time to the next.
        asked.sort_by(|a, b| {
            (a.item.title.to_lowercase(), &a.id).cmp(&(b.item.title.to_lowercase(), &b.id))
        });
        if !asked.is_empty() {
            let outcome = self.introduce(session).and_then(|()| self.ask(&asked));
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

    /// What is answered already, and each distinct question once with where its answer goes.
    fn sort_out(&self, batch: &[Request]) -> (Vec<Vec<Option<Answer>>>, Vec<Asked>, u64) {
        let mut state = self.state();
        let now = self.tidy(&mut state);
        let mut asked: Vec<Asked> = Vec::new();
        let mut answers = Vec::new();
        for (at, wanted) in batch.iter().enumerate() {
            let mut row = Vec::new();
            for (index, reference) in wanted.references.iter().enumerate() {
                let id = reference.id();
                let (details, place, policy) = match weigh(&state, &wanted.peer, id, now) {
                    Weighed::Answer(answer) => {
                        row.push(Some(answer));
                        continue;
                    }
                    // Its time ran out, or somebody locked it, since the password.
                    Weighed::Closed => {
                        row.push(Some(Answer::Closed));
                        continue;
                    }
                    Weighed::Ask(details, place, policy) => (details, place, policy),
                };
                row.push(None);
                let twin = asked
                    .iter_mut()
                    .find(|known| known.peer.purpose == wanted.peer.purpose && known.id == *id);
                if let Some(known) = twin {
                    known.places.push((at, index));
                } else {
                    asked.push(Asked {
                        peer: wanted.peer.clone(),
                        id: id.clone(),
                        policy,
                        item: Item::new(&wanted.peer, id, &details, &place, policy),
                        places: vec![(at, index)],
                    });
                }
            }
            answers.push(row);
        }
        (answers, asked, state.closings)
    }

    /// The window, then the password for the items that want one.
    fn ask(&self, asked: &[Asked]) -> Result<Released, String> {
        let nothing = Released {
            asked: Vec::new(),
            scope: Scope::Once,
        };
        let Some(first) = asked.first() else {
            return Ok(nothing);
        };
        let table = Table::new(
            asked
                .iter()
                .map(|one| (one.peer.purpose.folder.as_path(), &one.item)),
        );
        let mut question = Question {
            session: first.peer.session,
            program: first.peer.session_name.clone(),
            folder: table.folders[0].folder.clone(),
            items: table.items.clone(),
            folders: table.folders.clone(),
        };
        if question.folders.len() == 1 {
            question.folders.clear();
        }
        let Some(decision) = self.prompter.approve(&question)? else {
            return Ok(nothing);
        };
        // The window is another program: nothing is taken from it that was not asked.
        let mut released = table.released(&decision);
        let is_strict = |at: usize| asked[at].policy == Policy::EachPassword;
        let mut names: Vec<String> = released
            .iter()
            .filter(|&&at| is_strict(at))
            .map(|&at| asked[at].item.title.clone())
            .collect();
        // Once each, however many folders it is for: `asked` is in the order of the names.
        names.dedup();
        if !names.is_empty() && !self.confirm_with_password(first.peer.session, names)? {
            released.retain(|&at| !is_strict(at));
        }
        Ok(Released {
            asked: released,
            scope: decision.scope,
        })
    }

    /// Turns the operator's answer into grants, rules and values.
    fn settle(
        &self,
        asked: &[Asked],
        outcome: &Result<Released, String>,
        closings: u64,
        answers: &mut [Vec<Option<Answer>>],
    ) {
        let mut state = self.state();
        let now = self.tidy(&mut state);
        let void = state.closings != closings;
        let for_good = match outcome {
            Ok(released) if !void && matches!(released.scope, Scope::Session) => released
                .asked
                .iter()
                .filter_map(|&at| asked.get(at))
                .filter(|one| matches!(one.policy, Policy::Project))
                .map(|one| rule(&one.peer, &one.id))
                .collect(),
            _ => Vec::new(),
        };
        let remembered = state.vault.remember(for_good);
        for (index, one) in asked.iter().enumerate() {
            let answer = match outcome {
                Err(detail) => Answer::Failed(detail.clone()),
                Ok(released) if !void && released.asked.contains(&index) => {
                    let lasts = match released.scope {
                        Scope::Once => None,
                        Scope::Session => Some(SESSION),
                        Scope::Hour => Some(HOUR),
                    };
                    let kept = match (one.policy, lasts) {
                        (Policy::Each | Policy::EachPassword, _) | (_, None) => None,
                        // Not remembering is a nuisance, not a reason to withhold what was
                        // approved: it lasts the session then.
                        (Policy::Project, Some(SESSION))
                            if remembered.contains(&rule(&one.peer, &one.id)) =>
                        {
                            None
                        }
                        (Policy::Project | Policy::Session, lasts) => lasts,
                    };
                    if let Some(lasts) = kept {
                        state.grants.give(&one.peer, &one.id, lasts, now);
                    }
                    state
                        .vault
                        .value(&one.id)
                        .map_or(Answer::Absent, Answer::Value)
                }
                Ok(_) => {
                    state.grants.refuse(&one.peer, &one.id, now);
                    Answer::Denied
                }
            };
            for &(at, position) in &one.places {
                answers[at][position] = Some(answer.clone());
            }
        }
    }

    /// Whether each reference exists. Never opens anything and never asks.
    pub fn present(&self, references: &[Reference]) -> Vec<Result<bool, Answer>> {
        let mut state = self.state();
        self.tidy(&mut state);
        let _ = state.vault.refresh();
        let Some(index) = state.vault.index() else {
            return references.iter().map(|_| Err(Answer::Closed)).collect();
        };
        references
            .iter()
            .map(|reference| match index.at(reference.id()).count() {
                0 => Ok(false),
                1 => Ok(true),
                count => Err(Answer::Many(count)),
            })
            .collect()
    }

    /// Closes the safe: the values leave memory. Approvals stay, and work again once the
    /// password reopens it.
    pub fn close(&self) {
        let mut state = self.state();
        state.vault.close();
        state.created.clear();
        state.closings += 1;
    }

    pub fn status(&self) -> Status {
        let mut state = self.state();
        let now = self.tidy(&mut state);
        let index = state.vault.index();
        let title = |id: &Id| {
            index
                .and_then(|index| index.at(id).next())
                .map(|listed| listed.details.title().to_owned())
                .unwrap_or_default()
        };
        Status {
            open: index.is_some(),
            places: state
                .vault
                .open_places()
                .map(|(place, until)| (place.name.clone(), until.saturating_sub(now)))
                .collect(),
            secrets: index.map_or(0, |index| index.secrets().len()),
            active: state
                .grants
                .active(now)
                .into_iter()
                .map(|one| {
                    let title = title(&one.id);
                    (one, title)
                })
                .collect(),
        }
    }

    /// Ends what ran out, and returns the time used for it.
    pub(super) fn tidy(&self, state: &mut State) -> Now {
        let now = (self.now)();
        if state.vault.tidy(now) {
            state.closings += 1;
        }
        state.grants.prune(now, is_alive);
        state.created.retain(|one| is_alive(one.process));
        now
    }

    pub(super) fn state(&self) -> MutexGuard<'_, State> {
        hold(&self.state)
    }

    pub(super) fn ask_alone(&self) -> MutexGuard<'_, ()> {
        hold(&self.asking)
    }
}

/// What has to be open to answer them.
fn wanted(batch: &[Request]) -> Wanted {
    let mut folders: Vec<PathBuf> = batch
        .iter()
        .map(|request| request.peer.purpose.folder.clone())
        .collect();
    folders.sort_unstable();
    folders.dedup();
    Wanted {
        ids: each(batch).map(|(_, id)| id.clone()).collect(),
        folders,
        homes: Vec::new(),
    }
}

fn each(batch: &[Request]) -> impl Iterator<Item = (&Request, &Id)> {
    batch
        .iter()
        .flat_map(|request| request.references.iter().map(move |r| (request, r.id())))
}

fn fill(batch: &[Request], answer: &Answer) -> Vec<Vec<Answer>> {
    batch
        .iter()
        .map(|request| vec![answer.clone(); request.references.len()])
        .collect()
}

pub(super) fn said(error: &SafeError) -> String {
    error.to_string()
}

/// A thread that panicked holds no half-made change here: every one is a single
/// assignment. (A release build aborts on a panic anyway.)
fn hold<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
#[path = "broker_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "broker_folders_tests.rs"]
mod folders_tests;
