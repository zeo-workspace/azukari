//! The agent end to end: real processes, the real socket and real safes.
#![cfg(feature = "test-support")]
#![allow(clippy::unwrap_used, clippy::disallowed_methods)]

mod common;

use common::home::{AZUKARI, PASSWORD, SHOW, TYPED, TestHome, VALUE, complained, said};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn a_command_gets_its_key_after_one_window_and_again_without() {
    let home = TestHome::with_key("once", &["release 0 session", "no"]);
    for _ in 0..2 {
        let out = home.exec(SHOW);
        assert_eq!(said(&out), VALUE, "{}", complained(&out));
    }
    assert_eq!(home.windows(), 1);
    // Another command is another question, and this one is refused.
    let out = home.exec("echo other $KEY");
    assert_eq!((out.status.code(), said(&out)), (Some(2), String::new()));
    assert!(
        complained(&out).contains("\"denied\""),
        "{}",
        complained(&out)
    );
    assert_eq!(home.windows(), 2);

    let status = said(&home.run(&["status"]));
    assert!(status.starts_with("1 secret.\n\nOpen now:"), "{status}");
    assert!(
        status.contains("echo $KEY") && status.contains("Approved now"),
        "{status}"
    );

    // The value and the password are in no log and no question.
    for text in [home.log(), home.asked(), status] {
        assert!(!text.contains(VALUE) && !text.contains(PASSWORD));
    }
}

#[test]
fn a_command_starts_without_the_secret_that_was_left_out() {
    let home = TestHome::with_key("partial", &["release 0 session", "no", "no"]);
    let other = home.add(&["OTHER"], "fixture-other-value-0004");
    let start = |options: &[&str]| {
        let script = "echo ${KEY-none} ${OTHER-none}";
        let mut command = home.command(&[options, &["--", "sh", "-c", script]].concat());
        command.env("OTHER", &other).env("AZUKARI_LOG", "warn");
        command.output().unwrap()
    };
    let out = start(&["--optional", "KEY", "--optional", "OTHER"]);
    assert_eq!(said(&out), format!("{VALUE} none"), "{}", complained(&out));
    assert!(complained(&out).contains("\"left_out\""));
    assert_eq!(home.windows(), 1);
    assert!(
        home.asked().matches("starts_without: Some(true)").count() == 2,
        "{}",
        home.asked()
    );
}

#[test]
fn a_command_that_needs_the_secret_does_not_start_without_it() {
    let home = TestHome::with_key("needed", &["release 0 session"]);
    let other = home.add(&["OTHER"], "fixture-other-value-0004");
    let mut command = home.command(&[
        "--optional",
        "KEY",
        "--env",
        "OTHER",
        "--",
        "sh",
        "-c",
        "echo started",
    ]);
    let out = command.env("OTHER", &other).output().unwrap();
    assert_eq!((out.status.code(), said(&out)), (Some(2), String::new()));
    assert!(complained(&out).contains("\"denied\""));
}

#[test]
fn commands_started_together_share_one_window() {
    let home = TestHome::with_key("together", &["release 0,1,2 session"]);
    let children: Vec<_> = (0..3)
        .map(|n| {
            let script = format!("echo {n} $KEY");
            home.command(&["--env", "KEY", "--", "sh", "-c", &script])
                .spawn()
                .unwrap()
        })
        .collect();
    for (n, child) in children.into_iter().enumerate() {
        assert_eq!(
            said(&child.wait_with_output().unwrap()),
            format!("{n} {VALUE}")
        );
    }
    assert_eq!(home.windows(), 1);
}

/// The operator, 2026-12-27: nine projects of one Zeo asked nine times for the same keys.
#[test]
fn projects_that_open_together_share_one_window() {
    let home = TestHome::with_key("projects", &["release 0,1 session 0,2"]);
    let shared = home.add(&["--shared", "SHARED"], "fixture-shared-value-0005");
    let start = |folder: &str, n: u8| {
        let folder = home.dir.join(folder);
        std::fs::create_dir_all(&folder).unwrap();
        let script = format!("echo {n} $SHARED");
        let mut command = home.command(&["--env", "SHARED", "--", "sh", "-c", &script]);
        command.current_dir(folder).env("SHARED", &shared);
        command.spawn().unwrap()
    };
    let mut children = Vec::new();
    for folder in ["a", "b", "c"] {
        children.extend([start(folder, 1), start(folder, 2)]);
        // Zeo opens one after the other: this is longer than a project alone waits for.
        std::thread::sleep(Duration::from_millis(400));
    }
    let said: Vec<String> = children
        .into_iter()
        .map(|child| said(&child.wait_with_output().unwrap()))
        .collect();
    let given = |n: u8| format!("{n} fixture-shared-value-0005");
    let expected = [&given(1), &given(2), "", "", &given(1), &given(2)];
    assert_eq!(said, expected, "{}", home.asked());
    assert_eq!(home.windows(), 1);
    // The folder that got a yes keeps it, and only that one.
    let again = start("c", 1).wait_with_output().unwrap();
    assert_eq!((common::home::said(&again), home.windows()), (given(1), 1));
}

