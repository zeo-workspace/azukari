use super::super::grants::COOLDOWN;
use super::super::jail;
use super::super::test_broker::*;
use super::super::window::{Change, Decision, PasswordFor};
use super::*;
use crate::secret::{Day, Details, Home};
use zeroize::Zeroizing;

#[test]
fn several_servers_get_one_password_and_one_window() {
    let scene = scene(
        "broker-batch",
        &[("A", Policy::Session), ("B", Policy::Session)],
    );
    scene
        .passwords(&[Some(PASSWORD)])
        .decisions(vec![yes(&[0], Scope::Session)]);
    let batch = vec![scene.asks("npx one", &[0]), scene.asks("two", &[1, 0])];
    // The one left unticked does not start; the others do. A for `two` was a row of its own.
    let answers = scene.decide_together(batch, |_| Vec::new());
    let released = answers.iter().flatten().filter(|a| *a == "value of A");
    assert_eq!(released.count(), 1, "{answers:?}");
    let questions = scene.questions();
    assert_eq!(questions.len(), 1);
    let titles: Vec<_> = questions[0]
        .items
        .iter()
        .map(|i| i.title.as_str())
        .collect();
    assert_eq!(titles, ["A", "A", "B"]);
    let warned = questions[0]
        .items
        .iter()
        .find(|item| item.command.ends_with(" one"));
    assert!(
        warned.unwrap().warnings[0]
            .text
            .starts_with("one has no exact version")
    );
}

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
fn a_restarted_server_opens_no_window() {
    let scene = scene("broker-again", &[("A", Policy::Session)]);
    scene
        .passwords(&[Some(PASSWORD)])
        .decisions(vec![yes(&[0], Scope::Session)]);
    let request = scene.asks("server", &[0]);
    assert!(scene.known(&request).is_none());
    scene.decide(&request);
    assert_eq!(scene.known(&request).unwrap(), ["value of A"]);
    // Another command of the same session is another question.
    assert!(scene.known(&scene.asks("other", &[0])).is_none());
    wait(HOUR * 7);
    assert!(scene.known(&request).is_some());
    wait(HOUR);
    assert!(scene.known(&request).is_none());
}

#[test]
fn once_and_one_hour() {
    let scene = scene("broker-scope", &[("A", Policy::Session)]);
    scene
        .passwords(&[Some(PASSWORD)])
        .decisions(vec![yes(&[0], Scope::Once), yes(&[0], Scope::Hour)]);
    let request = scene.asks("server", &[0]);
    for left in [false, true] {
        assert_eq!(scene.decide(&request), ["value of A"]);
        assert_eq!(scene.known(&request).is_some(), left);
    }
    wait(HOUR);
    assert!(scene.known(&request).is_none());
}

#[test]
fn each_is_asked_every_time_whatever_the_window_says() {
    let scene = scene("broker-each", &[("A", Policy::Each)]);
    scene
        .passwords(&[Some(PASSWORD)])
        .decisions(vec![yes(&[0], Scope::Session), yes(&[0], Scope::Session)]);
    let request = scene.asks("server", &[0]);
    for _ in 0..2 {
        scene.decide(&request);
        assert!(scene.known(&request).is_none());
    }
    assert_eq!(scene.questions().len(), 2);
}

#[test]
fn the_strictest_policy_also_wants_the_password() {
    let scene = scene(
        "broker-strict",
        &[("A", Policy::EachPassword), ("B", Policy::Session)],
    );
    scene
        .passwords(&[Some(PASSWORD), Some("wrong"), Some(PASSWORD)])
        .decisions(vec![
            yes(&[0, 1], Scope::Session),
            yes(&[0], Scope::Session),
        ]);
    let request = scene.asks("server", &[0, 1]);
    assert_eq!(scene.decide(&request), ["denied", "value of B"]);
    wait(COOLDOWN);
    assert_eq!(scene.decide(&request), ["value of A", "value of B"]);
    assert_eq!(
        scene.asked_passwords()[1],
        PasswordFor::Release {
            names: vec!["A".into()]
        }
    );
}

