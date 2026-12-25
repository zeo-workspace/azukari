//! The real `azukari`, in an environment with no home: it needs nothing when there is
//! nothing to resolve, and fails closed when there is.

// Tests drive the launcher as a child process, which azukari itself never does.
#![allow(clippy::unwrap_used, clippy::disallowed_methods)]

mod common;

use common::text;
use std::process::Output;

fn azukari(args: &[&str], key: &str) -> Output {
    common::command(env!("CARGO_BIN_EXE_azukari"))
        .env("KEY", key)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn a_command_without_references_needs_no_safe() {
    let out = azukari(&["--", "sh", "-c", "echo ran"], "");
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(out.stdout, b"ran\n");
}

#[test]
fn what_cannot_be_resolved_starts_nothing() {
    for (key, reason) in [
        ("[azukari:KEY:k7m2q9x4]", "\"unavailable\""),
        ("secret://figma/api-key", "azukari import FILE"),
        ("plain", "\"KEY\""),
    ] {
        let out = azukari(&["--env", "KEY", "--", "sh", "-c", "echo ran"], key);
        assert_eq!(out.status.code(), Some(2), "{key}: {}", text(&out.stderr));
        assert!(out.stdout.is_empty(), "{key}");
        assert!(text(&out.stderr).contains(reason), "{}", text(&out.stderr));
    }
}

#[test]
fn version_and_help() {
    let version = azukari(&["--version"], "");
    assert_eq!(
        text(&version.stdout),
        format!("azukari {}\n", env!("CARGO_PKG_VERSION"))
    );
    let help = azukari(&["--help"], "");
    assert!(help.status.success());
    assert!(text(&help.stdout).contains("[azukari:VARIABLE:ID]"));
}
