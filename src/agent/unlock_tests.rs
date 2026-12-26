use super::super::peer::started_for_tests;
use super::super::test_broker::*;
use super::*;
use crate::agent::window::Scope;
use crate::secret::Policy;

#[test]
fn proving_the_password_opens_what_is_around() {
    let scene = scene("unlock-prove", &[("A", Policy::Session)]);
    let me = here("azukari tui");
    assert_eq!(scene.broker.prove(&me, "wrong"), Ok(false));
    assert!(!scene.broker.status().open);
    assert_eq!(scene.broker.prove(&me, PASSWORD), Ok(true));
    assert!(scene.broker.status().open);
    // Nobody was asked: it was typed in the terminal. The project is open for a command.
    scene.decisions(vec![yes(&[0], Scope::Session)]);
    assert_eq!(scene.decide(&scene.asks("server", &[0])), ["value of A"]);
    assert_eq!(scene.asked_passwords(), []);
}

#[test]
#[expect(clippy::disallowed_methods, reason = "a child to look at")]
fn only_the_application_itself_can_attach() {
    // As a program it runs would be: not started by the session's own process.
    let mut peer = here("azukari attach");
    let attach = Broker::<ScriptedPrompter>::attach;
    let refused = attach(&peer).unwrap_err();
    assert!(refused.contains("only the application itself"), "{refused}");

    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let pid = i32::try_from(child.id()).unwrap();
    peer.process = Process {
        pid,
        started: started_for_tests(pid),
    };
    let answer = attach(&peer);
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(answer, Ok(true));
}

fn attach(wrong: Option<u8>) -> PasswordFor {
    PasswordFor::Attach {
        program: "zeo".to_owned(),
        wrong,
    }
}

#[test]
fn the_password_that_opens_the_safe_lets_the_application_ask_too() {
    let scene = scene("unlock-one-password", &[("A", Policy::Session)]);
    scene.application_waits();
    scene.passwords(&[Some("wrong"), Some(PASSWORD)]);
    scene.decisions(vec![yes(&[0], Scope::Session)]);
    assert_eq!(scene.decide(&scene.asks("server", &[0])), ["value of A"]);
    let asked = scene.asked_passwords();
    assert_eq!(asked.len(), 2, "{asked:?}");
    for one in asked {
        let PasswordFor::Open { attaches, .. } = one else {
            panic!("{one:?}");
        };
        assert_eq!(attaches.as_deref(), Some("zeo"), "it says so");
    }
    assert_eq!(scene.admitted(), [true]);
}

#[test]
fn the_first_question_asks_for_the_password_that_lets_the_application_ask() {
    let scene = scene(
        "unlock-first",
        &[("A", Policy::Session), ("B", Policy::Session)],
    );
    scene.broker.prove(&here("azukari tui"), PASSWORD).unwrap();
    scene.decisions(vec![yes(&[0], Scope::Session), yes(&[0], Scope::Session)]);
    assert_eq!(scene.decide(&scene.asks("server", &[0])), ["value of A"]);

    // What is answered already asks nothing, so it needs no password either.
    scene.application_waits();
    assert_eq!(scene.decide(&scene.asks("server", &[0])), ["value of A"]);
    assert_eq!(scene.asked_passwords(), []);

    scene.passwords(&[Some("wrong"), Some(PASSWORD)]);
    assert_eq!(scene.decide(&scene.asks("server", &[1])), ["value of B"]);
    assert_eq!(scene.asked_passwords(), [attach(None), attach(Some(2))]);
    assert_eq!(scene.admitted(), [true]);
}

#[test]
fn without_the_password_a_window_asks_and_the_application_is_done() {
    let scene = scene("unlock-dismiss", &[("A", Policy::Each)]);
    scene.broker.prove(&here("azukari tui"), PASSWORD).unwrap();
    scene.application_waits();
    scene.passwords(&[None]);
    scene.decisions(vec![yes(&[0], Scope::Once), yes(&[0], Scope::Once)]);
    for _ in 0..2 {
        assert_eq!(scene.decide(&scene.asks("server", &[0])), ["value of A"]);
    }
    assert_eq!(scene.asked_passwords(), [attach(None)], "asked once");
    assert_eq!(scene.admitted(), [false]);

    // Somebody who does not know the password lets nobody in.
    scene.application_waits();
    scene.passwords(&[Some("a"), Some("b"), Some("c")]);
    scene.confirmations(&[false]);
    let me = here("azukari rm");
    assert_eq!(scene.broker.remove(&me, &scene.ids[0]), Ok(false));
    assert_eq!(scene.admitted(), [false, false]);
    assert_eq!(scene.changes().len(), 1, "the change is still asked about");
}

#[test]
fn a_safe_made_from_the_terminal_asks_nobody() {
    let scene = scene("unlock-create", &[]);
    let me = here("azukari tui");
    let password = |text: &str| Some(Zeroizing::new(text.to_owned()));
    assert!(scene.broker.create(&me, password("x"), Vec::new()).is_err());
    std::fs::remove_dir_all(scene.path.parent().unwrap()).unwrap();
    assert!(scene.broker.create(&me, password(""), Vec::new()).is_err());
    let shop = scene.path.with_file_name("shop");
    std::fs::create_dir_all(&shop).unwrap();
    let homes = vec![Home::Project(shop.clone())];
    assert_eq!(
        scene.broker.create(&me, password("chosen"), homes),
        Ok(true)
    );
    // Its first secret does not ask for the password again.
    let listing = scene.broker.list(&me, true).unwrap().unwrap();
    assert!(
        listing
            .places
            .iter()
            .any(|one| one.open && one.place.folders == [shop.clone()])
    );
    assert_eq!(scene.broker.prove(&me, "chosen"), Ok(true));
    assert_eq!(scene.asked_passwords(), []);
}
