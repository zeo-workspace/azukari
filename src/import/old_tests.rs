use super::*;
use crate::test_util::{program, temp_dir};

fn found(name: &str, text: &str) -> Vec<Move> {
    let (moves, skipped) = find(Path::new(name), text);
    assert_eq!(skipped, [], "{text}");
    moves
}

fn one(name: &str, text: &str) -> Move {
    let mut moves = found(name, text);
    assert_eq!(moves.len(), 1, "{text}");
    moves.remove(0)
}

/// Its new text, with a reference in the place of each.
fn rewritten(name: &str, text: &str) -> String {
    let mut document = super::super::document::Document::new(super::super::document::Kind::Text);
    document.moves = found(name, text);
    let references = vec![Some("[azukari:a0000000]".to_owned()); document.moves.len()];
    document.render(text, &references).unwrap().to_string()
}

#[test]
fn a_reference_is_named_after_what_holds_it() {
    for (text, variable, service, name) in [
        (
            r#"{"FIGMA_API_KEY": "secret://figma/api-key"}"#,
            "FIGMA_API_KEY",
            "figma",
            "figma api-key",
        ),
        (
            "GH_TOKEN=secret://github/pat\n",
            "GH_TOKEN",
            "github",
            "github pat",
        ),
        (
            "export GH_TOKEN='secret://github/pat'\n",
            "GH_TOKEN",
            "github",
            "github pat",
        ),
        ("api_token: secret://cf/dns\n", "api_token", "cf", "cf dns"),
        // Nothing before it names it: the account does, or both parts.
        (
            r#"["get", "secret://zeo-mcp/figma.FIGMA_API_KEY"]"#,
            "FIGMA_API_KEY",
            "figma",
            "",
        ),
        (
            "Bearer secret://github/pat",
            "GITHUB_PAT",
            "github",
            "github pat",
        ),
        ("Bearer secret://1/a-b", "_1_A_B", "1", "1 a-b"),
        // As Zeo stored them.
        (
            r#""DEEPL": "secret://zeo-mcp/deepl.DEEPL""#,
            "DEEPL",
            "deepl",
            "",
        ),
        ("K=secret://github/K", "K", "github", ""),
    ] {
        let details = one("x", text).details;
        assert_eq!(
            (
                details.variable.as_str(),
                details.service.as_str(),
                details.name.as_str()
            ),
            (variable, service, name),
            "{text}"
        );
        assert_eq!(details.check(), Ok(()), "{text}");
    }
}

#[test]
fn spellings_of_one_reference_are_one_secret() {
    for text in ["secret://a%20b/c@d", "SECRET://a%20b/%63@d"] {
        let found = one("x", text);
        assert_eq!(found.details.was.as_deref(), Some("secret://a%20b/c@d"));
        let Origin::Keyring { service, account } = found.origin else {
            panic!("not from the keyring");
        };
        assert_eq!((service.as_str(), account.as_str()), ("a b", "c@d"));
    }
}

#[test]
fn what_is_not_a_whole_reference_is_left_alone() {
    for text in [
        "secret://figma",
        "secret:///x",
        "secret://figma/",
        "secret://a/b/c",
        "secret://a/%zz",
        "secret://a/%00",
        "[azukari:K:a0000000]",
    ] {
        assert!(found("x", text).is_empty(), "{text}");
    }
}

/// The brackets of a reference are a list in YAML and TOML.
#[test]
fn quotes_are_added_where_a_bracket_would_start_a_list() {
    for (name, before, after) in [
        (
            "a.yaml",
            "token: secret://a/b\n",
            "token: \"[azukari:a0000000]\"\n",
        ),
        (
            "a.yml",
            "- secret://a/b # mine",
            "- \"[azukari:a0000000]\" # mine",
        ),
        ("a.yaml", "{t: secret://a/b}", "{t: \"[azukari:a0000000]\"}"),
        ("a.yaml", "t: 'secret://a/b'", "t: '[azukari:a0000000]'"),
        (
            "a.yaml",
            "h: Bearer secret://a/b",
            "h: Bearer [azukari:a0000000]",
        ),
        (
            "a.toml",
            "t = \"secret://a/b\"",
            "t = \"[azukari:a0000000]\"",
        ),
        (
            "a.json",
            "{\"t\":\"secret://a/b\"}",
            "{\"t\":\"[azukari:a0000000]\"}",
        ),
        (".env", "T=secret://a/b", "T=[azukari:a0000000]"),
    ] {
        assert_eq!(rewritten(name, before), after);
    }
    let (moves, skipped) = find(Path::new("a.yaml"), "t: secret://a/b?x=1\n");
    assert!(moves.is_empty());
    assert_eq!(skipped[0].place, "line 1");
}

fn keyring(name: &str, script: &str) -> Keyring {
    Keyring {
        program: program(&temp_dir(name), "secret-tool", script),
    }
}

#[test]
fn a_value_is_read_with_libsecrets_own_program() {
    let one = keyring(
        "old-one",
        r#"case "$*" in
"lookup service figma account api key") printf 'the value\n' ;;
"search --all service figma account api key") printf '[/org/1]\nsecret = the value\n' ;;
*) exit 1 ;; esac"#,
    );
    assert_eq!(&*one.read("figma", "api key").unwrap(), b"the value\n");
    let error = one.read("figma", "other").unwrap_err();
    assert!(error.contains("not in the keyring"), "{error}");
}

/// azukari 0.3 refused two items with one name, because which one is current is a guess.
#[test]
fn two_items_are_never_guessed_between() {
    let two = keyring(
        "old-two",
        "[ \"$1\" = lookup ] && printf v || printf '[/org/1]\\nsecret = v\\n[/org/2]\\nsecret = w\\n'",
    );
    let error = two.read("a", "b").unwrap_err();
    assert!(error.contains("2 items"), "{error}");
}

#[test]
fn an_empty_answer_and_a_missing_program_are_said() {
    assert!(keyring("old-empty", "true").read("a", "b").is_err());
    let none = Keyring {
        program: "/nonexistent/secret-tool".into(),
    };
    assert!(none.read("a", "b").unwrap_err().contains("secret-tool"));
}

#[test]
fn the_command_that_removes_an_item_is_safe_to_paste() {
    assert_eq!(
        removal("it's", "$(x)"),
        r"secret-tool clear service 'it'\''s' account '$(x)'"
    );
}
