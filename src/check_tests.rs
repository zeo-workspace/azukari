use super::*;
use crate::store::{InMemorySecretStore, StoreError};
use crate::test_util::{env, os};
use serde_json::Value;
use std::path::PathBuf;

fn store() -> InMemorySecretStore {
    InMemorySecretStore::new()
        .with_value("[azukari:FIGMA_API_KEY:f1gma000]", b"fixture-figma")
        .with_error("[azukari:c10sed00]", StoreError::SafeClosed)
        .with_error("[azukari:d0p00000]", StoreError::Ambiguous(2))
}

fn temp_file(name: &str, contents: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("azukari-check-{}-{name}", std::process::id()));
    if let Err(error) = std::fs::create_dir_all(&dir) {
        panic!("{error}");
    }
    let path = dir.join(name);
    if let Err(error) = std::fs::write(&path, contents) {
        panic!("{error}");
    }
    path
}

fn run_with(
    store: &InMemorySecretStore,
    files: &[PathBuf],
    names: &[&str],
    vars: &[(&str, &str)],
) -> Report {
    check(files, &os(names), &env(vars), store)
}

fn run_check(files: &[PathBuf], vars: &[(&str, &str)]) -> Report {
    run_with(&store(), files, &[], vars)
}

fn json(report: &Report) -> Value {
    match serde_json::from_slice(&report.to_json()) {
        Ok(value) => value,
        Err(error) => panic!("{error}"),
    }
}

fn statuses(report: &Report) -> Vec<(String, String)> {
    json(report)["items"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|i| {
            (
                i["source"].as_str().unwrap_or("").to_owned(),
                i["status"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect()
}

#[test]
fn checks_references_in_the_environment() {
    let report = run_check(
        &[],
        &[
            ("A", "[azukari:FIGMA_API_KEY:f1gma000]"),
            ("B", "[azukari:zzzzzzzz]"),
            ("C", "[azukari:c10sed00]"),
            ("D", "[azukari:broken]"),
            ("E", "[azukari:d0p00000]"),
            ("PATH", "/usr/bin"),
        ],
    );
    let pairs = |list: &[(&str, &str)]| -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    };
    assert_eq!(
        statuses(&report),
        pairs(&[
            ("env:A", "ok"),
            ("env:B", "not_found"),
            ("env:C", "safe_closed"),
            ("env:D", "malformed"),
            ("env:E", "ambiguous"),
        ])
    );
    let value = json(&report);
    assert_eq!(value["ok"], false);
    assert_eq!(value["checked"], 5);
    assert_eq!(value["items"][0]["ref"], "[azukari:FIGMA_API_KEY:f1gma000]");
    assert!(
        value["items"][3]["ref"].is_null(),
        "a malformed reference is not echoed"
    );
    assert!(!report.ok());
}

#[test]
fn check_never_reads_a_value() {
    // Review M1: a window raised by a health command trains people to approve.
    let store = store();
    let _ = run_with(
        &store,
        &[],
        &[],
        &[
            ("A", "[azukari:FIGMA_API_KEY:f1gma000]"),
            ("B", "[azukari:c10sed00]"),
        ],
    );
    assert_eq!(store.lookups(), 0);
    assert_eq!(store.probes(), 2);
}

#[test]
fn names_restrict_the_check_to_what_an_exec_would_resolve() {
    let store = store();
    let report = run_with(
        &store,
        &[],
        &["A", "MISSING"],
        &[
            ("A", "[azukari:FIGMA_API_KEY:f1gma000]"),
            ("B", "[azukari:zzzzzzzz]"),
        ],
    );
    assert_eq!(
        statuses(&report),
        vec![
            ("env:A".to_owned(), "ok".to_owned()),
            ("env:MISSING".to_owned(), "not_set".to_owned())
        ]
    );
}

#[test]
fn everything_is_answered_when_the_agent_is_not_there() {
    let store = InMemorySecretStore::broken(StoreError::Unavailable("gone".into()));
    let report = run_with(
        &store,
        &[],
        &[],
        &[("A", "[azukari:a0000001]"), ("B", "[azukari:a0000002]")],
    );
    let all = statuses(&report);
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|(_, s)| s == "unavailable"), "{all:?}");
}

#[test]
fn an_old_reference_is_malformed_and_says_what_to_do() {
    let path = temp_file("old.json", "{\"x\": \"secret://figma/api-key\"}\n");
    for report in [
        run_check(&[], &[("A", "secret://figma/api-key")]),
        run_check(&[path], &[]),
    ] {
        let item = &json(&report)["items"][0];
        assert_eq!(item["status"], "malformed");
        assert!(item["detail"].as_str().unwrap().contains("azukari import"));
        assert!(item["ref"].is_null());
    }
}

#[test]
fn checks_references_found_in_files_with_their_line() {
    let path = temp_file(
        "settings.json",
        "{\n  // a comment, JSONC is fine\n  \"env\": {\"FIGMA_API_KEY\": \"[azukari:FIGMA_API_KEY:f1gma000]\"},\n  \"x\": \"[azukari:zzzzzzzz]\"\n}\n",
    );
    let report = run_check(std::slice::from_ref(&path), &[]);
    let value = json(&report);
    let items = value["items"].as_array().cloned().unwrap_or_default();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["source"], format!("{}:3", path.display()));
    assert_eq!(items[0]["status"], "ok");
    assert_eq!(items[1]["source"], format!("{}:4", path.display()));
    assert_eq!(items[1]["status"], "not_found");
}