#[test]
fn a_project_is_asked_once_for_good() {
    let scene = scene("broker-project", &[("A", Policy::Project)]);
    scene
        .passwords(&[Some(PASSWORD), Some(PASSWORD)])
        .decisions(vec![yes(&[0], Scope::Session)]);
    let request = scene.asks("server", &[0]);
    scene.decide(&request);
    scene.broker.close();
    wait(HOUR * 24);
    // The safe must be open again; then no window.
    assert!(scene.known(&request).is_none());
    assert_eq!(scene.decide(&request), ["value of A"]);
    let mut elsewhere = request;
    elsewhere.peer.purpose.folder = "/work/inside".into();
    assert!(scene.known(&elsewhere).is_none());
}

/// The security review of 0.3: whoever starts `azukari get` chooses its own command line,
/// so what was approved for good for a command azukari starts is not for them.
#[test]
fn a_printed_value_is_never_approved_for_good() {
    let scene = scene("broker-printed", &[("A", Policy::Project)]);
    scene.passwords(&[Some(PASSWORD)]).decisions(vec![
        yes(&[0], Scope::Session),
        yes(&[0], Scope::Session),
        None,
    ]);
    let started = scene.asks("server", &[0]);
    scene.decide(&started);
    let mut printed = started.clone();
    printed.peer.purpose.handed = false;
    assert!(scene.known(&printed).is_none());
    scene.decide(&printed);
    assert!(scene.known(&printed).is_some());
    // Another session asks again, unlike the command azukari starts.
    let mut later = printed;
    later.peer.session.pid += 1;
    assert_eq!(scene.decide(&later), ["denied"]);
    let mut again = started;
    again.peer.session.pid += 1;
    assert!(scene.known(&again).is_some());
}

#[test]
fn a_no_is_not_asked_again_at_once() {
    let scene = scene("broker-no", &[("A", Policy::Session)]);
    scene
        .passwords(&[Some(PASSWORD)])
        .decisions(vec![None, None]);
    let request = scene.asks("server", &[0]);
    assert_eq!(scene.decide(&request), ["denied"]);
    assert_eq!(scene.known(&request).unwrap(), ["denied"]);
    wait(COOLDOWN);
    assert!(scene.known(&request).is_none());
}

#[test]
fn three_wrong_passwords_or_a_cancel_release_nothing() {
    let scene = scene("broker-password", &[("A", Policy::Session)]);
    scene.passwords(&[Some("x"), Some("y"), Some("z"), None]);
    assert_eq!(scene.decide(&scene.asks("server", &[0])), ["denied"]);
    let open = |wrong| PasswordFor::Open {
        wrong,
        folders: vec!["/work".into()],
        names: Vec::new(),
        new_projects: Vec::new(),
        attaches: None,
    };
    assert_eq!(
        scene.asked_passwords(),
        [open(None), open(Some(2)), open(Some(1))]
    );
    assert_eq!(scene.broker.open(&here("tool")), Ok(false));
    assert!(!scene.broker.status().open);
}

#[test]
fn what_is_asked_while_the_password_is_typed_shares_the_window() {
    let of_project = |folder: &str, name| (project(folder), Details::for_variable(name));
    let secrets = [
        of_project("/work", "A"),
        of_project("/work", "B"),
        of_project("/other", "C"),
    ];
    // The second one also needs a compartment the first password did not open.
    for (late, passwords, value) in [(1, 1, "value of B"), (2, 2, "value of C")] {
        let scene = scene_with(&format!("broker-late-{late}"), &secrets);
        scene
            .passwords(&vec![Some(PASSWORD); passwords])
            .decisions(vec![yes(&[0, 1], Scope::Session)]);
        let answers = scene.decide_together(vec![scene.asks("server", &[0])], |just_opened| {
            assert!(just_opened);
            assert_eq!(scene.asked_passwords().len(), 1, "it is typed already");
            vec![scene.asks("agent", &[late])]
        });
        assert_eq!(answers, [["value of A"], [value]]);
        assert_eq!(scene.questions().len(), 1);
        assert_eq!(scene.asked_passwords().len(), passwords);

        scene.decide_together(vec![scene.asks("server", &[0])], |just_opened| {
            assert!(!just_opened, "nobody waited for a password now");
            Vec::new()
        });
    }
}

