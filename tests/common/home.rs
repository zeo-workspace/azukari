//! A home of its own for each test, with its own agent and safe. Only the operator is
//! scripted (`fixture::Script`).

// Up to Rust 1.98 `allow-unwrap-in-tests` does not reach the helpers of a test.
#![allow(clippy::unwrap_used)]

use super::text;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

pub const AZUKARI: &str = env!("CARGO_BIN_EXE_azukari-memstore");
pub const VALUE: &str = "fixture-agent-value-0003";
pub const PASSWORD: &str = "fixture-safe-password";
/// The script's line for it.
pub const TYPED: &str = "password fixture-safe-password";
pub const SHOW: &str = "echo $KEY";

/// `Drop` ends the agent.
pub struct TestHome {
    pub dir: PathBuf,
    /// Of the secret in `KEY`, once there is one.
    pub key: String,
}

impl TestHome {
    pub fn new(name: &str, script: &[&str]) -> Self {
        // Short: a socket's address holds 108 bytes.
        let dir = std::env::temp_dir().join(format!("azk-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for folder in ["run", "work", "other"] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
        }
        let home = Self {
            dir,
            key: String::new(),
        };
        home.script(script);
        home
    }

    /// With an open safe that holds `VALUE` for the project `work`.
    pub fn with_key(name: &str, script: &[&str]) -> Self {
        let mut all = vec![TYPED, TYPED];
        all.extend(script);
        let mut home = Self::new(name, &all);
        let init = home.run(&["init"]);
        assert!(init.status.success(), "{}", text(&init.stderr));
        home.key = home.add(&["KEY"], VALUE);
        home
    }

    /// The operator's answers from now on, for an agent that has not started.
    pub fn script(&self, lines: &[&str]) {
        std::fs::write(self.dir.join("script"), lines.join("\n")).unwrap();
    }

    /// In the project `work`, with `KEY` holding the reference.
    pub fn dress(&self, command: &mut Command) {
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.dir)
            .env("XDG_RUNTIME_DIR", self.dir.join("run"))
            .env("AZUKARI_TEST_SCRIPT", self.dir.join("script"))
            .env("KEY", &self.key)
            .current_dir(self.work())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(AZUKARI);
        command.args(args);
        self.dress(&mut command);
        command
    }

    pub fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// Stores a value and returns its reference.
    pub fn add(&self, args: &[&str], value: &str) -> String {
        let mut child = self
            .command(&[&["add", "--stdin"], args].concat())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(child.stdin.take().unwrap(), "{value}").unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", text(&out.stderr));
        text(&out.stdout).trim().to_owned()
    }

    /// Starts `sh -c SCRIPT` with `KEY` resolved.
    pub fn exec(&self, script: &str) -> Output {
        self.run(&["--env", "KEY", "--", "sh", "-c", script])
    }

    pub fn work(&self) -> PathBuf {
        self.dir.join("work")
    }

    pub fn socket(&self) -> PathBuf {
        self.dir.join("run/azukari/agent.sock")
    }

    /// How many times the operator was asked for keys, for a change, or for the password.
    pub fn asked_for(&self, what: &str) -> usize {
        self.asked()
            .lines()
            .filter(|line| line.starts_with(what))
            .count()
    }

    pub fn windows(&self) -> usize {
        self.asked_for("Question")
    }

    pub fn asked(&self) -> String {
        read(&self.dir.join("script.asked"))
    }

    pub fn log(&self) -> String {
        read(&self.dir.join(".local/state/azukari/agent.log"))
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

impl Drop for TestHome {
    fn drop(&mut self) {
        let _ = self.run(&["lock"]);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// What a command printed, without the line break.
pub fn said(out: &Output) -> String {
    text(&out.stdout).trim().to_owned()
}

pub fn complained(out: &Output) -> String {
    text(&out.stderr)
}
