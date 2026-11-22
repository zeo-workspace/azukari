//! The exec path end to end, through `azukari-memstore` (the real launcher wired to the
//! fixed in-memory store): the value reaches the child's environment and nothing else.

#![cfg(feature = "test-support")]
// Tests drive the launcher as a child process, which azukari itself never does.
#![allow(clippy::disallowed_methods)]

mod common;

use azukari::fixture::{FIGMA_VALUE, GITHUB_VALUE};
use common::{contains, sha256_hex, text};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MEMSTORE: &str = env!("CARGO_BIN_EXE_azukari-memstore");

// Prints only a hash of what it received, its pid, and its own argv as the kernel
// shows it to every user on the machine.
const PROBE: &str = r#"printf %s "$FIGMA_API_KEY" | sha256sum | cut -d" " -f1
echo "pid=$$"
tr "\000" " " < /proc/$$/cmdline; echo"#;

fn launcher() -> Command {
    let mut command = common::command(MEMSTORE);
    command.env("AZUKARI_LOG", "debug");
    command
}

#[test]
fn the_value_reaches_the_child_env_and_nowhere_else() {
    let child = launcher()
        .env("FIGMA_API_KEY", "secret://figma/api-key")
        .args(["--", "sh", "-c", PROBE])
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
    let stdout = text(&output.stdout);
    let stderr = text(&output.stderr);
    assert!(
        output.status.success(),
        "status {:?}, stderr {stderr}",
        output.status
    );
    let mut lines = stdout.lines();
    assert_eq!(
        lines.next(),
        Some(sha256_hex(FIGMA_VALUE).as_str()),
        "probe got the wrong value"
    );
    // Same pid: azukari replaced itself, nothing sits between client and server.
    assert_eq!(lines.next(), Some(format!("pid={pid}").as_str()));
    let cmdline = lines.next().unwrap_or("");
    assert!(cmdline.starts_with("sh -c "), "{cmdline}");
    assert!(
        !contains(cmdline.as_bytes(), FIGMA_VALUE),
        "value in argv: {cmdline}"
    );
    assert!(
        !contains(&output.stderr, FIGMA_VALUE),
        "value in stderr: {stderr}"
    );
    assert!(
        stderr.contains("\"event\":\"resolve\""),
        "debug log expected: {stderr}"
    );
    assert!(stderr.contains("secret://figma/api-key"), "{stderr}");
}

#[test]
fn stdout_and_stdin_pass_through_byte_for_byte() {
    // R6: MCP stdio is a protocol stream; nothing may filter or buffer it.
    let line = "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"k\":\"fixture-figma-value-0001\"}}\n";
    let child = launcher()
        .env("FIGMA_API_KEY", "secret://figma/api-key")
        .args(["--", "cat"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) => panic!("spawn: {error}"),
    };
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(line.as_bytes());
    }
    let output = match child.wait_with_output() {
        Ok(output) => output,
        Err(error) => panic!("wait: {error}"),
    };
    assert!(output.status.success());
    assert_eq!(output.stdout, line.as_bytes());
}

#[test]
fn a_reference_in_argv_is_refused_before_anything_runs() {
    let output = launcher()
        .args([
            "--",
            "sh",
            "-c",
            "echo ran",
            "sh",
            "--key=secret://figma/api-key",
        ])
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => panic!("{error}"),
    };
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(text(&output.stdout), "", "the command must not run");
    let stderr = text(&output.stderr);
    assert!(stderr.contains("reference_in_argv"), "{stderr}");
    assert!(stderr.contains("env"), "{stderr}");
}

#[test]
fn a_missing_item_exits_2_naming_the_reference() {
    let output = launcher()
        .env("FIGMA_API_KEY", "secret://figma/missing")
        .args(["--", "sh", "-c", "echo ran"])
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => panic!("{error}"),
    };
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(text(&output.stdout), "");
    let stderr = text(&output.stderr);
    assert!(stderr.contains("secret://figma/missing"), "{stderr}");
    assert!(stderr.contains("not_found"), "{stderr}");
}