#[test]
fn a_password_not_given_answers_what_was_asked_meanwhile_too() {
    let scene = scene(
        "broker-late-no",
        &[("A", Policy::Session), ("B", Policy::Session)],
    );
    scene.passwords(&[None]);
    let late = scene.asks("agent", &[1]);
    let answers = scene.decide_together(vec![scene.asks("server", &[0])], |just_opened| {
        assert!(!just_opened);
        vec![late.clone()]
    });
    assert_eq!(answers, [["denied"], ["denied"]]);
    assert_eq!(scene.asked_passwords().len(), 1);
}

#[test]
fn an_answer_to_a_window_older_than_a_lock_is_void() {
    struct LocksMeanwhile(std::sync::OnceLock<std::sync::Weak<Broker<Self>>>, Id);
    impl Prompter for LocksMeanwhile {
        fn password(
            &self,
            _: Process,
            _: &PasswordFor,
        ) -> Result<Option<Zeroizing<String>>, String> {
            Ok(Some(Zeroizing::new(PASSWORD.to_owned())))
        }
        fn approve(&self, _: &Question) -> Result<Option<Decision>, String> {
            let broker = self.0.get().and_then(std::sync::Weak::upgrade).unwrap();
            broker.close();
            let wanted = Wanted {
                ids: vec![self.1.clone()],
                ..Wanted::default()
            };
            let mut state = broker.state();
            state.vault.unlock(PASSWORD, &wanted, clock()).unwrap();
            Ok(yes(&[0], Scope::Session))
        }
        fn confirm(&self, _: &Change) -> Result<bool, String> {
            Err("not asked".to_owned())
        }
    }
    let scene = scene("broker-lock", &[("A", Policy::Session)]);
    let prompter = LocksMeanwhile(std::sync::OnceLock::new(), scene.ids[0].clone());
    let broker = std::sync::Arc::new(Broker::new(scene.path.clone(), prompter, clock));
    let _ = broker.prompter.0.set(std::sync::Arc::downgrade(&broker));
    let request = scene.asks("server", &[0]);
    assert_eq!(
        words(&broker.decide(vec![request], |_| Vec::new())[0]),
        ["denied"]
    );
    assert_eq!(broker.status().active, []);
}

#[test]
fn an_unknown_id_opens_no_window() {
    let scene = scene("broker-absent", &[]);
    scene.passwords(&[Some(PASSWORD)]);
    let mut request = scene.asks("server", &[]);
    request.references = vec![crate::test_util::reference("[azukari:zzzzzzzz]")];
    assert_eq!(scene.decide(&request), ["absent"]);
    assert_eq!(scene.questions(), []);
}

#[test]
fn a_window_that_cannot_open_is_a_failure_and_not_a_no() {
    let scene = scene("broker-noscreen", &[("A", Policy::Session)]);
    scene.passwords(&[Some(PASSWORD)]);
    let request = scene.asks("server", &[0]);
    assert_eq!(scene.decide(&request), ["failed"]);
    // Nobody said no, so it is asked again.
    assert!(scene.known(&request).is_none());
}

#[test]
fn positions_the_window_was_never_given_are_ignored() {
    let scene = scene("broker-positions", &[("A", Policy::Session)]);
    scene
        .passwords(&[Some(PASSWORD)])
        .decisions(vec![yes(&[7], Scope::Session)]);
    assert_eq!(scene.decide(&scene.asks("server", &[0])), ["denied"]);
}

