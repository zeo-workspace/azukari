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
fn an_application_attaches_with_the_password_and_only_by_itself() {
    let scene = scene("unlock-attach", &[]);
    // As a program it runs would be: not started by the session's own process.
    let me = here("azukari attach");
    let refused = scene.broker.attach(&me).unwrap_err();
    assert!(refused.contains("only the application itself"), "{refused}");
    assert_eq!(scene.asked_passwords(), []);

    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let pid = i32::try_from(child.id()).unwrap();
    let mut attached = me;
    attached.process = Process {
        pid,
        started: started_for_tests(pid),
    };
    scene.passwords(&[None, Some("wrong"), Some(PASSWORD)]);
    let answers = [(); 3].map(|()| scene.broker.attach(&attached));
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(answers, [Ok(false), Ok(false), Ok(true)]);
    let program = "zeo-fixture".to_owned();
    assert_eq!(scene.asked_passwords()[0], PasswordFor::Attach { program });
}

#[test]
fn a_safe_made_from_the_terminal_asks_nobody() {
    let scene = scene("unlock-create", &[]);
    let me = here("azukari tui");
    let password = |text: &str| Some(Zeroizing::new(text.to_owned()));
    assert!(scene.broker.create(&me, password("x")).is_err());
    std::fs::remove_dir_all(scene.path.parent().unwrap()).unwrap();
    assert!(scene.broker.create(&me, password("")).is_err());
    assert_eq!(scene.broker.create(&me, password("chosen")), Ok(true));
    assert_eq!(scene.broker.prove(&me, "chosen"), Ok(true));
    assert_eq!(scene.asked_passwords(), []);
}
