//! Shared helpers for the integration tests. Every command starts from an empty
//! environment and a session bus address that cannot exist, so no test can ever reach
//! the operator's real Secret Service.

#![allow(dead_code)]

use sha2::{Digest, Sha256};
use std::process::Command;

pub const NO_BUS: &str = "unix:path=/nonexistent/azukari-test/bus";

pub fn command(binary: &str) -> Command {
    let mut command = Command::new(binary);
    command
        .env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("DBUS_SESSION_BUS_ADDRESS", NO_BUS);
    command
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            // Writing to a String cannot fail.
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

pub fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}
