//! The real `azukari` binary (wired to oo7) with no usable Secret Service: it must fail
//! closed, fast, and must not need D-Bus at all when nothing has to be resolved.

// Tests drive the launcher as a child process, which azukari itself never does.
#![allow(clippy::disallowed_methods)]

mod common;

use common::text;
use std::os::unix::net::UnixListener;
use std::time::{Duration, Instant};

const AZUKARI: &str = env!("CARGO_BIN_EXE_azukari");

#[test]
fn no_references_needs_no_bus() {
    // R5: offline, no D-Bus, still runs.
    let output = common::command(AZUKARI)
        .args(["--", "sh", "-c", "echo ran"])
        .output();
    match output {
        Ok(output) => {
            assert!(output.status.success(), "{}", text(&output.stderr));
            assert_eq!(output.stdout, b"ran\n");
        }
        Err(error) => panic!("{error}"),
    }
}

#[test]
fn an_absent_bus_fails_closed_with_exit_2() {
    let started = Instant::now();
    let output = common::command(AZUKARI)
        .env("FIGMA_API_KEY", "secret://figma/api-key")
        .args(["--env", "FIGMA_API_KEY", "--", "sh", "-c", "echo ran"])
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => panic!("{error}"),
    };
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "", "the command must not run");
    let stderr = text(&output.stderr);
    assert!(stderr.contains("secret://figma/<sha256:"), "{stderr}");
    assert!(stderr.contains("unavailable"), "{stderr}");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_bus_that_never_answers_times_out() {
    // R11: something listens and never speaks — the shape of a hung wallet.
    let dir = std::env::temp_dir().join(format!("azukari-hung-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(error) = std::fs::create_dir_all(&dir) {
        panic!("{error}");
    }
    let socket = dir.join("bus");
    let listener = match UnixListener::bind(&socket) {
        Ok(listener) => listener,
        Err(error) => panic!("{error}"),
    };
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming().flatten() {
            held.push(stream);
        }
    });
    let started = Instant::now();
    let output = common::command(AZUKARI)
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={}", socket.display()),
        )
        .env("AZUKARI_TIMEOUT", "0.5")
        .env("FIGMA_API_KEY", "secret://figma/api-key")
        .args(["--env", "FIGMA_API_KEY", "--", "sh", "-c", "echo ran"])
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => panic!("{error}"),
    };
    let elapsed = started.elapsed();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "");
    assert!(
        text(&output.stderr).contains("timeout"),
        "{}",
        text(&output.stderr)
    );
    assert!(elapsed < Duration::from_secs(4), "{elapsed:?}");
}

#[test]
fn version_and_help() {
    let version = common::command(AZUKARI).arg("--version").output();
    match version {
        Ok(output) => {
            assert!(output.status.success());
            assert_eq!(
                text(&output.stdout),
                format!("azukari {}\n", env!("CARGO_PKG_VERSION"))
            );
        }
        Err(error) => panic!("{error}"),
    }
    let help = common::command(AZUKARI).arg("--help").output();
    match help {
        Ok(output) => {
            assert!(output.status.success());
            assert!(text(&output.stdout).contains("secret://SERVICE/ACCOUNT"));
        }
        Err(error) => panic!("{error}"),
    }
}
