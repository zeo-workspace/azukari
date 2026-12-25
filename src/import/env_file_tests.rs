use super::*;

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

fn rendered(text: &str, document: &Document) -> String {
    let references: Vec<_> = (0..document.moves.len())
        .map(|at| Some(format!("[azukari:a000000{at}]")))
        .collect();
    match document.render(text, &references) {
        Some(text) => text.to_string(),
        None => panic!("the edits do not fit"),
    }
}

fn values(document: &Document) -> Vec<&[u8]> {
    document
        .moves
        .iter()
        .map(|found| match &found.origin {
            Origin::Text(value) => &**value,
            Origin::Keyring { .. } => panic!("not from the text"),
        })
        .collect()
}

fn variables(document: &Document) -> Vec<&str> {
    let names = document.moves.iter();
    names.map(|found| found.details.variable.as_str()).collect()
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
    assert_eq!(
        values(&document),
        [&b"xxxxxxxxxxxx"[..], b"yy yy#yyyy", b"zzzzzzzzz"]
    );
    assert_eq!(
        rendered(text, &document),
        "# token\nGITHUB_TOKEN=[azukari:a0000000]  \n\nexport A_KEY=[azukari:a0000001]\r\nCITY=Campinas\nLAST_KEY=[azukari:a0000002]"
    );
    assert_eq!(document.moves[1].place, "line 4");
    assert_eq!(document.moves[1].details.site, "bentoo");
}

#[test]
fn without_names_the_rule_chooses() {
    let text = "GITHUB_TOKEN=xxxxxxxxxxxx\nCITY=Campinas\nDONE_KEY=[azukari:a0000000]\nOLD_KEY=secret://a/b\nUSED_KEY=$OTHER\n";
    let document = scan(text, "app", &[]);
    assert_eq!(variables(&document), ["GITHUB_TOKEN"]);
    assert!(document.skipped.is_empty(), "{:?}", document.skipped);
}

#[test]
fn a_named_variable_that_is_already_a_reference_is_left_alone() {
    let document = scan("K=[azukari:a0000000]\n", "app", &names(&["K"]));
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