/// As a project that opens: a server asks at once, and the agent while the password is typed.
#[test]
fn a_command_started_while_the_password_is_typed_shares_the_window() {
    let home = TestHome::with_key("meanwhile", &[]);
    assert!(home.run(&["lock"]).status.success());
    let before = home.asked_for("Open");
    let password = format!("slow password {PASSWORD}");
    home.script(&[&password, "release 0,1 session"]);
    let start = |n: u8| {
        let script = format!("echo {n} $KEY");
        home.command(&["--env", "KEY", "--", "sh", "-c", &script])
            .spawn()
            .unwrap()
    };
    let first = start(1);
    until("the password is asked for", || {
        home.asked_for("Open") == before + 1
    });
    let second = start(2);
    for (n, child) in [(1, first), (2, second)] {
        let out = child.wait_with_output().unwrap();
        assert_eq!(said(&out), format!("{n} {VALUE}"), "{}", complained(&out));
    }
    assert_eq!((home.asked_for("Open"), home.windows()), (before + 1, 1));
}

/// As Zeo starts an agent in a jail: it lists the secrets first, and that waits for the password
/// too, whoever of the two asked for it.
#[test]
fn a_command_that_had_to_list_first_shares_the_window() {
    for list_asks in [false, true] {
        let home = TestHome::with_key(&format!("list-first-{list_asks}"), &[]);
        assert!(home.run(&["lock"]).status.success());
        let before = home.asked_for("Open");
        let password = format!("slow password {PASSWORD}");
        home.script(&[&password, "release 0,1 session"]);
        let start = |n: u8| {
            let script = format!("echo {n} $KEY");
            let args = ["--env", "KEY", "--", "sh", "-c", &script];
            home.command(&args).spawn().unwrap()
        };
        let list = || home.command(&["list", "--json"]).spawn().unwrap();
        let asked = || home.asked_for("Open") == before + 1;
        let (first, listed) = if list_asks {
            let listed = list();
            until("the password is asked for", asked);
            (start(1), listed)
        } else {
            let first = start(1);
            until("the password is asked for", asked);
            (first, list())
        };
        let out = listed.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", complained(&out));
        let second = start(2);
        for (n, child) in [(1, first), (2, second)] {
            let out = child.wait_with_output().unwrap();
            assert_eq!(said(&out), format!("{n} {VALUE}"), "{}", complained(&out));
        }
        assert_eq!((home.asked_for("Open"), home.windows()), (before + 1, 1));
    }
}

#[test]
fn a_yes_that_came_too_late_serves_the_next_try() {
    let home = TestHome::with_key("late", &["slow release 0 session"]);
    let mut first = home
        .command(&["--env", "KEY", "--", "sh", "-c", SHOW])
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    // As an MCP client does with a server that takes too long.
    first.kill().unwrap();
    first.wait().unwrap();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(said(&home.exec(SHOW)), VALUE);
    assert_eq!(home.windows(), 1);
}

/// With a systemd-coredump `core_pattern` an abort would write the values to disk, and a
/// process of the same user could read `/proc/<pid>/mem`.
#[test]
fn azukari_cannot_be_read_while_it_waits_and_the_command_can() {
    let home = TestHome::with_key("hidden", &["slow release 0 session"]);
    let mut child = home
        .command(&["--env", "KEY", "--", "sh", "-c", "sleep 2; echo done"])
        .spawn()
        .unwrap();
    let environ = format!("/proc/{}/environ", child.id());
    std::thread::sleep(Duration::from_millis(1500));
    let waiting = std::fs::read(&environ).map(|bytes| bytes.len());
    std::thread::sleep(Duration::from_millis(2500));
    let running = std::fs::read(&environ).map(|bytes| bytes.len());
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(
        matches!(&waiting, Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied),
        "{waiting:?}"
    );
    assert!(running.is_ok(), "{running:?}");
}

#[test]
fn the_command_does_not_inherit_the_agent_as_a_child() {
    // The safe exists and no agent runs: the exec is what starts it.
    let home = TestHome::with_key("child", &[]);
    assert!(home.run(&["lock"]).status.success());
    home.script(&[TYPED, "release 0 session"]);
    let out = home.exec("read children < /proc/$$/task/$$/children; echo \"[$children] $KEY\"");
    assert_eq!(said(&out), format!("[] {VALUE}"));
}

