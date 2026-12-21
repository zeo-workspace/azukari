//! The real `azukari` binary against the real `oo7-daemon` (stage 2): the same behaviour
//! `fake_service.rs` proves against a fake, proved against a Secret Service nobody wrote
//! for these tests. Each test starts its own private bus and a daemon whose keyring
//! lives in a temporary directory; the operator's session bus and wallet are never named.
//! Without `oo7-daemon` on PATH every test here is skipped, loudly (`tests/oo7_daemon`).

// Tests drive the launcher and the daemon as child processes, which azukari never does.
#![allow(clippy::disallowed_methods)]

mod common;
mod oo7_daemon;

use common::{contains, sha256_hex, text};
use oo7_daemon::{ThrowawaySecretService, start_or_skip, xdg_env};
use std::process::{Output, Stdio};

const AZUKARI: &str = env!("CARGO_BIN_EXE_azukari");
const VALUE: &[u8] = b"oo7-daemon-value-0005";
const OTHER: &[u8] = b"oo7-daemon-other-0006";

/// The DH algorithm string as it travels in an `OpenSession` call (a D-Bus string: a
/// little-endian length, the bytes, a NUL), and the plain one.
const DH_ON_THE_WIRE: &[u8] = b"\x23\0\0\0dh-ietf1024-sha256-aes128-cbc-pkcs7\0";
const PLAIN_ON_THE_WIRE: &[u8] = b"\x05\0\0\0plain\0";

// Prints only a hash of what it received, its pid, and its own argv as the kernel shows
// it to every user on the machine.
const PROBE: &str = r#"printf %s "$FIGMA_API_KEY" | sha256sum | cut -d" " -f1
echo "pid=$$"
tr "\000" " " < /proc/$$/cmdline; echo"#;

/// azukari on the private bus, with its own temporary `HOME`, `XDG_*` and `TMPDIR`.
fn azukari(service: &ThrowawaySecretService) -> std::process::Command {
    let mut command = common::command(AZUKARI);
    command
        .env("DBUS_SESSION_BUS_ADDRESS", &service.address)
        .env("AZUKARI_LOG", "debug")
        .envs(xdg_env(&service.client_dir));
    command
}

fn run_figma(service: &ThrowawaySecretService) -> Output {
    let output = azukari(service)
        .env("FIGMA_API_KEY", "secret://figma/api-key")
        .args(["--env", "FIGMA_API_KEY", "--", "sh", "-c", PROBE])
        .output();
    match output {
        Ok(output) => output,
        Err(error) => panic!("{error}"),
    }
}

/// Exit 2 with `code` in the log, and the probe never ran.
fn assert_refused_before_the_probe(service: &ThrowawaySecretService, output: &Output, code: &str) {
    let stderr = text(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(2),
        "{stderr}\n{}",
        service.daemon_log()
    );
    assert_eq!(text(&output.stdout), "", "the probe must not have run");
    assert!(stderr.contains(code), "expected {code}: {stderr}");
    assert!(!contains(&output.stderr, VALUE), "{stderr}");
}

#[test]
fn a_stored_item_resolves_over_an_encrypted_session_and_never_crosses_the_bus_in_clear() {
    let Some(service) = start_or_skip("oo7_daemon_service::resolves") else {
        return;
    };
    service.store("default", "figma", "api-key", VALUE);
    let capture = service.capture();
    let output = run_figma(&service);
    let wire = capture.finish();
    assert!(
        output.status.success(),
        "{}\n{}",
        text(&output.stderr),
        service.daemon_log()
    );
    let stdout = text(&output.stdout);
    assert_eq!(stdout.lines().next(), Some(sha256_hex(VALUE).as_str()));
    assert!(
        contains(&wire, DH_ON_THE_WIRE),
        "azukari must ask for the DH session (review M2)"
    );
    assert!(
        !contains(&wire, PLAIN_ON_THE_WIRE),
        "a plain session was opened"
    );
    // The capture's positive control: it does see the read, so its absence under
    // `check` below means something.
    assert!(
        contains(&wire, b"GetSecret"),
        "the capture missed GetSecret"
    );
    assert!(
        !contains(&wire, VALUE),
        "the value crossed the bus in clear"
    );
}

