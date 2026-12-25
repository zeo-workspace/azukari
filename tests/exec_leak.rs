//! The exec path end to end, through `azukari-memstore` (the real launcher wired to the
//! fixed in-memory store): the value reaches the child's environment and nothing else.

#![cfg(feature = "test-support")]
// Tests drive the launcher as a child process, which azukari itself never does.
#![allow(clippy::disallowed_methods)]

mod common;

use azukari::fixture::{BIG, CLOSED, COPIED, FIGMA, FIGMA_VALUE, GITHUB, GITHUB_VALUE, NONE, NUL};
use common::{contains, sha256_hex, text};
use std::process::{Command, Output, Stdio};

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

fn output(command: &mut Command) -> Output {
    match command.output() {
        Ok(output) => output,
        Err(error) => panic!("{error}"),
    }
}

#[test]
fn the_value_reaches_the_child_env_and_nowhere_else() {
    let child = launcher()
        .env("FIGMA_API_KEY", FIGMA)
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
    assert!(stderr.contains("[azukari:f1gma000]"), "{stderr}");
}

#[test]
fn an_unnamed_reference_passes_through_untouched() {
    // Review H2: an ambient reference is not resolved for a server that did not name it.
    let out = output(
        launcher()
            .env("FIGMA_API_KEY", FIGMA)
            .env("GITHUB_TOKEN", GITHUB)
            .args([
                "--env",
                "FIGMA_API_KEY",
                "--",
                "sh",
                "-c",
                r#"printf %s "$GITHUB_TOKEN""#,
            ]),
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), GITHUB);
    assert!(!contains(&out.stdout, GITHUB_VALUE));
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("unnamed_reference") && stderr.contains("GITHUB_TOKEN"),
        "{stderr}"
    );
}

#[test]
fn without_env_nothing_is_resolved() {
    let out = output(launcher().env("FIGMA_API_KEY", FIGMA).args([
        "--",
        "sh",
        "-c",
        r#"printf %s "$FIGMA_API_KEY""#,
    ]));
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), FIGMA);
}

