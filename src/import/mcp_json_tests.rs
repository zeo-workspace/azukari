use super::*;
use serde_json::{Value, json};

const PRETTY: &str = r#"{
  "numStartups": 1e3,
  "note": "caf\u00e9 {\"env\": 1}",
  "mcpServers": {
    "figma": {
      "type": "stdio",
      "command": "npx",
      "args": [
        "-y",
        "figma-developer-mcp"
      ],
      "env": {
        "FIGMA_API_KEY": "xxxxxxxxxxxx",
        "OUTPUT_DIR": "/home/someone/pictures"
      }
    },
    "remote": { "type": "http", "url": "https://example.com/mcp" }
  },
  "projects": {
    "/home/u/p": {
      "mcpServers": {
        "gh": { "command": "gh-mcp", "env": { "GH_TOKEN": "yyyyyyyyyyyy" } }
      }
    },
    "/home/u/q": { "allowedTools": [] }
  }
}
"#;

fn document(text: &str, only: &[&str]) -> Document {
    let only: Vec<String> = only.iter().map(|name| (*name).to_owned()).collect();
    match scan(text, &only) {
        Ok(document) => document,
        Err(error) => panic!("{error:?}"),
    }
}

fn rendered(text: &str, only: &[&str]) -> String {
    let document = document(text, only);
    let references: Vec<_> = (0..document.moves.len())
        .map(|at| Some(format!("[azukari:a000000{at}]")))
        .collect();
    match document.render(text, &references) {
        Some(text) => text.to_string(),
        None => panic!("the edits do not fit"),
    }
}

fn parsed(text: &str) -> Value {
    match serde_json::from_str(text) {
        Ok(value) => value,
        Err(error) => panic!("{error}\n{text}"),
    }
}

