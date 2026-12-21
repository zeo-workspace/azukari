use super::*;

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

fn rendered(text: &str, document: &Document) -> String {
    let references: Vec<Reference> = document.moves.iter().map(|m| m.wanted.clone()).collect();
    match document.render(text, &references) {
        Some(text) => text.to_string(),
        None => panic!("the edits do not fit"),
    }
}

#[test]
fn only_the_value_changes_and_the_rest_stays_byte_for_byte() {
    let text = "# token\nGITHUB_TOKEN=xxxxxxxxxxxx  \n\nexport A_KEY='yy yy#yyyy'\r\nCITY=Campinas\nLAST_KEY=\"zzzzzzzzz\"";
    let document = scan(
        text,
        "bentoo",
        &names(&["GITHUB_TOKEN", "A_KEY", "LAST_KEY"]),
    );
    assert!(document.skipped.is_empty(), "{:?}", document.skipped);
    let values: Vec<&[u8]> = document.moves.iter().map(|m| &*m.value).collect();
    assert_eq!(values, [&b"xxxxxxxxxxxx"[..], b"yy yy#yyyy", b"zzzzzzzzz"]);
    assert_eq!(
        rendered(text, &document),
        "# token\nGITHUB_TOKEN=secret://bentoo/GITHUB_TOKEN  \n\nexport A_KEY=secret://bentoo/A_KEY\r\nCITY=Campinas\nLAST_KEY=secret://bentoo/LAST_KEY"
    );
    assert_eq!(document.moves[1].place, "line 4");
}

#[test]
fn without_names_the_rule_chooses() {
    let text = "GITHUB_TOKEN=xxxxxxxxxxxx\nCITY=Campinas\nDONE_KEY=secret://a/b\nUSED_KEY=$OTHER\n";
    let document = scan(text, "app", &[]);
    let found: Vec<&str> = document.moves.iter().map(|m| m.variable.as_str()).collect();
    assert_eq!(found, ["GITHUB_TOKEN"]);
    assert!(document.skipped.is_empty(), "{:?}", document.skipped);
}

#[test]
fn a_named_variable_that_is_already_a_reference_is_left_alone() {
    let document = scan("K=secret://a/b\n", "app", &names(&["K"]));
    assert!(document.moves.is_empty() && document.skipped.is_empty());
}

#[test]
fn an_ambiguous_value_is_reported_never_guessed() {
    for value in [
        "xxxxxxxx#yyyy",
        "'xxxxxxxx'yyyy",
        "\"xxxx\\\"xxxx\"",
        "\"xxxxxxx",
        "xxxxxxxx;yyyy",
        "xxxx$yyyyyyy",
        " xxxxxxxxxxxx",
        " 'xxxxxxxxxxxx'",
    ] {
        let document = scan(&format!("A_KEY={value}\n"), "app", &[]);
        assert!(document.moves.is_empty(), "{value}");
        assert_eq!(document.skipped.len(), 1, "{value}");
        assert_eq!(document.skipped[0].name, "A_KEY");
    }
}

#[test]
fn lines_that_are_not_assignments_are_ignored() {
    let document = scan(
        "#A_KEY=xxxxxxxxxxxx\nA KEY=xxxxxxxxxxxx\n=xxxxxxxxxxxx\nnothing\n",
        "app",
        &[],
    );
    assert!(document.moves.is_empty() && document.skipped.is_empty());
}
