use super::*;
use crate::agent::peer::Process;
use crate::agent::warning::Why;
use crate::secret::Policy;
use crate::test_util::{id, program, temp_dir};

const TEXTS: [&str; 3] = [KIRIGAMI_ASK, KIRIGAMI_CONFIRM, GTK];

fn item() -> Item {
    Item {
        id: id("k7m2q9x4"),
        title: "DNS of example.com".into(),
        variable: "CLOUDFLARE_API_TOKEN".into(),
        about: "cloudflare · example.com".into(),
        place: "site".into(),
        shared: false,
        command: "/usr/bin/npx figma\n[azukari:zzzzzzzz]".into(),
        jailed: None,
        policy: Policy::Each,
        warnings: ["first", "second"]
            .map(|package| {
                Why::NoVersion {
                    package: package.into(),
                }
                .into()
            })
            .into(),
    }
}

fn session() -> Process {
    Process { pid: 1, started: 1 }
}

fn question() -> Question {
    Question {
        session: session(),
        program: "zeo".into(),
        folder: "/work/ç\u{2028}\"+evil()+\"".into(),
        items: vec![item()],
    }
}

fn change() -> Change {
    Change {
        session: session(),
        program: "zeo".into(),
        title: "Remove DNS?".into(),
        lines: vec!["a\nb".into()],
        action: "Remove".to_owned(),
        removes: None,
    }
}

#[test]
fn a_row_says_what_the_command_line_does_not() {
    let row = row(&item());
    assert_eq!(row["name"], "DNS of example.com");
    assert_eq!(
        row["about"],
        "CLOUDFLARE_API_TOKEN · cloudflare · example.com · site"
    );
    assert_eq!(row["note"], "Asked every time");
    let warning = row["warning"].as_str().unwrap();
    assert!(warning.starts_with("first has") && warning.contains(". second has"));
    assert!(!row["command"].as_str().unwrap().contains('\n'));
    // A secret without a name is called by its variable, once.
    let mut unnamed = item();
    unnamed.title.clone_from(&unnamed.variable);
    assert_eq!(
        super::row(&unnamed)["about"],
        "cloudflare · example.com · site"
    );
}

#[test]
fn a_jails_row_says_first_what_runs_inside() {
    let row = |item: &Item| super::row(item);
    assert_eq!(row(&item())["options"], "");
    let mut jailed = item();
    jailed.jailed = Some(Jailed {
        runs: "/usr/bin/agent --x\u{202e}".into(),
        jail: "/usr/bin/kekkai".into(),
        hosts: vec!["api.cloudflare.com".into()],
        options: vec!["--exec".into(), "--map /a\nb".into()],
    });
    let row = row(&jailed);
    assert_eq!(row["command"], "/usr/bin/agent --x\\u{202e}");
    assert_eq!(
        row["jail"],
        "In the jail /usr/bin/kekkai, which keeps the value and sends it to api.cloudflare.com"
    );
    assert_eq!(row["count"], "2 options of the jail");
    assert_eq!(row["options"].as_str().unwrap().lines().count(), 2);
}

/// The windows' texts and this file must agree on the names they exchange.
#[test]
fn the_windows_read_and_write_the_fields_used_here() {
    let both = ["request.nonce", "request.seconds", "request.program"];
    let ask = [
        "request.folder",
        "request.items",
        "\"session\"",
        "\"once\"",
        "\"hour\"",
        "release: release",
        "lasts: lasts.choice",
        "modelData.name",
        "modelData.about",
        "modelData.command",
        "modelData.jail",
        "modelData.count",
        "modelData.options",
        "modelData.note",
        "modelData.warning",
    ];
    let confirm = [
        "request.title",
        "request.lines",
        "request.action",
        "yes: yes",
    ];
    let gtk = [
        "request.folder",
        "request.items",
        "request.title",
        "request.lines",
        "request.action",
        "'session'",
        "'once'",
        "'hour'",
        "release: ",
        "lasts: lasts",
        "yes: true",
        "item.name",
        "item.about",
        "item.command",
        "item.jail",
        "item.count",
        "item.options",
        "item.note",
        "item.warning",
    ];
    for (text, own) in TEXTS.iter().zip([&ask[..], &confirm[..], &gtk[..]]) {
        for name in both.iter().chain(own) {
            assert!(text.contains(name), "{name}");
        }
    }
}

#[test]
fn the_request_is_data_inside_the_window() {
    for window in TEXTS {
        assert_eq!(window.matches(REQUEST).count(), 1);
        let text = window_text(window, &json!({"folder": question().folder})).unwrap();
        assert!(
            text.contains(r#"({"folder":"/work/\u00e7\u2028\"+evil()+\""})"#),
            "{text}"
        );
    }
}

/// The security review of 0.3: a file in the operator's folders answered for them, and any
/// process could write an answer through `/proc/<pid>/fd`.
#[test]
fn a_window_sees_no_folder_of_the_operator_and_talks_over_sockets() {
    let dir = temp_dir("window");
    let check = r#"case "$1 $WAS $HOME $XDG_CONFIG_HOME $XDG_DATA_HOME $(readlink /proc/$$/fd/2)" in
"FIRST /nonexistent /nonexistent /nonexistent /nonexistent socket:"*) ;; *) exit 1 ;; esac
for last; do :; done
word=$(grep -o 'azukari-[0-9a-f]*:' "$last")
"#;
    for (toolkit, first) in [(Toolkit::Kirigami, "-c"), (Toolkit::Gtk, "-m")] {
        let check = check.replace("FIRST", first);
        let window = program(
            &dir,
            "ask",
            &format!(
                "{check}echo \"qml: $word{{\\\"release\\\":[0],\\\"lasts\\\":\\\"hour\\\"}}\" >&2\nsleep 5\n"
            ),
        );
        let decision = ask_approval(toolkit, &window, &question())
            .unwrap()
            .unwrap();
        assert_eq!((decision.released, decision.scope), (vec![0], Scope::Hour));

        let window = program(
            &dir,
            "confirm",
            &format!("{check}echo \"$word{{\\\"yes\\\":true}}\" >&2\n"),
        );
        assert_eq!(ask_change(toolkit, &window, &change()), Ok(true));
    }
}

#[test]
fn a_window_that_ends_or_babbles_approves_nothing() {
    let dir = temp_dir("window-ends");
    let gone = program(&dir, "gone", "echo 'no display' >&2\n");
    let error = ask_approval(Toolkit::Gtk, &gone, &question()).unwrap_err();
    assert!(error.contains("no display"), "{error}");
    let babble = program(
        &dir,
        "babble",
        "for last; do :; done\necho \"$(grep -o 'azukari-[0-9a-f]*:' \"$last\")yes\" >&2\n",
    );
    assert!(ask_change(Toolkit::Gtk, &babble, &change()).is_err());
}
