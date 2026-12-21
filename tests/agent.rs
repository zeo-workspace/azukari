//! The agent end to end: real processes, the real socket and the real safe. Only the
//! operator is scripted (`fixture::Script`).
#![cfg(feature = "test-support")]
#![allow(clippy::unwrap_used, clippy::disallowed_methods)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const AZUKARI: &str = env!("CARGO_BIN_EXE_azukari-memstore");
const VALUE: &str = "fixture-agent-value-0003";
const PASSWORD: &str = "fixture-safe-password";

/// A home of its own, with its own agent, which `Drop` ends.
struct Home(PathBuf);

impl Home {
    fn new(name: &str, script: &[&str]) -> Self {
        let dir = std::env::temp_dir().join(format!("azk-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("run")).unwrap();
        let home = Self(dir);
        home.script(script);
        home
    }

    /// A safe that holds `svc/key` and is open.
    fn with_key(name: &str, script: &[&str]) -> Self {
        let mut all = vec!["password fixture-safe-password"];
        all.extend(script);
        let home = Self::new(name, &all);
        let init = home.run(&["init"]);
        // Under a deep temporary folder the socket's address is too long (108 bytes).
        assert!(init.status.success(), "{}", text(&init.stderr));
        assert!(home.add("secret://svc/key", VALUE).status.success());
        home
    }

    fn script(&self, lines: &[&str]) {
        std::fs::write(self.0.join("script"), lines.join("\n")).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(AZUKARI);
        command
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.0)
            .env("XDG_RUNTIME_DIR", self.0.join("run"))
            .env("AZUKARI_TEST_SCRIPT", self.0.join("script"))
            .env("KEY", "secret://svc/key")
            .current_dir(&self.0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn add(&self, reference: &str, value: &str) -> Output {
        let mut child = self
            .command(&["add", "--stdin", reference])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{value}").unwrap();
        drop(stdin);
        child.wait_with_output().unwrap()
    }

    /// Starts `sh -c SCRIPT` with KEY resolved.
    fn exec(&self, script: &str) -> Output {
        self.run(&["--env", "KEY", "--", "sh", "-c", script])
    }

    fn windows(&self) -> usize {
        self.asked().matches("Question").count()
    }

    fn asked(&self) -> String {
        std::fs::read_to_string(self.0.join("script.asked")).unwrap_or_default()
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.0.join(".local/state/azukari/agent.log")).unwrap_or_default()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = self.run(&["lock"]);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

const SHOW: &str = "echo $KEY";

#[test]
fn a_command_gets_its_key_after_one_window_and_again_without() {
    let home = Home::with_key("once", &["release 0 session", "no"]);
    for _ in 0..2 {
        let out = home.exec(SHOW);
        assert_eq!(text(&out.stdout), VALUE, "{}", text(&out.stderr));
    }
    assert_eq!(home.windows(), 1);
    // Another command is another question, and this one is refused.
    let out = home.exec("echo other $KEY");
    assert_eq!(
        (out.status.code(), text(&out.stdout)),
        (Some(2), String::new())
    );
    assert!(
        text(&out.stderr).contains("\"denied\""),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(home.windows(), 2);

    let status = text(&home.run(&["status"]).stdout);
    assert!(status.starts_with("Open: 1 secrets"), "{status}");
    assert!(status.contains("echo $KEY") && status.contains("secret://svc/key"));

    // The value and the password are in no log and no question.
    for text in [home.log(), home.asked(), status] {
        assert!(!text.contains(VALUE) && !text.contains(PASSWORD));
    }
}

#[test]
fn commands_started_together_share_one_window() {
    let home = Home::with_key("together", &["release 0,1,2 session"]);
    let children: Vec<_> = (0..3)
        .map(|n| {
            let script = format!("echo {n} $KEY");
            home.command(&["--env", "KEY", "--", "sh", "-c", &script])
                .spawn()
                .unwrap()
        })
        .collect();
    for (n, child) in children.into_iter().enumerate() {
        let out = child.wait_with_output().unwrap();
        assert_eq!(text(&out.stdout), format!("{n} {VALUE}"));
    }
    assert_eq!(home.windows(), 1);
}

#[test]
fn a_yes_that_came_too_late_serves_the_next_try() {
    let home = Home::with_key("late", &["slow release 0 session"]);
    let mut first = home
        .command(&["--env", "KEY", "--", "sh", "-c", SHOW])
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    // As an MCP client does with a server that takes too long.
    first.kill().unwrap();
    first.wait().unwrap();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(text(&home.exec(SHOW).stdout), VALUE);
    assert_eq!(home.windows(), 1);
}

#[test]
fn another_program_gets_nothing() {
    let home = Home::with_key("other", &["release 0 session"]);
    assert_eq!(text(&home.exec(SHOW).stdout), VALUE);
    // This test, speaking the protocol, in the same session and folder as the command.
    let mut stream = UnixStream::connect(home.0.join("run/azukari/agent.sock")).unwrap();
    writeln!(
        stream,
        r#"{{"v":1,"op":"release","refs":["secret://svc/key"]}}"#
    )
    .unwrap();
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).unwrap();
    assert!(
        reply.contains("not_azukari") && !reply.contains(VALUE),
        "{reply}"
    );
}

/// A process may connect, become azukari, and leave the socket to a child that speaks in
/// its place. The kernel names the sender of each message, so the child is seen.
#[test]
fn a_socket_opened_by_azukari_and_used_by_another_gets_nothing() {
    assert!(
        Path::new("/usr/bin/python3").exists(),
        "this test needs python3"
    );
    let home = Home::with_key("handed", &["release 0 session"]);
    assert_eq!(text(&home.exec(SHOW).stdout), VALUE);
    let script = r#"
import os, socket, sys
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.settimeout(5)
r, w = os.pipe()
if os.fork():
    os.execv(sys.argv[2], [sys.argv[2], "--env", "KEY", "--", "sleep", "3"])
import time; time.sleep(0.5)
s.sendall(b'{"v":1,"op":"release","refs":["secret://svc/key"]}\n')
print(s.recv(4096).decode())
"#;
    let out = Command::new("/usr/bin/python3")
        .args(["-c", script])
        .arg(home.0.join("run/azukari/agent.sock"))
        .arg(AZUKARI)
        .env_clear()
        .env("HOME", &home.0)
        .env("XDG_RUNTIME_DIR", home.0.join("run"))
        .env("AZUKARI_TEST_SCRIPT", home.0.join("script"))
        .env("KEY", "secret://svc/key")
        .env("PATH", "/usr/bin:/bin")
        .output()
        .unwrap();
    let said = text(&out.stdout);
    assert!(
        said.contains("not_azukari") && !said.contains(VALUE),
        "{said}"
    );
}

/// A process may say everything beforehand, become azukari, and leave the answer to a
/// child: the kernel names it as the sender of both messages. So what it must send in the
/// end is not known before it was looked at.
#[test]
fn a_confirmation_sent_beforehand_gets_nothing() {
    let home = Home::with_key("beforehand", &["release 0 session"]);
    assert_eq!(text(&home.exec(SHOW).stdout), VALUE);
    let script = r#"
import os, signal, socket, struct, sys, time
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.settimeout(5)
agent = struct.unpack("3i", s.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))[0]
s.close(); time.sleep(0.2)
# Nothing is read until this process has become another.
os.kill(agent, signal.SIGSTOP)
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.settimeout(5)
# As long as one read of the agent, so that the next message is not seen beside it.
s.sendall(b'{"v":1,"op":"release","refs":["secret://svc/key"]}'.ljust(4095) + b"\n")
s.sendall(b"go\n")
if os.fork():
    os.execv(sys.argv[2], [sys.argv[2], "--env", "KEY", "--", "sh", "-c", "echo $KEY"])
time.sleep(0.5); os.kill(agent, signal.SIGCONT)
said = b""
try:
    while part := s.recv(4096): said += part
except OSError: pass
print("child read:", said.decode(), file=sys.stderr)
"#;
    let out = Command::new("/usr/bin/python3")
        .args(["-c", script])
        .arg(home.0.join("run/azukari/agent.sock"))
        .arg(AZUKARI)
        .env_clear()
        .env("HOME", &home.0)
        .env("XDG_RUNTIME_DIR", home.0.join("run"))
        .env("AZUKARI_TEST_SCRIPT", home.0.join("script"))
        .env("KEY", "secret://svc/key")
        .env("PATH", "/usr/bin:/bin")
        .current_dir(&home.0)
        .output()
        .unwrap();
    // The command that was approved prints its key on stdout, as it should.
    let read = text(&out.stderr);
    assert!(
        read.contains("child read: seen") && !read.contains(VALUE),
        "{read}"
    );
}

#[test]
fn the_command_does_not_inherit_the_agent_as_a_child() {
    // The safe exists and no agent runs: the exec is what starts it.
    let home = Home::with_key("child", &[]);
    assert!(home.run(&["lock"]).status.success());
    home.script(&["password fixture-safe-password", "release 0 session"]);
    let out = home.exec("read children < /proc/$$/task/$$/children; echo \"[$children] $KEY\"");
    assert_eq!(text(&out.stdout), format!("[] {VALUE}"));
}

#[test]
fn lock_ends_the_agent_and_every_approval() {
    let home = Home::with_key("lock", &["release 0 session"]);
    assert_eq!(text(&home.exec(SHOW).stdout), VALUE);
    assert!(home.run(&["lock"]).status.success());
    assert!(text(&home.run(&["status"]).stdout).starts_with("Closed."));
    // `check` neither starts the agent nor asks.
    let out = home.run(&["check", "--env", "KEY"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        text(&out.stdout).contains("safe_closed"),
        "{}",
        text(&out.stdout)
    );
    home.script(&["password wrong", "no"]);
    let out = home.exec(SHOW);
    assert_eq!(
        (out.status.code(), text(&out.stdout)),
        (Some(2), String::new())
    );
}

/// The security review of 0.3: the script stays the same, and the `PATH` decides what
/// runs it.
#[test]
fn another_interpreter_for_the_same_script_asks_again() {
    let home = Home::with_key("interpreter", &["release 0 session", "no"]);
    let runnable = |path: &Path, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let folder = |name: &str| home.0.join(name).display().to_string();
    runnable(&home.0.join("bin/tool"), "#!/usr/bin/env runner\n");
    runnable(&home.0.join("bin/runner"), "#!/bin/sh\necho good $KEY\n");
    runnable(&home.0.join("evil/runner"), "#!/bin/sh\necho evil $KEY\n");
    let run = |path: String| {
        let out = home
            .command(&["--env", "KEY", "--", "tool"])
            .env("PATH", path + ":/usr/bin:/bin")
            .output()
            .unwrap();
        text(&out.stdout)
    };
    for _ in 0..2 {
        assert_eq!(run(folder("bin")), format!("good {VALUE}"));
    }
    assert_eq!(home.windows(), 1);
    assert_eq!(run(folder("evil") + ":" + &folder("bin")), "");
    assert_eq!(home.windows(), 2);
    // The window named what would have run.
    assert!(home.asked().contains(&folder("evil/runner")));
}

/// After an upgrade the agent is still the old one, and says to lock it.
#[test]
fn another_build_of_azukari_can_lock_and_do_nothing_else() {
    let home = Home::with_key("upgrade", &[]);
    let copy = home.0.join("azukari");
    std::fs::copy(AZUKARI, &copy).unwrap();
    let run = |word: &str| {
        let mut command = home.command(&[word]);
        let envs: Vec<_> = command
            .get_envs()
            .filter_map(|(name, value)| Some((name.to_owned(), value?.to_owned())))
            .collect();
        command = Command::new(&copy);
        command.arg(word).env_clear().envs(envs).output().unwrap()
    };
    let refused = run("status");
    assert!(
        text(&refused.stderr).contains("azukari lock"),
        "{refused:?}"
    );
    assert!(run("lock").status.success());
    assert!(text(&run("status").stdout).starts_with("Closed."));
}

/// What an operator's script does: the next command right after the lock.
#[test]
fn a_command_right_after_lock_finds_a_new_agent() {
    let home = Home::with_key("relock", &[]);
    home.script(&["password fixture-safe-password"]);
    for _ in 0..8 {
        assert!(home.run(&["lock"]).status.success());
        let status = home.run(&["status"]);
        assert!(text(&status.stdout).starts_with("Closed."), "{status:?}");
        let open = home.run(&["open"]);
        assert!(open.status.success(), "{}", text(&open.stderr));
    }
}

#[test]
fn what_the_safe_lacks_still_comes_from_the_keyring() {
    let home = Home::with_key("keyring", &[]);
    let out = home
        .command(&["--env", "KEY", "--", "sh", "-c", SHOW])
        .env("KEY", "secret://figma/api-key")
        .output()
        .unwrap();
    assert_eq!(text(&out.stdout), "fixture-figma-value-0001");
    assert_eq!(home.windows(), 0);
}

#[test]
fn import_moves_keys_into_the_safe_without_a_window() {
    let home = Home::with_key("import", &[]);
    let file = home.0.join("secrets");
    std::fs::write(&file, "GITHUB_TOKEN=fixture-import-value-0004\nOTHER=1\n").unwrap();
    let out = home.run(&["import", "--apply", "secrets"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let now = std::fs::read_to_string(&file).unwrap();
    assert!(
        now.starts_with("GITHUB_TOKEN=secret://") && now.ends_with("\nOTHER=1\n"),
        "{now}"
    );
    assert_eq!(home.windows(), 0);
    assert!(text(&home.run(&["status"]).stdout).starts_with("Open: 2 secrets"));
}

#[test]
fn agents_started_at_the_same_moment_end_up_as_one() {
    let home = Home::with_key("race", &[]);
    assert!(home.run(&["lock"]).status.success());
    home.script(&["password fixture-safe-password", "release 0 session"]);
    let started = Instant::now();
    let children: Vec<_> = (0..6)
        .map(|_| {
            home.command(&["--env", "KEY", "--", "sh", "-c", SHOW])
                .spawn()
                .unwrap()
        })
        .collect();
    for child in children {
        assert_eq!(text(&child.wait_with_output().unwrap().stdout), VALUE);
    }
    assert_eq!(
        (home.windows(), home.asked().matches("Open").count()),
        (1, 1)
    );
    assert!(started.elapsed() < Duration::from_secs(20));
}