#[test]
fn a_locked_item_exits_2() {
    let output = launcher()
        .env("K", "secret://wallet/locked")
        .args(["--", "sh", "-c", "echo ran"])
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => panic!("{error}"),
    };
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(text(&output.stdout), "");
    assert!(text(&output.stderr).contains("locked"));
}

#[test]
fn a_hanging_store_times_out_with_exit_2() {
    let started = Instant::now();
    let output = launcher()
        .env("AZUKARI_TIMEOUT", "0.3")
        .env("K", "secret://slow/item")
        .args(["--", "sh", "-c", "echo ran"])
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => panic!("{error}"),
    };
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(text(&output.stdout), "");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    assert!(text(&output.stderr).contains("timeout"));
}

#[test]
fn a_missing_command_exits_127() {
    let output = launcher()
        .args(["--", "azukari-no-such-command-xyz"])
        .output();
    match output {
        Ok(output) => assert_eq!(output.status.code(), Some(127), "{}", text(&output.stderr)),
        Err(error) => panic!("{error}"),
    }
}

#[test]
fn the_child_exit_status_is_returned() {
    let output = launcher()
        .env("FIGMA_API_KEY", "secret://figma/api-key")
        .args(["--", "sh", "-c", "exit 7"])
        .output();
    match output {
        Ok(output) => assert_eq!(output.status.code(), Some(7)),
        Err(error) => panic!("{error}"),
    }
}

#[test]
fn a_usage_error_exits_2() {
    let output = launcher().args(["--frobnicate"]).output();
    match output {
        Ok(output) => {
            assert_eq!(output.status.code(), Some(2));
            assert!(text(&output.stderr).contains("unknown_option"));
        }
        Err(error) => panic!("{error}"),
    }
}

#[test]
fn fd_mode_hands_over_a_sealed_memfd_path() {
    let probe = r#"case "$KEYFILE" in /proc/self/fd/*) ;; *) echo "bad path $KEYFILE"; exit 9;; esac
sha256sum < "$KEYFILE" | cut -d" " -f1
env | grep -c fixture- || true"#;
    let output = launcher()
        .env("KEYFILE", "secret://figma/api-key")
        .args(["--fd", "KEYFILE", "--", "sh", "-c", probe])
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => panic!("{error}"),
    };
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{stdout} {}", text(&output.stderr));
    let mut lines = stdout.lines();
    assert_eq!(lines.next(), Some(sha256_hex(FIGMA_VALUE).as_str()));
    assert_eq!(lines.next(), Some("0"), "the value must not also be in env");
    assert!(!contains(&output.stderr, FIGMA_VALUE));
}

#[test]
fn headers_mode_prints_the_json_object() {
    let output = launcher()
        .args([
            "--headers",
            "Authorization=Bearer secret://github/pat",
            "X-Static=1",
        ])
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => panic!("{error}"),
    };
    assert!(output.status.success(), "{}", text(&output.stderr));
    let value: serde_json::Value = match serde_json::from_slice(&output.stdout) {
        Ok(value) => value,
        Err(error) => panic!("{error}: {}", text(&output.stdout)),
    };
    let expected = format!("Bearer {}", text(GITHUB_VALUE));
    assert_eq!(value["Authorization"], expected.as_str());
    assert_eq!(value["X-Static"], "1");
    assert!(!contains(&output.stderr, GITHUB_VALUE));
}

#[test]
fn check_json_reports_without_values() {
    let output = launcher()
        .env("A", "secret://figma/api-key")
        .env("B", "secret://figma/missing")
        .args(["check", "--json"])
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => panic!("{error}"),
    };
    assert_eq!(
        output.status.code(),
        Some(2),
        "a missing reference fails the check"
    );
    assert!(!contains(&output.stdout, FIGMA_VALUE));
    let value: serde_json::Value = match serde_json::from_slice(&output.stdout) {
        Ok(value) => value,
        Err(error) => panic!("{error}: {}", text(&output.stdout)),
    };
    assert_eq!(value["ok"], false);
    assert_eq!(value["checked"], 2);
}
