use super::*;
use crate::test_util::{peer, reference, temp_dir};
use std::cell::Cell;
use std::collections::VecDeque;

const PASSWORD: &str = "fixture password";

thread_local! {
    static CLOCK: Cell<u64> = const { Cell::new(1_000) };
}

fn clock() -> Now {
    Duration::from_secs(CLOCK.get())
}

fn wait(time: Duration) {
    CLOCK.set(CLOCK.get() + time.as_secs());
}

/// Answers in the order given, and keeps what it was asked.
#[derive(Default)]
struct ScriptedPrompter {
    passwords: Mutex<VecDeque<Option<&'static str>>>,
    decisions: Mutex<VecDeque<Option<Decision>>>,
    questions: Mutex<Vec<Question>>,
    asked_passwords: Mutex<Vec<PasswordFor>>,
}

impl Prompter for ScriptedPrompter {
    fn password(&self, what: &PasswordFor) -> Result<Option<Zeroizing<String>>, String> {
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
}

/// A peer whose session is this test process, so `prune` finds it alive.
fn here(command: &str) -> Peer {
    let me = i32::try_from(std::process::id()).unwrap();
    let started = super::super::peer::started_for_tests(me);
    let mut peer = peer(me, command);
    peer.session.started = started;
    peer.process = peer.session;
    peer
}

fn broker(name: &str, secrets: &[(&str, Policy)]) -> Broker<ScriptedPrompter> {
    let path = temp_dir(name).join("agents.kdbx");
    let mut safe = Safe::create(&path, PASSWORD).unwrap();
    for (text, policy) in secrets {
        let value = format!("value of {text}");
        safe.put(&reference(text), &value, Some(*policy), false)
            .unwrap();
    }
    Broker::new(path, ScriptedPrompter::default(), clock)
}

#[allow(clippy::unnecessary_wraps)] // As the prompter answers.
fn yes(released: &[usize], scope: Scope) -> Option<Decision> {
    Some(Decision {
        released: released.to_vec(),
        scope,
    })
}

fn expect(
    broker: &Broker<ScriptedPrompter>,
    passwords: &[Option<&'static str>],
    decisions: Vec<Option<Decision>>,
) {
    hold(&broker.prompter.passwords).extend(passwords);
    hold(&broker.prompter.decisions).extend(decisions);
}

fn asks(command: &str, references: &[&str]) -> Request {
    Request {
        peer: here(command),
        references: references.iter().map(|text| reference(text)).collect(),
    }
}

fn words(answers: &[Answer]) -> Vec<String> {
    answers
        .iter()
        .map(|answer| match answer {
            Answer::Value(value) => String::from_utf8_lossy(value).into_owned(),
            Answer::Failed(_) => "failed".to_owned(),
            other => format!("{other:?}").to_lowercase(),
        })
        .collect()
}

const A: &str = "secret://svc/a";
const B: &str = "secret://svc/b";

#[test]
fn several_servers_get_one_password_and_one_window() {
    let broker = broker(
        "broker-batch",
        &[(A, Policy::Session), (B, Policy::Session)],
    );
    expect(&broker, &[Some(PASSWORD)], vec![yes(&[0], Scope::Session)]);
    let batch = [asks("npx one", &[A]), asks("two", &[B, A])];
    let answers = broker.decide(&batch);
    // The one left unticked does not start; the others do. A for `two` was a row of its own.
    assert_eq!(words(&answers[0]), ["value of secret://svc/a"]);
    assert_eq!(words(&answers[1]), ["denied", "denied"]);
    let questions = hold(&broker.prompter.questions);
    assert_eq!(questions.len(), 1);
    let rows: Vec<_> = questions[0]
        .items
        .iter()
        .map(|item| (item.reference.as_str(), item.command.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            (A, "/usr/bin/tool one"),
            (A, "/usr/bin/tool"),
            (B, "/usr/bin/tool")
        ]
    );
    assert_eq!(questions[0].items[0].unpinned.as_deref(), Some("one"));
}

#[test]
fn a_restarted_server_opens_no_window() {
    let broker = broker("broker-again", &[(A, Policy::Session)]);
    expect(&broker, &[Some(PASSWORD)], vec![yes(&[0], Scope::Session)]);
    let request = asks("server", &[A]);
    assert!(broker.known(&request).is_none());
    broker.decide(std::slice::from_ref(&request));
    assert_eq!(
        words(&broker.known(&request).unwrap()),
        ["value of secret://svc/a"]
    );
    // Another command of the same session is another question.
    assert!(broker.known(&asks("other", &[A])).is_none());
    wait(HOUR * 7);
    assert!(broker.known(&request).is_some());
    wait(HOUR);
    assert!(broker.known(&request).is_none());
}

#[test]
fn once_and_one_hour() {
    let broker = broker("broker-scope", &[(A, Policy::Session)]);
    expect(
        &broker,
        &[Some(PASSWORD)],
        vec![yes(&[0], Scope::Once), yes(&[0], Scope::Hour)],
    );
    let request = asks("server", &[A]);
    for left in [false, true] {
        assert_eq!(
            words(&broker.decide(std::slice::from_ref(&request))[0]),
            ["value of secret://svc/a"]
        );
        assert_eq!(broker.known(&request).is_some(), left);
    }
    wait(HOUR);
    assert!(broker.known(&request).is_none());
}

#[test]
fn each_is_asked_every_time_whatever_the_window_says() {
    let broker = broker("broker-each", &[(A, Policy::Each)]);
    expect(
        &broker,
        &[Some(PASSWORD)],
        vec![yes(&[0], Scope::Session), yes(&[0], Scope::Session)],
    );
    let request = asks("server", &[A]);
    for _ in 0..2 {
        broker.decide(std::slice::from_ref(&request));
        assert!(broker.known(&request).is_none());
    }
    assert_eq!(hold(&broker.prompter.questions).len(), 2);
}

#[test]
fn the_strictest_policy_also_wants_the_password() {
    let broker = broker(
        "broker-strict",
        &[(A, Policy::EachPassword), (B, Policy::Session)],
    );
    let both = || yes(&[0, 1], Scope::Session);
    expect(
        &broker,
        &[Some(PASSWORD), Some("wrong"), Some(PASSWORD)],
        vec![both(), yes(&[0], Scope::Session)],
    );
    let request = asks("server", &[A, B]);
    let answers = broker.decide(std::slice::from_ref(&request));
    assert_eq!(words(&answers[0]), ["denied", "value of secret://svc/b"]);
    wait(super::super::grants::COOLDOWN);
    let answers = broker.decide(std::slice::from_ref(&request));
    assert_eq!(
        words(&answers[0]),
        ["value of secret://svc/a", "value of secret://svc/b"]
    );
}

#[test]
fn a_project_is_asked_once_for_good() {
    let broker = broker("broker-project", &[(A, Policy::Project)]);
    expect(
        &broker,
        &[Some(PASSWORD), Some(PASSWORD)],
        vec![yes(&[0], Scope::Session)],
    );
    let request = asks("server", &[A]);
    broker.decide(std::slice::from_ref(&request));
    broker.close();
    wait(HOUR * 24);
    // The safe must be open again; then no window.
    assert!(broker.known(&request).is_none());
    assert_eq!(
        words(&broker.decide(std::slice::from_ref(&request))[0]),
        ["value of secret://svc/a"]
    );
    let mut elsewhere = request;
    elsewhere.peer.purpose.folder = "/elsewhere".into();
    assert!(broker.known(&elsewhere).is_none());
}

/// The security review of 0.3: whoever starts `azukari get` chooses its own command line,
/// so what was approved for good for a command azukari starts is not for them.
#[test]
fn a_printed_value_is_never_approved_for_good() {
    let broker = broker("broker-printed", &[(A, Policy::Project)]);
    expect(
        &broker,
        &[Some(PASSWORD)],
        vec![yes(&[0], Scope::Session), yes(&[0], Scope::Session), None],
    );
    let started = asks("server", &[A]);
    broker.decide(std::slice::from_ref(&started));
    let mut printed = started.clone();
    printed.peer.purpose.handed = false;
    assert!(broker.known(&printed).is_none());
    broker.decide(std::slice::from_ref(&printed));
    assert!(broker.known(&printed).is_some());
    // Another session asks again, unlike the command azukari starts.
    let mut later = printed;
    later.peer.session.pid += 1;
    assert_eq!(
        words(&broker.decide(std::slice::from_ref(&later))[0]),
        ["denied"]
    );
    let mut again = started;
    again.peer.session.pid += 1;
    assert!(broker.known(&again).is_some());
}

#[test]
fn a_no_is_not_asked_again_at_once() {
    let broker = broker("broker-no", &[(A, Policy::Session)]);
    expect(&broker, &[Some(PASSWORD)], vec![None, None]);
    let request = asks("server", &[A]);
    assert_eq!(
        words(&broker.decide(std::slice::from_ref(&request))[0]),
        ["denied"]
    );
    assert_eq!(words(&broker.known(&request).unwrap()), ["denied"]);
    wait(super::super::grants::COOLDOWN);
    assert!(broker.known(&request).is_none());
}

#[test]
fn three_wrong_passwords_or_a_cancel_release_nothing() {
    let broker = broker("broker-password", &[(A, Policy::Session)]);
    expect(&broker, &[Some("x"), Some("y"), Some("z"), None], vec![]);
    let request = asks("server", &[A]);
    assert_eq!(
        words(&broker.decide(std::slice::from_ref(&request))[0]),
        ["denied"]
    );
    let asked: Vec<_> = hold(&broker.prompter.asked_passwords).clone();
    assert_eq!(
        asked,
        [None, Some(2), Some(1)].map(|wrong| PasswordFor::Open { wrong })
    );
    assert_eq!(broker.open(), Ok(false));
    assert!(!broker.status().open);
}

#[test]
fn an_answer_to_a_window_older_than_a_lock_is_void() {
    struct LocksMeanwhile(std::sync::OnceLock<std::sync::Weak<Broker<Self>>>);
    impl Prompter for LocksMeanwhile {
        fn password(&self, _: &PasswordFor) -> Result<Option<Zeroizing<String>>, String> {
            Ok(Some(Zeroizing::new(PASSWORD.to_owned())))
        }
        fn approve(&self, _: &Question) -> Result<Option<Decision>, String> {
            let broker = self.0.get().and_then(std::sync::Weak::upgrade).unwrap();
            broker.close();
            broker.state().safe = Some((
                Safe::open(&broker.path, PASSWORD).unwrap(),
                clock() + SAFE_LASTS,
            ));
            Ok(yes(&[0], Scope::Session))
        }
    }
    let path = broker("broker-lock", &[(A, Policy::Session)]).path;
    let broker = std::sync::Arc::new(Broker::new(
        path,
        LocksMeanwhile(std::sync::OnceLock::new()),
        clock,
    ));
    let _ = broker.prompter.0.set(std::sync::Arc::downgrade(&broker));
    let request = asks("server", &[A]);
    assert_eq!(
        words(&broker.decide(std::slice::from_ref(&request))[0]),
        ["denied"]
    );
    assert_eq!(broker.status().active, []);
}

#[test]
fn absent_and_reserved_names_open_no_window() {
    let broker = broker("broker-absent", &[]);
    expect(&broker, &[Some(PASSWORD)], vec![]);
    let request = asks("server", &[A, "secret://azukari/approved-projects"]);
    assert_eq!(
        words(&broker.decide(std::slice::from_ref(&request))[0]),
        ["absent", "denied"]
    );
    assert_eq!(*hold(&broker.prompter.questions), []);
}

#[test]
fn a_window_that_cannot_open_is_a_failure_and_not_a_no() {
    let broker = broker("broker-noscreen", &[(A, Policy::Session)]);
    expect(&broker, &[Some(PASSWORD)], vec![]);
    let request = asks("server", &[A]);
    assert_eq!(
        words(&broker.decide(std::slice::from_ref(&request))[0]),
        ["failed"]
    );
    // Nobody said no, so it is asked again.
    assert!(broker.known(&request).is_none());
}

#[test]
fn positions_the_window_was_never_given_are_ignored() {
    let broker = broker("broker-positions", &[(A, Policy::Session)]);
    expect(&broker, &[Some(PASSWORD)], vec![yes(&[7], Scope::Session)]);
    let request = asks("server", &[A]);
    assert_eq!(
        words(&broker.decide(std::slice::from_ref(&request))[0]),
        ["denied"]
    );
}

#[test]
fn storing_adds_and_only_the_window_replaces() {
    let broker = broker("broker-store", &[(A, Policy::Session)]);
    expect(&broker, &[Some(PASSWORD), Some("typed")], vec![]);
    let me = here("import");
    let given = || Some(Zeroizing::new("new".to_owned()));
    assert!(
        broker
            .store(&me, &reference(A), given(), None, false)
            .is_err()
    );
    assert!(
        broker
            .store(&me, &reference(A), given(), None, true)
            .is_err()
    );
    assert_eq!(
        broker.store(&me, &reference(B), given(), None, false),
        Ok(true)
    );
    assert_eq!(broker.store(&me, &reference(A), None, None, true), Ok(true));
    // Whoever stored a value may read it back to check it.
    let back = Request {
        peer: me,
        references: vec![reference(B), reference(A)],
    };
    assert_eq!(words(&broker.known(&back).unwrap()), ["new", "typed"]);
    let own = reference("secret://azukari/x");
    assert!(
        broker
            .store(&back.peer, &own, given(), None, false)
            .is_err()
    );
}

#[test]
fn presence_is_told_without_opening_or_asking() {
    let broker = broker("broker-present", &[(A, Policy::Each)]);
    let both = [reference(A), reference(B)];
    assert!(matches!(broker.present(&both)[0], Err(Answer::Closed)));
    expect(&broker, &[Some(PASSWORD)], vec![]);
    assert_eq!(broker.open(), Ok(true));
    let answers = broker.present(&both);
    assert!(matches!(answers[..], [Ok(true), Ok(false)]));
}
