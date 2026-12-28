//! One question for what several folders ask for at the same time.

use super::super::grants::COOLDOWN;
use super::super::test_broker::*;
use super::super::window::PasswordFor;
use super::*;
use crate::secret::{Details, Home};

/// The operator, 2026-12-27: nine projects of one Zeo asked nine times for the same keys.
#[test]
fn several_projects_get_one_window_and_an_approval_each() {
    let shared = |name| (Home::Shared, Details::for_variable(name));
    let scene = scene_with("broker-folders", &[shared("A"), shared("B")]);
    scene.passwords(&[Some(PASSWORD)]).decisions(vec![
        yes_in(&[0, 2], &[0, 1], Scope::Session),
        yes(&[0], Scope::Session),
    ]);
    let asks = |folder: &str, at: usize| {
        let mut request = scene.asks(["one", "two"][at], &[at]);
        request.peer.purpose.folder = folder.into();
        request
    };
    let batch: Vec<Request> = ["/w/c", "/w/a", "/w/b"]
        .iter()
        .flat_map(|folder| [asks(folder, 0), asks(folder, 1)])
        .collect();
    let answers = scene.decide_together(batch.clone(), |_| Vec::new());
    let expected = ["value of A", "value of B", "value of A", "value of B"];
    assert_eq!(answers[..4].concat(), expected);
    assert_eq!(answers[4..].concat(), ["denied", "denied"], "b is unticked");

    let question = &scene.questions()[0];
    assert_eq!(question.items.len(), 2);
    let folders: Vec<&str> = question.folders.iter().map(|f| f.folder.as_str()).collect();
    assert_eq!(folders, ["/w/a", "/w/b", "/w/c"]);
    // It opens what each of them is in, with one password.
    let PasswordFor::Open { folders, .. } = &scene.asked_passwords()[0] else {
        panic!("another password");
    };
    assert_eq!(folders.len(), 3);

    // What is remembered is for that folder only.
    assert_eq!(scene.known(&batch[0]).unwrap(), ["value of A"]);
    assert_eq!(scene.known(&batch[4]).unwrap(), ["denied"]);
    wait(COOLDOWN);
    assert!(scene.known(&batch[4]).is_none());
    assert_eq!(scene.decide(&batch[4]), ["value of A"]);
    assert_eq!(scene.questions()[1].folders, [], "one folder, as ever");
    assert_eq!(scene.questions()[1].folder, "/w/b");
}

#[test]
fn a_strict_secret_of_several_projects_takes_one_password() {
    let details = Details {
        policy: Policy::EachPassword,
        ..Details::for_variable("KEY")
    };
    let scene = scene_with("broker-folders-strict", &[(Home::Shared, details)]);
    scene
        .passwords(&[Some(PASSWORD), Some(PASSWORD)])
        .decisions(vec![yes_in(&[0, 1], &[0], Scope::Session)]);
    let batch = ["/a", "/b"].map(|folder| {
        let mut request = scene.asks("server", &[0]);
        request.peer.purpose.folder = folder.into();
        request
    });
    let answers = scene.decide_together(batch.to_vec(), |_| Vec::new());
    assert_eq!(answers.concat(), ["value of KEY", "value of KEY"]);
    let names = vec!["KEY".to_owned()];
    assert_eq!(scene.asked_passwords()[1], PasswordFor::Release { names });
}

#[test]
fn a_yes_for_several_projects_is_kept_for_each_and_for_no_other() {
    let details = |home, name| {
        let policy = Policy::Project;
        let details = Details {
            policy,
            ..Details::for_variable(name)
        };
        (home, details)
    };
    // In two compartments: each is written on its own.
    let secrets = [
        details(Home::Shared, "A"),
        details(project("/w/a"), "B"),
        details(Home::Shared, "C"),
    ];
    let scene = scene_with("broker-folders-project", &secrets);
    let password = Some(PASSWORD);
    scene
        .passwords(&[password, password, password])
        .decisions(vec![yes_in(&[0, 2], &[0, 1, 2], Scope::Session)]);
    let asks = |folder: &str, at: &[usize]| {
        let mut request = scene.asks("server", at);
        request.peer.purpose.folder = folder.into();
        request
    };
    let batch = vec![
        asks("/w/a", &[0, 1, 2]),
        asks("/w/b", &[0, 2]),
        asks("/w/c", &[0, 2]),
    ];
    let answers = scene.decide_together(batch.clone(), |_| Vec::new());
    assert_eq!(answers[0], ["value of A", "value of B", "value of C"]);
    assert_eq!(answers[1], ["denied", "denied"]);
    assert_eq!(answers[2], ["value of A", "value of C"]);

    // Another session, another day, and the safe closed in between: no window for the two.
    scene.broker.close();
    wait(HOUR * 24);
    for (request, answers) in [&batch[0], &batch[2]]
        .into_iter()
        .zip([&answers[0], &answers[2]])
    {
        let mut later = request.clone();
        later.peer.session.pid += 1;
        assert_eq!(&scene.decide(&later), answers);
    }
    assert_eq!(scene.questions().len(), 1);
    assert!(scene.known(&batch[1]).is_none());
}
