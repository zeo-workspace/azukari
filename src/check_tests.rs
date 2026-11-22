use super::*;
use crate::store::InMemorySecretStore;
use crate::test_util::{block_on, env};
use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;

fn store() -> InMemorySecretStore {
    InMemorySecretStore::new()
        .with_value("figma", "api-key", b"fixture-figma")
        .with_locked("wallet", "locked")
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

fn run_check(files: &[PathBuf], vars: &[(&str, &str)]) -> Report {
    let store = store();
    block_on(check(files, &env(vars), &store, Duration::from_millis(200)))
}

fn json(report: &Report) -> Value {
    match serde_json::from_slice(&report.to_json()) {
        Ok(value) => value,
        Err(error) => panic!("{error}"),
    }
}

#[test]
fn checks_references_in_the_environment() {
    let report = run_check(
        &[],
        &[
            ("A", "secret://figma/api-key"),
            ("B", "secret://figma/missing"),
            ("C", "secret://wallet/locked"),
            ("D", "secret://broken"),
            ("PATH", "/usr/bin"),
        ],
    );
    let value = json(&report);
    assert_eq!(value["ok"], false);
    assert_eq!(value["checked"], 4);
    let items = value["items"].as_array().cloned().unwrap_or_default();
    let status: Vec<(String, String)> = items
        .iter()
        .map(|i| {
            (
                i["source"].as_str().unwrap_or("").to_owned(),
                i["status"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect();
    assert_eq!(
        status,
        vec![
            ("env:A".to_owned(), "ok".to_owned()),
            ("env:B".to_owned(), "not_found".to_owned()),
            ("env:C".to_owned(), "locked".to_owned()),
            ("env:D".to_owned(), "malformed".to_owned()),
        ]
    );
    assert_eq!(items[0]["ref"], "secret://figma/api-key");
    assert!(
        items[3]["ref"].is_null(),
        "a malformed reference is not echoed"
    );
    assert!(!report.ok());
}

#[test]
fn checks_references_found_in_files_with_their_line() {
    let path = temp_file(
        "settings.json",
        "{\n  // a comment, JSONC is fine\n  \"env\": {\"FIGMA_API_KEY\": \"secret://figma/api-key\"},\n  \"x\": \"keyring://figma/missing\"\n}\n",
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
    let report = run_check(&[], &[("A", "secret://figma/api-key")]);
    let text = String::from_utf8_lossy(&report.to_text()).into_owned();
    let json_text = String::from_utf8_lossy(&report.to_json()).into_owned();
    assert!(!text.contains("fixture-figma"), "{text}");
    assert!(!json_text.contains("fixture-figma"), "{json_text}");
    assert!(text.contains("secret://figma/api-key"), "{text}");
    assert!(text.contains("ok"), "{text}");
}

#[test]
fn a_reference_is_looked_up_once_however_often_it_appears() {
    let store = store();
    let _ = block_on(check(
        &[],
        &env(&[
            ("A", "secret://figma/api-key"),
            ("B", "secret://figma/api-key"),
        ]),
        &store,
        Duration::from_millis(200),
    ));
    assert_eq!(store.lookups(), 1);
}