#[test]
fn lock_ends_the_agent_and_every_approval() {
    let home = TestHome::with_key("lock", &["release 0 session"]);
    assert_eq!(said(&home.exec(SHOW)), VALUE);
    assert!(home.run(&["lock"]).status.success());
    assert!(said(&home.run(&["status"])).starts_with("Closed."));
    // `check` neither starts the agent nor asks.
    let out = home.run(&["check", "--env", "KEY"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(said(&out).contains("safe_closed"), "{}", said(&out));
    home.script(&["password wrong", "no"]);
    let out = home.exec(SHOW);
    assert_eq!((out.status.code(), said(&out)), (Some(2), String::new()));
}

/// The processes that were started with `variable` in their environment and run `program`.
fn running(program: &str, variable: &str) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").unwrap().flatten() {
        let read = |name: &str| std::fs::read(entry.path().join(name)).unwrap_or_default();
        let has = |bytes: &[u8], text: &str| bytes.split(|b| *b == 0).any(|t| t == text.as_bytes());
        if has(&read("cmdline"), program) && has(&read("environ"), variable) {
            found.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    found
}

fn until(what: &str, test: impl Fn() -> bool) {
    for _ in 0..100 {
        if test() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("{what}");
}

/// The agent listens for a locked screen through two programs. They used to stay behind, two
/// more after each lock.
#[test]
fn lock_ends_what_the_agent_started_too() {
    let home = TestHome::with_key("helpers", &[]);
    assert!(home.run(&["lock"]).status.success());
    let bus = format!("unix:path={}", home.dir.join("bus").display());
    let mut daemon = Command::new("/usr/bin/dbus-daemon")
        .args(["--session", "--nofork", "--address", &bus])
        .spawn()
        .unwrap();
    until("the bus starts", || home.dir.join("bus").exists());
    home.script(&[TYPED]);
    let variable = format!("DBUS_SESSION_BUS_ADDRESS={bus}");
    let monitors = || running("/usr/bin/dbus-monitor", &variable).len();
    let mut open = home.command(&["open"]);
    let opened = open.env("DBUS_SESSION_BUS_ADDRESS", &bus).output().unwrap();
    assert!(opened.status.success(), "{}", complained(&opened));
    until("the agent listens", || monitors() > 0);
    assert!(home.run(&["lock"]).status.success());
    let left = std::panic::catch_unwind(|| until("nothing is left", || monitors() == 0));
    daemon.kill().unwrap();
    daemon.wait().unwrap();
    left.unwrap();
}

/// A signal ends the agent without a word: what it started ends all the same.
#[test]
fn a_helper_ends_with_the_one_that_started_it() {
    let sleeper = |parent: &str| format!("{AZUKARI} agent --helper {parent} /bin/sleep 47 & wait");
    let mark = format!("AZUKARI_TEST_MARK={}", std::process::id());
    let (name, value) = mark.split_once('=').unwrap();
    let start = |parent: &str| {
        let mut shell = Command::new("/bin/sh");
        shell.args(["-c", &sleeper(parent)]).env(name, value);
        shell.stderr(Stdio::null()).spawn().unwrap()
    };
    let mut shell = start("$$");
    until("it starts", || !running("/bin/sleep", &mark).is_empty());
    shell.kill().unwrap();
    shell.wait().unwrap();
    until("it ends", || running("/bin/sleep", &mark).is_empty());
    // One whose agent is already gone does not start at all.
    let mut shell = start("1");
    assert!(shell.wait().unwrap().success());
    assert_eq!(running("/bin/sleep", &mark), Vec::<String>::new());
}

/// What an operator's script does: the next command right after the lock.
#[test]
fn a_command_right_after_lock_finds_a_new_agent() {
    let home = TestHome::with_key("relock", &[]);
    home.script(&[TYPED]);
    for _ in 0..8 {
        assert!(home.run(&["lock"]).status.success());
        let status = home.run(&["status"]);
        assert!(said(&status).starts_with("Closed."), "{status:?}");
        let open = home.run(&["open"]);
        assert!(open.status.success(), "{}", complained(&open));
    }
}

#[test]
fn agents_started_at_the_same_moment_end_up_as_one() {
    let home = TestHome::with_key("race", &[]);
    assert!(home.run(&["lock"]).status.success());
    let before = home.asked_for("Open");
    home.script(&[TYPED, "release 0 session"]);
    let started = Instant::now();
    let children: Vec<_> = (0..6)
        .map(|_| {
            home.command(&["--env", "KEY", "--", "sh", "-c", SHOW])
                .spawn()
                .unwrap()
        })
        .collect();
    for child in children {
        assert_eq!(said(&child.wait_with_output().unwrap()), VALUE);
    }
    assert_eq!((home.windows(), home.asked_for("Open") - before), (1, 1));
    assert!(started.elapsed() < Duration::from_secs(20));
}