#[test]
fn closed_stdio_is_reopened_on_dev_null_before_anything_else() {
    // Review L6: with fd 1 closed, the next file opened would take its number and the
    // report would be written into it.
    // `sh -c SCRIPT NAME` sets $0 to NAME: the shell closes fd 1, then becomes azukari.
    let out = output(common::command("sh").env("AZUKARI_LOG", "debug").args([
        "-c",
        r#"exec 1>&-; A="$1" exec "$0" check --json"#,
        MEMSTORE,
        GITHUB,
    ]));
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(
        !text(&out.stderr).contains("stdout_failed"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn a_reference_in_argv_is_refused_before_anything_runs() {
    let out = output(launcher().args([
        "--",
        "sh",
        "-c",
        "echo ran",
        "sh",
        &format!("--key={FIGMA}"),
    ]));
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(text(&out.stdout), "", "the command must not run");
    let stderr = text(&out.stderr);
    assert!(stderr.contains("reference_in_argv"), "{stderr}");
    assert!(stderr.contains("env"), "{stderr}");
}

#[test]
fn a_missing_item_exits_2_naming_the_reference() {
    let out = output(launcher().env("FIGMA_API_KEY", NONE).args([
        "--env",
        "FIGMA_API_KEY",
        "--",
        "sh",
        "-c",
        "echo ran",
    ]));
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(text(&out.stdout), "");
    let stderr = text(&out.stderr);
    assert!(stderr.contains("[azukari:zzzzzzzz]"), "{stderr}");
    assert!(stderr.contains("not_found"), "{stderr}");
}

#[test]
fn a_closed_safe_exits_2() {
    let out = output(
        launcher()
            .env("K", CLOSED)
            .args(["--env", "K", "--", "sh", "-c", "echo ran"]),
    );
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(text(&out.stdout), "");
    assert!(text(&out.stderr).contains("safe_closed"));
}

#[test]
fn a_copied_id_exits_2() {
    let out = output(
        launcher()
            .env("K", COPIED)
            .args(["--env", "K", "--", "sh", "-c", "echo ran"]),
    );
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(text(&out.stdout), "");
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("ambiguous") && stderr.contains("delete the copies"),
        "{stderr}"
    );
}

#[test]
fn a_missing_command_exits_127() {
    let out = output(launcher().args(["--", "azukari-no-such-command-xyz"]));
    assert_eq!(out.status.code(), Some(127), "{}", text(&out.stderr));
}

#[test]
fn a_too_big_environment_exits_126_saying_so() {
    // Review L8: a value over MAX_ARG_STRLEN (128 KiB) makes execve fail with E2BIG.
    let out = output(
        launcher()
            .env("BIG", BIG)
            .args(["--env", "BIG", "--", "true"]),
    );
    assert_eq!(out.status.code(), Some(126), "{}", text(&out.stderr));
    assert!(
        text(&out.stderr).contains("too_big"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn the_child_exit_status_is_returned() {
    let out = output(launcher().env("FIGMA_API_KEY", FIGMA).args([
        "--env",
        "FIGMA_API_KEY",
        "--",
        "sh",
        "-c",
        "exit 7",
    ]));
    assert_eq!(out.status.code(), Some(7));
}

#[test]
fn a_usage_error_exits_2_without_echoing_the_argument() {
    let out = output(launcher().args(["--token=ghp_pasted_by_mistake", "--", "true"]));
    assert_eq!(out.status.code(), Some(2));
    let stderr = text(&out.stderr);
    assert!(stderr.contains("unknown_option"), "{stderr}");
    assert!(!stderr.contains("ghp_pasted"), "{stderr}");
}

#[test]
fn a_name_given_twice_exits_2() {
    let out = output(
        launcher()
            .env("K", FIGMA)
            .args(["--env", "K", "--fd", "K", "--", "true"]),
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(
        text(&out.stderr).contains("duplicate_name"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn fd_mode_hands_over_a_sealed_memfd_path() {
    let probe = r#"case "$KEYFILE" in /proc/self/fd/*) ;; *) echo "bad path $KEYFILE"; exit 9;; esac
sha256sum < "$KEYFILE" | cut -d" " -f1
env | grep -c fixture- || true"#;
    let out = output(
        launcher()
            .env("KEYFILE", FIGMA)
            .args(["--fd", "KEYFILE", "--", "sh", "-c", probe]),
    );
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "{stdout} {}", text(&out.stderr));
    let mut lines = stdout.lines();
    assert_eq!(lines.next(), Some(sha256_hex(FIGMA_VALUE).as_str()));
    assert_eq!(lines.next(), Some("0"), "the value must not also be in env");
    assert!(!contains(&out.stderr, FIGMA_VALUE));
}

#[test]
fn fd_mode_carries_a_value_holding_nul() {
    let out = output(launcher().env("KEYFILE", NUL).args([
        "--fd",
        "KEYFILE",
        "--",
        "sh",
        "-c",
        r#"sha256sum < "$KEYFILE" | cut -d" " -f1"#,
    ]));
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout).trim(), sha256_hex(b"a\0b"));
}

#[test]
fn headers_mode_prints_the_json_object() {
    let out = output(launcher().args([
        "--headers",
        &format!("Authorization=Bearer {GITHUB}"),
        "X-Static=1",
    ]));
    assert!(out.status.success(), "{}", text(&out.stderr));
    let value: serde_json::Value = match serde_json::from_slice(&out.stdout) {
        Ok(value) => value,
        Err(error) => panic!("{error}: {}", text(&out.stdout)),
    };
    let expected = format!("Bearer {}", text(GITHUB_VALUE));
    assert_eq!(value["Authorization"], expected.as_str());
    assert_eq!(value["X-Static"], "1");
    assert!(!contains(&out.stderr, GITHUB_VALUE));
}

#[test]
fn check_json_reports_without_values() {
    let out = output(
        launcher()
            .env("A", FIGMA)
            .env("B", NONE)
            .args(["check", "--json"]),
    );
    assert_eq!(
        out.status.code(),
        Some(2),
        "a missing reference fails the check"
    );
    assert!(!contains(&out.stdout, FIGMA_VALUE));
    let value: serde_json::Value = match serde_json::from_slice(&out.stdout) {
        Ok(value) => value,
        Err(error) => panic!("{error}: {}", text(&out.stdout)),
    };
    assert_eq!(value["ok"], false);
    assert_eq!(value["checked"], 2);
}