#[test]
fn an_unreadable_file_is_reported_not_fatal() {
    let report = run_check(&[PathBuf::from("/nonexistent/azukari/none.json")], &[]);
    let value = json(&report);
    assert_eq!(value["ok"], false);
    assert_eq!(value["items"][0]["status"], "unreadable");
}

#[test]
fn nothing_to_check_is_ok() {
    let report = run_check(&[], &[("PATH", "/usr/bin")]);
    assert!(report.ok());
    assert_eq!(json(&report)["checked"], 0);
}

#[test]
fn output_never_contains_values() {
    let report = run_check(&[], &[("A", "[azukari:f1gma000]")]);
    let text = String::from_utf8_lossy(&report.to_text()).into_owned();
    let json_text = String::from_utf8_lossy(&report.to_json()).into_owned();
    for shown in [&text, &json_text] {
        assert!(!shown.contains("fixture-figma"), "{shown}");
        assert!(shown.contains("[azukari:f1gma000]"), "{shown}");
    }
}

#[test]
fn text_output_escapes_control_characters_in_sources() {
    // Review I5: an env name or a path carrying ANSI escapes must not reach a terminal raw.
    let report = run_check(&[], &[("A\u{1b}[31mX", "[azukari:FIGMA_API_KEY:f1gma000]")]);
    let text = report.to_text();
    assert!(!text.contains(&0x1b), "{}", String::from_utf8_lossy(&text));
    assert!(
        String::from_utf8_lossy(&text).contains("\\u{1b}"),
        "{}",
        String::from_utf8_lossy(&text)
    );
}

#[test]
fn a_reference_is_probed_once_however_often_it_appears() {
    let store = store();
    let _ = run_with(
        &store,
        &[],
        &[],
        &[
            ("A", "[azukari:FIGMA_API_KEY:f1gma000]"),
            ("B", "[azukari:FIGMA_API_KEY:f1gma000]"),
        ],
    );
    assert_eq!(store.probes(), 1);
}

/// A command must be shown in the order it runs, with every part of it.
#[test]
fn marks_that_hide_or_turn_text_are_shown() {
    let shown = escape("a\u{202e}b\u{200b}c\u{2066}d\u{ad}e\u{e0041}");
    assert_eq!(shown, "a\\u{202e}b\\u{200b}c\\u{2066}d\\u{ad}e\\u{e0041}");
    // Persian and joined emoji need these two.
    for text in ["می\u{200c}خواهم", "👩\u{200d}💻", "ação"] {
        assert_eq!(escape(text), text);
    }
}