#[test]
fn presence_is_told_without_opening_or_asking() {
    let scene = scene("broker-present", &[("A", Policy::Each)]);
    let both = [
        scene.reference(0),
        crate::test_util::reference("[azukari:zzzzzzzz]"),
    ];
    assert!(matches!(
        scene.broker.present(&both)[0],
        Err(Answer::Closed)
    ));
    scene.passwords(&[Some(PASSWORD)]);
    let mut elsewhere = here("tool");
    elsewhere.purpose.folder = "/elsewhere".into();
    assert_eq!(scene.broker.open(&elsewhere), Ok(true));
    // The compartment is closed, and the index knows what is in it.
    let answers = scene.broker.present(&both);
    assert!(matches!(answers[..], [Ok(true), Ok(false)]));
}

/// The operator's words about `KWallet`: one password must not open everything.
#[test]
fn another_project_needs_the_password_again() {
    let both = ["/work", "/other"].map(|folder| (project(folder), Details::for_variable("KEY")));
    let scene = scene_with("broker-projects", &both);
    scene
        .passwords(&[Some(PASSWORD), Some(PASSWORD)])
        .decisions(vec![yes(&[0], Scope::Session), yes(&[0], Scope::Session)]);
    assert_eq!(scene.decide(&scene.asks("server", &[0])), ["value of KEY"]);
    let mut other = scene.asks("server", &[1]);
    other.peer.purpose.folder = "/other".into();
    assert!(scene.known(&other).is_none());
    assert_eq!(scene.decide(&other), ["value of KEY"]);
    assert_eq!(
        scene.asked_passwords()[1],
        PasswordFor::Open {
            wrong: None,
            folders: vec!["/other".into()],
            names: vec!["KEY".into()],
            new_projects: Vec::new(),
            attaches: None,
        }
    );
}

/// A reference copied into another project works, and is asked about every time.
#[test]
fn a_secret_of_another_project_is_asked_about_every_time() {
    let scene = scene("broker-foreign", &[("A", Policy::Project)]);
    scene
        .passwords(&[Some(PASSWORD)])
        .decisions(vec![yes(&[0], Scope::Session)]);
    let mut request = scene.asks("server", &[0]);
    request.peer.purpose.folder = "/elsewhere".into();
    assert_eq!(scene.decide(&request), ["value of A"]);
    assert!(scene.known(&request).is_none());
    let item = &scene.questions()[0].items[0];
    assert_eq!(item.policy, Policy::Each);
    assert!(item.warnings[0].text.contains("another folder"), "{item:?}");
}

#[test]
fn a_shared_secret_is_at_home_in_every_project() {
    let scene = scene_with(
        "broker-shared",
        &[(Home::Shared, Details::for_variable("KEY"))],
    );
    scene
        .passwords(&[Some(PASSWORD)])
        .decisions(vec![yes(&[0], Scope::Session)]);
    let request = scene.asks("server", &[0]);
    scene.decide(&request);
    assert!(scene.known(&request).is_some());
    assert_eq!(scene.questions()[0].items[0].warnings, []);
}

/// kekkai puts a value in the requests to one host. Another host than the secret's own is
/// how a value would leave.
#[test]
fn a_host_the_secret_is_not_for_is_asked_about_every_time() {
    let details = Details {
        hosts: vec!["api.cloudflare.com".into()],
        ..Details::for_variable("KEY")
    };
    let scene = scene_with("broker-hosts", &[(project("/work"), details)]);
    scene
        .passwords(&[Some(PASSWORD)])
        .decisions(vec![yes(&[0], Scope::Session), yes(&[0], Scope::Session)]);
    let to = |host: &str| {
        let line = format!("/usr/bin/kekkai --secret KEY={host} -- server");
        let mut request = scene.asks(&line, &[0]);
        let words: Vec<String> = line.split(' ').map(str::to_owned).collect();
        let environ = [format!("KEY={}", scene.reference(0)).into()];
        request.peer.sends = jail::sends(&words, &environ);
        request
    };
    let usual = to("api.cloudflare.com");
    scene.decide(&usual);
    assert!(scene.known(&usual).is_some());
    let strange = to("example.net");
    scene.decide(&strange);
    assert!(scene.known(&strange).is_none());
    let warnings = &scene.questions()[1].items[0].warnings;
    assert!(warnings[0].text.contains("example.net"), "{warnings:?}");
}

