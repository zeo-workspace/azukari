use super::super::peer::Process;
use super::super::window::AskingFolder;
use super::*;
use crate::secret::Difference;

/// The operator should know what a password is about to open.
#[test]
fn the_password_window_says_what_it_is_for() {
    let text = |what: &PasswordFor| password(what, English).text;
    let shown = text(&PasswordFor::Open {
        wrong: None,
        folders: vec!["/work/site".into()],
        names: vec!["Cloudflare DNS".into(), "Figma\u{1b}[0m".into()],
        new_projects: Vec::new(),
        attaches: None,
    });
    assert_eq!(
        shown,
        "Password of azukari's safe.\nFor: Cloudflare DNS, Figma\\u{1b}[0m\nIn: /work/site"
    );
    let shown = text(&PasswordFor::Open {
        wrong: Some(2),
        folders: Vec::new(),
        names: Vec::new(),
        new_projects: Vec::new(),
        attaches: None,
    });
    assert_eq!(shown, "Wrong password. Tries left: 2.");
    let attach = text(&PasswordFor::Attach {
        program: "zeo\u{202e}".into(),
        wrong: Some(1),
    });
    assert!(attach.starts_with("Wrong password. Tries left: 1.\n"));
    let open = text(&PasswordFor::Open {
        wrong: Some(1),
        folders: Vec::new(),
        names: Vec::new(),
        new_projects: Vec::new(),
        attaches: Some("zeo\u{202e}".into()),
    });
    assert_eq!(attach, open, "one says what it allows as the other does");
    assert!(attach.contains("zeo\\u{202e} itself asks"), "{attach}");
}

/// Nine folders in one line made a window as wide as the screen, with the last ones cut.
#[test]
fn many_folders_and_names_take_a_line_each_or_fill_it() {
    let shown = password(
        &PasswordFor::Open {
            wrong: None,
            folders: ["/work/a", "/work/b", "/work/c"].map(Into::into).to_vec(),
            names: (0..12).map(|at| format!("SECRET_KEY_{at}")).collect(),
            new_projects: Vec::new(),
            attaches: None,
        },
        English,
    )
    .text;
    let lines: Vec<&str> = shown.lines().collect();
    assert_eq!(lines.len(), 7, "{shown}");
    assert!(lines.iter().all(|line| line.len() < 85), "{shown}");
    assert!(lines[2].starts_with("    SECRET_KEY_"), "{shown}");
    assert_eq!(lines[4..], ["In: /work/a,", "    /work/b,", "    /work/c"]);
}

/// A sentence that was left in English is easy to miss: nothing else fails for it.
#[test]
fn no_sentence_is_the_same_in_both_languages() {
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut both = |say: &dyn Fn(Language) -> String| pairs.push((say(English), say(Portuguese)));
    for key in fixed(English).as_object().unwrap().keys() {
        both(&|language| fixed(language)[key].as_str().unwrap().to_owned());
    }
    let item = || Item {
        id: crate::test_util::id("k7m2q9x4"),
        title: "KEY".into(),
        variable: "KEY".into(),
        about: String::new(),
        place: String::new(),
        shared: false,
        command: "tool".into(),
        jailed: None,
        starts_without: None,
        policy: Policy::Session,
        warnings: Vec::new(),
    };
    let folder = |items: &[usize]| AskingFolder {
        folder: "/work".into(),
        items: items.to_vec(),
    };
    for (count, folders) in [(1, vec![]), (2, vec![folder(&[0]), folder(&[0, 1])])] {
        let question = Question {
            session: Process { pid: 1, started: 1 },
            program: "zeo".into(),
            folder: "/work".into(),
            items: (0..count).map(|_| item()).collect(),
            folders,
        };
        both(&|language| asks("zeo", &question, language));
        if count == 2 {
            both(&|language| only_in(&question, 1, language));
        }
    }
    both(&|language| asked_by("zeo", language));
    for policy in [Policy::Project, Policy::Each, Policy::EachPassword] {
        both(&|language| note(policy, 1, language).to_owned());
        both(&|language| note(policy, 2, language).to_owned());
    }
    for (hosts, options) in [(vec![], 1), (vec!["a.example".to_owned()], 2)] {
        let jailed = Jailed {
            runs: "claude".into(),
            jail: "/usr/bin/kekkai".into(),
            hosts,
            options: vec!["--exec".into(); options],
        };
        both(&|language| jail(&jailed, language));
        both(&|language| super::options(&jailed, language));
    }
    let list = || vec!["a".to_owned()];
    for why in [
        Why::OtherFolder { place: "a".into() },
        Why::OtherHosts {
            hosts: list(),
            own: list(),
        },
        Why::NoVersion {
            package: "a".into(),
        },
        Why::OtherCode { variables: list() },
    ] {
        both(&|language| warning(&why, language));
    }
    let open = |wrong, attaches| PasswordFor::Open {
        wrong,
        folders: Vec::new(),
        names: list(),
        new_projects: vec!["/work".into()],
        attaches,
    };
    for what in [
        PasswordFor::Create,
        open(None, None),
        open(Some(1), Some("zeo".into())),
        PasswordFor::Release { names: list() },
        PasswordFor::Attach {
            program: "zeo".into(),
            wrong: None,
        },
        PasswordFor::NewValue { name: "a".into() },
    ] {
        both(&|language| password(&what, language).title.to_owned());
        both(&|language| password(&what, language).prompt.to_owned());
        for line in 0..password(&what, English).text.lines().count() {
            both(&|language| {
                let text = password(&what, language).text;
                text.lines().nth(line).unwrap().to_owned()
            });
        }
    }
    for (english, portuguese) in pairs {
        assert_ne!(english, portuguese);
    }
}

#[test]
fn a_change_is_said_in_both_languages() {
    let field = |field, old: &str, new: &str| Difference {
        field,
        old: old.into(),
        new: new.into(),
    };
    let edits = Edits {
        name: "Loja".into(),
        fields: vec![
            field(Field::Policy, "each", "project"),
            field(Field::Hosts, "", "api.example.com"),
            field(Field::Expires, "2027-01-31", ""),
            field(Field::Safe, "loja", "All projects"),
        ],
    };
    let said = edit(&edits, English);
    assert_eq!(
        (said.title.as_str(), said.action.as_str()),
        ("Change Loja?", "Change")
    );
    assert_eq!(
        said.lines,
        [
            "Asked for: each → project",
            "Hosts: — → api.example.com",
            "Expires: 2027-01-31 → never",
            "Safe: loja → All projects",
        ]
    );
    let said = edit(&edits, Portuguese);
    assert_eq!(
        (said.title.as_str(), said.action.as_str()),
        ("Mudar Loja?", "Mudar")
    );
    assert_eq!(
        said.lines,
        [
            "Perguntado: todas as vezes → uma vez por projeto",
            "Hosts: — → api.example.com",
            "Vence: 2027-01-31 → nunca",
            "Cofre: loja → All projects",
        ]
    );
    let removed = Removed {
        name: "Loja".into(),
        about: "shop".into(),
        reference: "[azukari:SHOP:k7m2q9x4]".into(),
        place: "loja".into(),
        shared: false,
    };
    let said = removal(&removed, Portuguese);
    assert_eq!(
        (said.title.as_str(), said.action.as_str()),
        ("Remover Loja?", "Remover")
    );
    assert_eq!(
        said.lines[..3],
        ["shop", "[azukari:SHOP:k7m2q9x4]", "Cofre: loja"]
    );
}
