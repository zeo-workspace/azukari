use super::*;

fn talk(output: &str) -> Assuan<Vec<u8>, &[u8]> {
    Assuan {
        input: Vec::new(),
        output: output.as_bytes(),
    }
}

#[test]
fn a_password_is_unescaped_and_a_refusal_carries_its_code() {
    let mut good = talk("S PIN_REPEATED\nD 100%25 a%0Ab ção\nOK\n");
    let value = good.say("GETPIN").ok().flatten().unwrap();
    assert_eq!(value.as_str(), "100% a\nb ção");
    assert_eq!(good.input, b"GETPIN\n");

    let refused = talk("ERR 83886179 Operation cancelled <Pinentry>\n").answer();
    let Err(Talk::Refused(code)) = refused else {
        panic!("not refused");
    };
    assert_eq!(code & 0xffff, 99);
    assert!(matches!(talk("D half").answer(), Err(Talk::Broken(_))));
    assert!(talk("OK Pleased to meet you\n").answer().is_ok());
}

#[test]
fn text_for_pinentry_stays_on_its_line() {
    assert_eq!(escape("a%b\nGETPIN\r"), "a%25b%0AGETPIN%0D");
}

#[test]
fn a_row_says_what_the_command_line_does_not() {
    let item = Item {
        reference: "secret://figma/key".into(),
        command: "/usr/bin/npx figma\nsecret://other".into(),
        policy: Policy::Each,
        unpinned: Some("figma".into()),
        loaders: vec!["NODE_OPTIONS".into()],
    };
    let row = row(&item);
    assert_eq!(row["name"], "figma/key");
    assert_eq!(row["note"], "Asked every time");
    let warning = row["warning"].as_str().unwrap();
    assert!(
        warning.contains("figma has no exact version") && warning.contains("NODE_OPTIONS can make")
    );
    assert!(!row["command"].as_str().unwrap().contains('\n'));
}

/// The window's text and this file must agree on the names they exchange.
#[test]
fn the_window_reads_and_writes_the_fields_used_here() {
    for name in [
        "request.nonce",
        "request.seconds",
        "request.program",
        "request.folder",
        "request.items",
        "modelData.name",
        "modelData.command",
        "modelData.note",
        "modelData.warning",
        "release: release",
        "lasts: lasts.choice",
        "\"session\"",
        "\"once\"",
        "\"hour\"",
    ] {
        assert!(WINDOW.contains(name), "{name}");
    }
}

fn question() -> Question {
    Question {
        program: "zeo".into(),
        folder: "/work/ç\u{2028}\"+evil()+\"".into(),
        items: Vec::new(),
    }
}

#[test]
fn the_request_is_data_inside_the_window() {
    assert_eq!(WINDOW.matches(REQUEST).count(), 1);
    let text = window_text(&json!({"folder": question().folder})).unwrap();
    assert!(
        text.contains(r#"request: ({"folder":"/work/\u00e7\u2028\"+evil()+\""})"#),
        "{text}"
    );
}

/// The security review of 0.3: a file in the operator's folders answered for them, and any
/// process could write an answer, or read a password, through `/proc/<pid>/fd`.
#[test]
fn a_window_sees_no_folder_of_the_operator_and_talks_over_sockets() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::test_util::temp_dir("window");
    let program = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::write(
            &path,
            format!("#!/bin/sh\nWAS=$PATH PATH=/usr/bin:/bin\n{text}"),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    };
    let window = program(
        "qml",
        r#"case "$1 $2 $WAS $HOME $XDG_CONFIG_HOME $XDG_DATA_HOME $(readlink /proc/$$/fd/2)" in
"-c default /nonexistent /nonexistent /nonexistent /nonexistent socket:"*) ;; *) exit 1 ;; esac
[ $# = 3 ] || exit 1
word=$(grep -o 'azukari-[0-9a-f]*:' "$3")
echo "qml: $word{\"release\":[0],\"lasts\":\"hour\"}" >&2
sleep 5
"#,
    );
    let decision = ask_approval(&window, &question()).unwrap().unwrap();
    assert_eq!((decision.released, decision.scope), (vec![0], Scope::Hour));

    let pinentry = program(
        "pinentry",
        r#"case "$HOME $(readlink /proc/$$/fd/0) $(readlink /proc/$$/fd/1)" in
"/nonexistent socket:"*" socket:"*) ;; *) exit 1 ;; esac
echo OK
while read -r line; do [ "$line" = GETPIN ] && echo "D typed"; echo OK; done
"#,
    );
    let typed = ask_password(&pinentry, &PasswordFor::Open { wrong: None }).unwrap();
    assert_eq!(typed.unwrap().as_str(), "typed");
}