/// What Zeo starts: some forty options, and the program after them.
#[test]
fn a_jail_is_asked_about_by_what_runs_inside() {
    let scene = scene_with(
        "broker-jailed",
        &[(project("/work"), Details::for_variable("KEY"))],
    );
    scene.passwords(&[Some(PASSWORD)]).decisions(vec![
        yes(&[0], Scope::Session),
        yes(&[0], Scope::Once),
        yes(&[0], Scope::Once),
        yes(&[0], Scope::Once),
    ]);
    let ask = |line: &str, change: fn(&mut Peer)| {
        let mut request = scene.asks(line, &[0]);
        let environ = [format!("KEY={}", scene.reference(0)).into()];
        let peer = &mut request.peer;
        peer.sends = jail::sends(&peer.command, &environ);
        peer.purpose.identity = jail::identity(&peer.command);
        peer.purpose.program = "/usr/bin/kekkai".into();
        change(peer);
        scene.decide(&request);
        scene.questions().last().unwrap().items[0].clone()
    };
    let as_it_is: fn(&mut Peer) = |_| {};
    let line = "kekkai --map /srv --secret KEY=x.example --egress-log /l/1 -- npx agent";
    let item = ask(line, as_it_is);
    let jailed = item.jailed.as_ref().unwrap();
    assert_eq!(item.runs(), "npx agent");
    assert_eq!(jailed.jail, "/usr/bin/kekkai");
    assert_eq!(jailed.hosts, ["x.example"]);
    let options = ["--map /srv", "--secret KEY=x.example", "--egress-log /l/1"];
    assert_eq!(jailed.options, options);
    assert!(item.command.ends_with(&line[7..]), "{}", item.command);
    // The package inside is looked at too.
    assert!(item.warnings[0].text.contains("agent"), "{item:?}");

    // Whole, when the file is no jail or something else runs it.
    let other: [fn(&mut Peer); 2] = [
        |peer| peer.purpose.program = "/tmp/other".into(),
        |peer| peer.purpose.interpreter = Some("/bin/sh".into()),
    ];
    for change in other {
        assert_eq!(ask("kekkai --exec -- tool", change).jailed, None);
    }
    // The name of the log is the value of `--mask`, and /bin/x would run: another command.
    ask("kekkai --mask --egress-log /bin/x -- agent", as_it_is);
    let asked = scene.questions().len();
    let item = ask("kekkai --mask --egress-log /bin/y -- agent", as_it_is);
    assert_eq!(scene.questions().len(), asked + 1);
    assert_eq!(item.runs(), "/bin/y -- agent");
}

#[test]
fn an_expired_secret_is_not_released() {
    let details = Details {
        expires: Day::parse("2020-01-31"),
        ..Details::for_variable("KEY")
    };
    let scene = scene_with("broker-expired", &[(project("/work"), details)]);
    scene.passwords(&[Some(PASSWORD)]);
    let answers = scene
        .broker
        .decide(vec![scene.asks("server", &[0])], |_| Vec::new());
    let Answer::Failed(why) = &answers[0][0] else {
        panic!("{answers:?}");
    };
    assert!(why.contains("expired on 2020-01-31"), "{why}");
    let listing = scene.broker.list(&here("azukari"), false).unwrap().unwrap();
    assert!(listing.secrets[0].expired, "the list says the same");
    assert_eq!(scene.questions(), []);
}