/// The one server `s`, imported.
fn imported(entry: &str) -> Value {
    let text = format!(r#"{{"mcpServers":{{"s":{entry}}}}}"#);
    parsed(&rendered(&text, &[]))["mcpServers"]["s"].clone()
}

fn reasons(entry: &str, only: &[&str]) -> Vec<(String, &'static str)> {
    let document = document(&format!(r#"{{"mcpServers":{{"s":{entry}}}}}"#), only);
    assert!(document.moves.is_empty(), "{entry}");
    assert!(document.wraps.is_empty(), "{entry}");
    document
        .skipped
        .into_iter()
        .map(|s| (s.name, s.reason))
        .collect()
}

#[test]
fn the_file_changes_only_where_a_key_was() {
    let expected = PRETTY
        .replace(
            "\"command\": \"npx\",\n      \"args\": [\n        \"-y\",",
            "\"command\": \"azukari\",\n      \"args\": [\n        \"--env\",\n        \"FIGMA_API_KEY\",\n        \"--\",\n        \"npx\",\n        \"-y\",",
        )
        .replace("\"xxxxxxxxxxxx\"", "\"[azukari:a0000000]\"")
        .replace(
            "\"command\": \"gh-mcp\",",
            "\"command\": \"azukari\", \"args\": [\"--env\", \"GH_TOKEN\", \"--\", \"gh-mcp\"],",
        )
        .replace("\"yyyyyyyyyyyy\"", "\"[azukari:a0000001]\"");
    let text = rendered(PRETTY, &[]);
    assert_eq!(text, expected);
    parsed(&text);
}

#[test]
fn a_project_server_says_which_project() {
    let places: Vec<String> = document(PRETTY, &[])
        .moves
        .iter()
        .map(|m| m.place.clone())
        .collect();
    assert_eq!(places, ["figma", "gh (/home/u/p)"]);
    let projects: Vec<_> = document(PRETTY, &[])
        .moves
        .into_iter()
        .map(|m| m.project)
        .collect();
    assert_eq!(projects, [None, Some("/home/u/p".into())]);
}

#[test]
fn an_imported_file_has_nothing_left_to_import() {
    let text = rendered(PRETTY, &[]);
    let again = document(&text, &[]);
    assert!(again.moves.is_empty() && again.wraps.is_empty() && again.skipped.is_empty());
}

#[test]
fn names_replace_the_rule() {
    let document = document(PRETTY, &["OUTPUT_DIR"]);
    let names = document.moves.iter().map(|m| m.details.variable.as_str());
    assert_eq!(names.collect::<Vec<_>>(), ["OUTPUT_DIR"]);
}

#[test]
fn escaped_values_are_decoded_before_they_are_stored() {
    let text = r#"{"mcpServers":{"s":{"command":"x","env":{"A_KEY":"a\"b\\c\u00e9defgh"}}}}"#;
    let document = document(text, &[]);
    let Origin::Text(value) = &document.moves[0].origin else {
        panic!("not from the text");
    };
    assert_eq!(&**value, "a\"b\\cédefgh".as_bytes());
}

#[test]
fn every_shape_of_args_is_wrapped() {
    let env = r#""env":{"A_KEY":"xxxxxxxxxxxx","B_KEY":"yyyyyyyyyyyy"}"#;
    let options = ["--env", "A_KEY", "--env", "B_KEY", "--", "npx"];
    for (args, rest) in [
        ("", &[][..]),
        (r#""args":[],"#, &[]),
        (r#""args":[ ],"#, &[]),
        (r#""args":["-y","p"],"#, &["-y", "p"]),
        (r#""args":[ "-y" , "p" ],"#, &["-y", "p"]),
    ] {
        let server = imported(&format!(r#"{{"command":"npx",{args}{env}}}"#));
        let expected: Vec<&str> = options.iter().chain(rest).copied().collect();
        assert_eq!(server["command"], "azukari", "{args}");
        assert_eq!(server["args"], json!(expected), "{args}");
    }
}

#[test]
fn an_entry_behind_azukari_gains_only_the_missing_name() {
    let server = imported(
        r#"{"command":"/usr/bin/azukari","args":["--env","A","--","npx"],"env":{"A":"[azukari:x0000000]","B_KEY":"xxxxxxxxxxxx"}}"#,
    );
    assert_eq!(server["command"], "/usr/bin/azukari");
    assert_eq!(
        server["args"],
        json!(["--env", "B_KEY", "--env", "A", "--", "npx"])
    );
    // Named already, and the key pasted over its reference: only the value moves.
    let server = imported(
        r#"{"command":"azukari","args":["--env=B_KEY","npx"],"env":{"B_KEY":"xxxxxxxxxxxx"}}"#,
    );
    assert_eq!(server["args"], json!(["--env=B_KEY", "npx"]));
    assert_eq!(server["env"]["B_KEY"], "[azukari:a0000000]");
}

#[test]
fn what_cannot_be_wrapped_is_reported_and_left_alone() {
    let env = r#""env":{"A_KEY":"xxxxxxxxxxxx"}"#;
    for entry in [
        format!(r#"{{"url":"https://example.com",{env}}}"#),
        format!(r#"{{"command":7,{env}}}"#),
        format!(r#"{{"command":"x","args":[1],{env}}}"#),
        format!(r#"{{"command":"x","args":["--k=[azukari:a0000000]"],{env}}}"#),
        format!(r#"{{"command":"azukari","args":["check"],{env}}}"#),
        format!(r#"{{"command":"azukari",{env}}}"#),
        format!(r#"{{"command":"azukari","args":["--fd","A_KEY","x"],{env}}}"#),
    ] {
        let reasons = reasons(&entry, &[]);
        assert_eq!(reasons.len(), 1, "{entry}: {reasons:?}");
        assert_eq!(reasons[0].0, "A_KEY", "{entry}");
    }
}

#[test]
fn keys_in_headers_and_arguments_are_pointed_out() {
    let entry = r#"{"command":"x","args":["--key=ghp_xxxxxxxx"],"headers":{"Authorization":"Bearer xxxx","Accept":"a/b"}}"#;
    let names: Vec<String> = reasons(entry, &[]).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["Authorization", "args"]);
}

#[test]
fn a_name_azukari_cannot_take_and_an_empty_value_are_reported() {
    assert_eq!(
        reasons(r#"{"command":"x","env":{"A KEY":"xxxxxxxxxxxx"}}"#, &[]).len(),
        1
    );
    assert_eq!(
        reasons(r#"{"command":"x","env":{"A":""}}"#, &["A"]).len(),
        1
    );
}

#[test]
fn a_repeated_key_or_broken_json_is_refused() {
    for text in [
        r#"{"mcpServers":{"s":{"env":{"A_KEY":"xxxxxxxxxxxx","A_KEY":"yyyyyyyyyyyy"},"command":"x"}}}"#,
        r#"{"mcpServers":{"s":{}, "s":{}}}"#,
        r#"{"mcpServers":{}"#,
        "{ // a comment\n}",
    ] {
        assert_eq!(scan(text, &[]).err(), Some(JsonError::Invalid), "{text}");
    }
    assert_eq!(
        scan(r#"{"context_servers":{}}"#, &[]).err(),
        Some(JsonError::NoServers)
    );
}

/// The server's name says who issued the key, as far as it can be kept.
#[test]
fn a_server_names_the_service() {
    for (server, service) in [
        ("figma", "figma"),
        ("my server\\n2", "my server 2"),
        ("AutoOpen", ""),
        ("", ""),
    ] {
        let text = format!(
            r#"{{"mcpServers":{{"{server}":{{"command":"x","env":{{"A_KEY":"xxxxxxxxxxxx"}}}}}}}}"#
        );
        let details = document(&text, &[]).moves.remove(0).details;
        assert_eq!(details.service, service);
        assert_eq!(details.check(), Ok(()));
    }
}
