//! The real `azukari` binary against a fake Secret Service on a private bus: the oo7
//! path, from connection to exec. Never the operator's bus: the address is the fake's.

// Tests drive the launcher as a child process, which azukari itself never does.
#![allow(clippy::disallowed_methods)]

mod common;
mod fake;

use common::{contains, sha256_hex, text};
use fake::{FakeItem, Options, secret_tool_item};

const AZUKARI: &str = env!("CARGO_BIN_EXE_azukari");
const VALUE: &[u8] = b"fake-service-value-0003";
const OTHER: &[u8] = b"fake-service-other-0004";

const PROBE: &str = r#"printf %s "$FIGMA_API_KEY" | sha256sum | cut -d" " -f1"#;

fn run(bus: &fake::FakeBus, vars: &[(&str, &str)], args: &[&str]) -> std::process::Output {
    let mut command = common::command(AZUKARI);
    command
        .env("DBUS_SESSION_BUS_ADDRESS", &bus.address)
        .env("AZUKARI_LOG", "debug")
        .envs(vars.iter().copied())
        .args(args);
    match command.output() {
        Ok(output) => output,
        Err(error) => panic!("{error}"),
    }
}

fn exec_figma(bus: &fake::FakeBus) -> std::process::Output {
    run(
        bus,
        &[("FIGMA_API_KEY", "secret://figma/api-key")],
        &["--env", "FIGMA_API_KEY", "--", "sh", "-c", PROBE],
    )
}

#[test]
fn an_item_stored_like_secret_tool_resolves_over_an_encrypted_session() {
    let bus = fake::start(vec![secret_tool_item("figma", "api-key", VALUE)]);
    let output = exec_figma(&bus);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout).trim(), sha256_hex(VALUE));
    assert!(!contains(&output.stderr, VALUE), "{}", text(&output.stderr));
    assert_eq!(
        bus.sessions(),
        ["dh"],
        "the DH session is the default (review M2)"
    );
}

#[test]
fn a_provider_refusing_encryption_is_refused_by_default() {
    let bus = fake::start_with(
        vec![secret_tool_item("figma", "api-key", VALUE)],
        Options {
            plain_only: true,
            ..Options::default()
        },
    );
    let output = exec_figma(&bus);
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "");
    assert!(
        text(&output.stderr).contains("encryption_refused"),
        "{}",
        text(&output.stderr)
    );
    assert_eq!(
        bus.secret_reads(),
        0,
        "nothing is read over a plain session"
    );
}

#[test]
fn a_plain_session_is_accepted_only_when_asked_and_warns() {
    let bus = fake::start_with(
        vec![secret_tool_item("figma", "api-key", VALUE)],
        Options {
            plain_only: true,
            ..Options::default()
        },
    );
    let output = run(
        &bus,
        &[("FIGMA_API_KEY", "secret://figma/api-key")],
        &[
            "--allow-plain-session",
            "--env",
            "FIGMA_API_KEY",
            "--",
            "sh",
            "-c",
            PROBE,
        ],
    );
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout).trim(), sha256_hex(VALUE));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("plain_session") && stderr.contains("\"warn\""),
        "{stderr}"
    );
}

#[test]
fn an_item_in_a_non_default_collection_is_found() {
    // secret-tool lookup searches every collection; so does azukari (R12).
    let mut item = secret_tool_item("figma", "api-key", OTHER);
    item.collection = "other";
    let bus = fake::start(vec![item]);
    let output = exec_figma(&bus);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout).trim(), sha256_hex(OTHER));
}

#[test]
fn a_failing_collection_does_not_mask_an_item_in_another() {
    // Review M3: one collection that cannot be searched must not hide the item.
    let bus = fake::start_with(
        vec![secret_tool_item("figma", "api-key", VALUE)],
        Options {
            broken_collection: true,
            ..Options::default()
        },
    );
    let output = exec_figma(&bus);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout).trim(), sha256_hex(VALUE));
}

#[test]
fn two_matching_items_fail_as_ambiguous() {
    let mut stale = secret_tool_item("figma", "api-key", OTHER);
    stale.collection = "other";
    let bus = fake::start(vec![secret_tool_item("figma", "api-key", VALUE), stale]);
    let output = exec_figma(&bus);
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "");
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("ambiguous") && stderr.contains("remove the duplicate"),
        "{stderr}"
    );
    assert_eq!(
        bus.secret_reads(),
        0,
        "no value is read when the match is ambiguous"
    );
}

#[test]
fn an_empty_secret_fails_closed() {
    // ksecretd 6.32 answers GetSecret on an item of a locked collection with an empty
    // value instead of IsLocked (measured 2026-11-22, E4-kwallet-tests T-C4).
    let bus = fake::start(vec![secret_tool_item("figma", "api-key", b"")]);
    let output = exec_figma(&bus);
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stdout),
        "",
        "the command must not start with an empty key"
    );
    assert!(
        text(&output.stderr).contains("empty_or_locked"),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn the_account_attribute_must_match_too() {
    let bus = fake::start(vec![secret_tool_item("figma", "other-account", VALUE)]);
    let output = exec_figma(&bus);
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "");
    assert!(
        text(&output.stderr).contains("not_found"),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn a_locked_item_fails_closed_without_a_prompt() {
    let mut item = secret_tool_item("figma", "api-key", VALUE);
    item.locked = true;
    let bus = fake::start(vec![item]);
    let output = exec_figma(&bus);
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "");
    assert!(
        text(&output.stderr).contains("locked"),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn check_reports_each_reference_without_reading_any_value() {
    let bus = fake::start(vec![
        secret_tool_item("figma", "api-key", VALUE),
        FakeItem {
            locked: true,
            ..secret_tool_item("wallet", "locked", OTHER)
        },
    ]);
    let output = run(
        &bus,
        &[
            ("A", "secret://figma/api-key"),
            ("B", "secret://figma/missing"),
            ("C", "secret://wallet/locked"),
        ],
        &["check", "--json"],
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(!contains(&output.stdout, VALUE));
    let value: serde_json::Value = match serde_json::from_slice(&output.stdout) {
        Ok(value) => value,
        Err(error) => panic!("{error}: {}", text(&output.stdout)),
    };
    let status: Vec<&str> = value["items"]
        .as_array()
        .map(|items| items.iter().filter_map(|i| i["status"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(status, ["ok", "not_found", "locked"], "{value}");
    assert_eq!(
        bus.secret_reads(),
        0,
        "check never calls GetSecret (review M1)"
    );
}

#[test]
fn headers_resolve_against_the_service() {
    let bus = fake::start(vec![secret_tool_item("github", "pat", VALUE)]);
    let output = run(
        &bus,
        &[],
        &["--headers", "Authorization=Bearer secret://github/pat"],
    );
    assert!(output.status.success(), "{}", text(&output.stderr));
    let value: serde_json::Value = match serde_json::from_slice(&output.stdout) {
        Ok(value) => value,
        Err(error) => panic!("{error}"),
    };
    assert_eq!(value["Authorization"], format!("Bearer {}", text(VALUE)));
}