#[test]
fn the_value_is_absent_from_argv_stderr_and_every_file_azukari_could_write() {
    let Some(service) = start_or_skip("oo7_daemon_service::leak") else {
        return;
    };
    service.store("default", "figma", "api-key", VALUE);
    let child = azukari(&service)
        .env("FIGMA_API_KEY", "secret://figma/api-key")
        .args(["--env", "FIGMA_API_KEY", "--", "sh", "-c", PROBE])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let child = match child {
        Ok(child) => child,
        Err(error) => panic!("spawn: {error}"),
    };
    let pid = child.id();
    let output = match child.wait_with_output() {
        Ok(output) => output,
        Err(error) => panic!("wait: {error}"),
    };
    let stderr = text(&output.stderr);
    assert!(
        output.status.success(),
        "{stderr}\n{}",
        service.daemon_log()
    );
    let stdout = text(&output.stdout);
    let mut lines = stdout.lines();
    assert_eq!(lines.next(), Some(sha256_hex(VALUE).as_str()));
    // Same pid: azukari replaced itself with the probe.
    assert_eq!(lines.next(), Some(format!("pid={pid}").as_str()));
    let cmdline = lines.next().unwrap_or("");
    assert!(cmdline.starts_with("sh -c "), "{cmdline}");
    assert!(
        !contains(cmdline.as_bytes(), VALUE),
        "value in argv: {cmdline}"
    );
    assert!(
        !contains(&output.stderr, VALUE),
        "value in stderr: {stderr}"
    );
    assert!(
        stderr.contains("\"event\":\"resolve\""),
        "debug log expected: {stderr}"
    );
    for file in service.client_files() {
        let bytes = std::fs::read(&file).unwrap_or_default();
        assert!(
            !contains(&bytes, VALUE),
            "value written to {}",
            file.display()
        );
    }
}

#[test]
fn a_missing_item_exits_2_before_the_probe_runs() {
    let Some(service) = start_or_skip("oo7_daemon_service::missing") else {
        return;
    };
    service.store("default", "figma", "other-account", VALUE);
    let output = run_figma(&service);
    assert_refused_before_the_probe(&service, &output, "not_found");
}

#[test]
fn a_locked_collection_exits_2_without_a_prompt() {
    let Some(service) = start_or_skip("oo7_daemon_service::locked") else {
        return;
    };
    service.store("default", "figma", "api-key", VALUE);
    service.lock("default");
    let output = run_figma(&service);
    assert_refused_before_the_probe(&service, &output, "\"locked\"");
}

#[test]
fn two_items_in_two_collections_exit_2_as_ambiguous() {
    let Some(service) = start_or_skip("oo7_daemon_service::ambiguous_across") else {
        return;
    };
    service.store("default", "figma", "api-key", VALUE);
    service.store("session", "figma", "api-key", OTHER);
    let output = run_figma(&service);
    assert_refused_before_the_probe(&service, &output, "ambiguous");
}

#[test]
fn two_items_in_one_collection_exit_2_as_ambiguous() {
    let Some(service) = start_or_skip("oo7_daemon_service::ambiguous_within") else {
        return;
    };
    service.store("default", "figma", "api-key", VALUE);
    service.store("default", "figma", "api-key", OTHER);
    let output = run_figma(&service);
    assert_refused_before_the_probe(&service, &output, "ambiguous");
}

#[test]
fn an_empty_value_exits_2_before_the_probe_runs() {
    let Some(service) = start_or_skip("oo7_daemon_service::empty") else {
        return;
    };
    service.store("default", "figma", "api-key", b"");
    let output = run_figma(&service);
    assert_refused_before_the_probe(&service, &output, "empty_or_locked");
}

