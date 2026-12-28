//! A broker with scripted answers, for the tests of what it releases and of what it changes.

use super::broker::{Answer, Broker, Request};
use super::grants::Now;
use super::peer::{Peer, Process};
use super::vault::{Vault, Wanted};
use super::window::{Change, Decision, PasswordFor, Prompter, Question, Scope};
use crate::reference::{Id, Reference};
use crate::secret::{Details, Home, Policy};
use crate::test_util::{peer, temp_dir};
use std::cell::Cell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use zeroize::Zeroizing;

pub const PASSWORD: &str = "fixture password";

thread_local! {
    static CLOCK: Cell<u64> = const { Cell::new(1_000) };
}

pub fn clock() -> Now {
    Duration::from_secs(CLOCK.get())
}

pub fn wait(time: Duration) {
    CLOCK.set(CLOCK.get() + time.as_secs());
}

fn hold<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Answers in the order given, and keeps what it was asked.
#[derive(Default)]
pub struct ScriptedPrompter {
    passwords: Mutex<VecDeque<Option<&'static str>>>,
    decisions: Mutex<VecDeque<Option<Decision>>>,
    confirmations: Mutex<VecDeque<bool>>,
    questions: Mutex<Vec<Question>>,
    asked_passwords: Mutex<Vec<PasswordFor>>,
    changes: Mutex<Vec<Change>>,
    /// The application that waits to show the questions.
    waiting: Mutex<Option<&'static str>>,
    /// Whether each one that waited was let.
    admitted: Mutex<Vec<bool>>,
}

impl Prompter for ScriptedPrompter {
    fn password(
        &self,
        _: Process,
        what: &PasswordFor,
    ) -> Result<Option<Zeroizing<String>>, String> {
        hold(&self.asked_passwords).push(what.clone());
        hold(&self.passwords)
            .pop_front()
            .map(|answer| answer.map(|text| Zeroizing::new(text.to_owned())))
            .ok_or_else(|| "no password expected".to_owned())
    }

    fn approve(&self, question: &Question) -> Result<Option<Decision>, String> {
        hold(&self.questions).push(question.clone());
        hold(&self.decisions)
            .pop_front()
            .ok_or_else(|| "no window expected".to_owned())
    }

    fn confirm(&self, change: &Change) -> Result<bool, String> {
        hold(&self.changes).push(change.clone());
        hold(&self.confirmations)
            .pop_front()
            .ok_or_else(|| "no confirmation expected".to_owned())
    }

    fn waiting(&self, _: Process) -> Option<String> {
        hold(&self.waiting).map(str::to_owned)
    }

    fn admit(&self, _: Process) {
        *hold(&self.waiting) = None;
        hold(&self.admitted).push(true);
    }

    fn dismiss(&self, _: Process) {
        *hold(&self.waiting) = None;
        hold(&self.admitted).push(false);
    }
}

/// A broker, and the IDs of what its safe holds.
pub struct Scene {
    pub broker: Broker<ScriptedPrompter>,
    pub path: PathBuf,
    pub ids: Vec<Id>,
}

/// A safe with these secrets in the project `/work`, closed. Each value is
/// `value of VARIABLE`.
pub fn scene(name: &str, secrets: &[(&str, Policy)]) -> Scene {
    let secrets: Vec<_> = secrets
        .iter()
        .map(|(variable, policy)| {
            let details = Details {
                policy: *policy,
                ..Details::for_variable(variable)
            };
            (project("/work"), details)
        })
        .collect();
    scene_with(name, &secrets)
}

