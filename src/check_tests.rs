use super::*;
use crate::store::InMemorySecretStore;
use crate::test_util::{block_on, env, os, reference};
use serde_json::Value;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn store() -> InMemorySecretStore {
    InMemorySecretStore::new()
        .with_value("figma", "api-key", b"fixture-figma")
        .with_locked("wallet", "locked")
        .with_ambiguous("dup", "item", 2)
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
    block_on(check(
        files,
        &os(names),
        &env(vars),
        store,
        Duration::from_millis(200),
    ))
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
            ("A", "secret://figma/api-key"),
            ("B", "secret://figma/missing"),
            ("C", "secret://wallet/locked"),
            ("D", "secret://broken"),
            ("E", "secret://dup/item"),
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
            ("env:C", "locked"),
            ("env:D", "malformed"),
            ("env:E", "ambiguous"),
        ])
    );
    let value = json(&report);
    assert_eq!(value["ok"], false);
    assert_eq!(value["checked"], 5);
    assert_eq!(
        value["items"][0]["ref"],
        reference("secret://figma/api-key").redacted()
    );
    assert!(
        value["items"][3]["ref"].is_null(),
        "a malformed reference is not echoed"
    );
    assert!(!report.ok());
}

#[test]
fn check_never_reads_a_value() {
    // Review M1: a probe, never GetSecret — under KeePassXC every read is a prompt.
    let store = store();
    let _ = run_with(
        &store,
        &[],
        &[],
        &[
            ("A", "secret://figma/api-key"),
            ("B", "secret://wallet/locked"),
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
            ("A", "secret://figma/api-key"),
            ("B", "secret://figma/missing"),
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
fn an_unavailable_store_is_asked_once() {
    // Review L2: 30 references on a hung bus must not cost 30 timeouts.
    let store = InMemorySecretStore::unavailable();
    let report = run_with(
        &store,
        &[],
        &[],
        &[
            ("A", "secret://a/1"),
            ("B", "secret://a/2"),
            ("C", "secret://a/3"),
        ],
    );
    assert_eq!(store.probes(), 1);
    assert!(
        statuses(&report).iter().all(|(_, s)| s == "unavailable"),
        "{:?}",
        statuses(&report)
    );
}

#[test]
fn a_hung_store_costs_one_timeout_in_total() {
    let store = InMemorySecretStore::new()
        .with_hang("slow", "1")
        .with_hang("slow", "2")
        .with_hang("slow", "3");
    let started = Instant::now();
    let report = run_with(
        &store,
        &[],
        &[],
        &[
            ("A", "secret://slow/1"),
            ("B", "secret://slow/2"),
            ("C", "secret://slow/3"),
        ],
    );
    assert!(
        started.elapsed() < Duration::from_millis(550),
        "{:?}",
        started.elapsed()
    );
    assert!(
        statuses(&report).iter().all(|(_, s)| s == "timeout"),
        "{:?}",
        statuses(&report)
    );
}

#[test]
fn checks_references_found_in_files_with_their_line() {
    let path = temp_file(
        "settings.json",
        "{\n  // a comment, JSONC is fine\n  \"env\": {\"FIGMA_API_KEY\": \"secret://figma/api-key\"},\n  \"x\": \"secret://figma/missing\"\n}\n",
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
fn output_never_contains_values_or_accounts() {
    let report = run_check(&[], &[("A", "secret://figma/api-key")]);
    let text = String::from_utf8_lossy(&report.to_text()).into_owned();
    let json_text = String::from_utf8_lossy(&report.to_json()).into_owned();
    for shown in [&text, &json_text] {
        assert!(!shown.contains("fixture-figma"), "{shown}");
        assert!(!shown.contains("api-key"), "{shown}");
    }
    assert!(text.contains("secret://figma/<sha256:"), "{text}");
}

#[test]
fn text_output_escapes_control_characters_in_sources() {
    // Review I5: an env name or a path carrying ANSI escapes must not reach a terminal raw.
    let report = run_check(&[], &[("A\u{1b}[31mX", "secret://figma/api-key")]);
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
            ("A", "secret://figma/api-key"),
            ("B", "secret://figma/api-key"),
        ],
    );
    assert_eq!(store.probes(), 1);
}