/// `check --json` with `vars`, the statuses it printed, and the bus capture.
fn run_check(service: &ThrowawaySecretService, vars: &[(&str, &str)]) -> (Vec<String>, Vec<u8>) {
    let capture = service.capture();
    let output = azukari(service)
        .envs(vars.iter().copied())
        .args(["check", "--json"])
        .output();
    let wire = capture.finish();
    let output = match output {
        Ok(output) => output,
        Err(error) => panic!("{error}"),
    };
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    for leaked in [VALUE, OTHER] {
        assert!(!contains(&output.stdout, leaked) && !contains(&wire, leaked));
    }
    let value: serde_json::Value = match serde_json::from_slice(&output.stdout) {
        Ok(value) => value,
        Err(error) => panic!("{error}: {}", text(&output.stdout)),
    };
    let status = value["items"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i["status"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    (status, wire)
}

#[test]
fn check_reports_presence_without_reading_any_value() {
    let Some(service) = start_or_skip("oo7_daemon_service::check") else {
        return;
    };
    service.store("default", "figma", "api-key", VALUE);
    let (status, wire) = run_check(
        &service,
        &[
            ("A", "secret://figma/api-key"),
            ("B", "secret://figma/missing"),
        ],
    );
    assert_eq!(status, ["ok", "not_found"]);
    assert!(
        !contains(&wire, b"GetSecret"),
        "check called GetSecret (review M1)"
    );
}

#[test]
fn check_under_a_locked_collection_says_locked_not_missing() {
    let Some(service) = start_or_skip("oo7_daemon_service::check_locked") else {
        return;
    };
    // `session` stays unlocked when `login` is locked. oo7-daemon's locked `login`
    // answers SearchItems with nothing, so B — absent everywhere — cannot be told apart
    // from C, which is in it: both are `locked`, and the advice is to unlock.
    service.store("session", "figma", "api-key", VALUE);
    service.store("default", "wallet", "locked", OTHER);
    service.lock("default");
    let (status, wire) = run_check(
        &service,
        &[
            ("A", "secret://figma/api-key"),
            ("B", "secret://figma/missing"),
            ("C", "secret://wallet/locked"),
        ],
    );
    assert_eq!(status, ["ok", "locked", "locked"]);
    assert!(
        !contains(&wire, b"GetSecret"),
        "check called GetSecret (review M1)"
    );
}

#[test]
fn an_imported_file_starts_its_server_with_the_key_and_the_bus_never_shows_it() {
    let Some(service) = start_or_skip("oo7_daemon_service::import") else {
        return;
    };
    let path = service.client_dir.join(".mcp.json");
    let value = text(VALUE);
    let before = format!(
        r#"{{"mcpServers":{{"figma":{{"command":"sh","args":["-c","printf %s \"$FIGMA_API_KEY\""],"env":{{"FIGMA_API_KEY":"{value}"}}}}}}}}"#
    );
    if let Err(error) = std::fs::write(&path, before) {
        panic!("{error}");
    }
    let capture = service.capture();
    let imported = azukari(&service)
        .args(["import", "--apply"])
        .arg(&path)
        .output();
    let wire = capture.finish();
    let imported = match imported {
        Ok(output) => output,
        Err(error) => panic!("{error}"),
    };
    assert!(
        imported.status.success(),
        "{}\n{}",
        text(&imported.stderr),
        service.daemon_log()
    );
    assert!(contains(&wire, b"CreateItem"), "the capture missed it");
    assert!(
        !contains(&wire, VALUE),
        "the value crossed the bus in clear"
    );

    // Start the server exactly as the file now says.
    let file = std::fs::read(&path).unwrap_or_default();
    assert!(!contains(&file, VALUE), "{}", text(&file));
    let root: serde_json::Value = match serde_json::from_slice(&file) {
        Ok(root) => root,
        Err(error) => panic!("{error}"),
    };
    let server = &root["mcpServers"]["figma"];
    assert_eq!(server["command"], "azukari");
    let args: Vec<&str> = server["args"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .collect();
    let reference = server["env"]["FIGMA_API_KEY"].as_str().unwrap_or("");
    let started = azukari(&service)
        .env("FIGMA_API_KEY", reference)
        .args(&args)
        .output();
    assert!(
        started.as_ref().is_ok_and(|out| out.stdout == VALUE),
        "{started:?}"
    );

    // The same item through `get`, which reads what `import` stored.
    let got = azukari(&service).args(["get", reference]).output();
    assert!(got.is_ok_and(|out| out.stdout == VALUE));
}

#[test]
fn import_into_a_locked_keyring_leaves_the_file_as_it_was() {
    let Some(service) = start_or_skip("oo7_daemon_service::import_locked") else {
        return;
    };
    service.lock("default");
    let path = service.client_dir.join("secrets");
    let before = format!("GITHUB_TOKEN={}\n", text(VALUE));
    if let Err(error) = std::fs::write(&path, &before) {
        panic!("{error}");
    }
    let output = azukari(&service)
        .args(["import", "--apply"])
        .arg(&path)
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => panic!("{error}"),
    };
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("\"reason\":\"locked\""), "{stderr}");
    assert_eq!(std::fs::read_to_string(&path).ok(), Some(before));
}