pub fn scene_with(name: &str, secrets: &[(Home, Details)]) -> Scene {
    let path = temp_dir(name).join("azukari/agents.kdbx");
    let mut vault = Vault::new(path.clone());
    let wanted = Wanted {
        homes: secrets.iter().map(|(home, _)| home.clone()).collect(),
        ..Wanted::default()
    };
    vault.create(PASSWORD, &Wanted::default(), clock()).unwrap();
    vault.unlock(PASSWORD, &wanted, clock()).unwrap();
    let ids = secrets
        .iter()
        .map(|(home, details)| {
            let value = format!("value of {}", details.variable);
            vault.add(home, details, &value).unwrap().0
        })
        .collect();
    Scene {
        broker: Broker::new(path.clone(), ScriptedPrompter::default(), clock),
        path,
        ids,
    }
}

impl Scene {
    pub fn passwords(&self, answers: &[Option<&'static str>]) -> &Self {
        hold(&self.broker.prompter.passwords).extend(answers);
        self
    }

    pub fn decisions(&self, answers: Vec<Option<Decision>>) -> &Self {
        hold(&self.broker.prompter.decisions).extend(answers);
        self
    }

    pub fn confirmations(&self, answers: &[bool]) -> &Self {
        hold(&self.broker.prompter.confirmations).extend(answers);
        self
    }

    pub fn application_waits(&self) -> &Self {
        *hold(&self.broker.prompter.waiting) = Some("zeo");
        self
    }

    pub fn admitted(&self) -> Vec<bool> {
        hold(&self.broker.prompter.admitted).clone()
    }

    pub fn questions(&self) -> Vec<Question> {
        hold(&self.broker.prompter.questions).clone()
    }

    pub fn asked_passwords(&self) -> Vec<PasswordFor> {
        hold(&self.broker.prompter.asked_passwords).clone()
    }

    pub fn changes(&self) -> Vec<Change> {
        hold(&self.broker.prompter.changes).clone()
    }

    pub fn reference(&self, at: usize) -> Reference {
        Reference::new(self.ids[at].clone(), None)
    }

    /// `command` in `/work` asking for the secrets at these positions.
    pub fn asks(&self, command: &str, at: &[usize]) -> Request {
        Request {
            peer: here(command),
            references: at.iter().map(|&at| self.reference(at)).collect(),
        }
    }

    pub fn decide(&self, request: &Request) -> Vec<String> {
        self.decide_together(vec![request.clone()], |_| Vec::new())
            .remove(0)
    }

    /// `late` is what arrived while the password was typed.
    pub fn decide_together(
        &self,
        requests: Vec<Request>,
        late: impl FnOnce(bool) -> Vec<Request>,
    ) -> Vec<Vec<String>> {
        let answers = self.broker.decide(requests, late);
        answers.iter().map(|one| words(one)).collect()
    }

    pub fn known(&self, request: &Request) -> Option<Vec<String>> {
        self.broker.known(request).map(|answers| words(&answers))
    }
}

pub fn project(folder: &str) -> Home {
    Home::Project(folder.into())
}

/// A peer whose session is this test process, so `tidy` finds it alive.
pub fn here(command: &str) -> Peer {
    let me = i32::try_from(std::process::id()).unwrap();
    let mut peer = peer(me, command);
    peer.session.started = super::peer::started_for_tests(me);
    peer.process = peer.session;
    peer
}

#[allow(clippy::unnecessary_wraps)] // As the prompter answers.
pub fn yes(released: &[usize], scope: Scope) -> Option<Decision> {
    Some(Decision {
        released: released.to_vec(),
        folders: None,
        scope,
    })
}

/// The same for a question about several folders.
#[allow(clippy::unnecessary_wraps)] // As the prompter answers.
pub fn yes_in(folders: &[usize], released: &[usize], scope: Scope) -> Option<Decision> {
    Some(Decision {
        released: released.to_vec(),
        folders: Some(folders.to_vec()),
        scope,
    })
}

pub fn words(answers: &[Answer]) -> Vec<String> {
    answers
        .iter()
        .map(|answer| match answer {
            Answer::Value(value) => String::from_utf8_lossy(value).into_owned(),
            Answer::Failed(_) => "failed".to_owned(),
            other => format!("{other:?}").to_lowercase(),
        })
        .collect()
}
