//! Programs that try to get a value the operator gave to another.
#![cfg(feature = "test-support")]
#![allow(clippy::unwrap_used, clippy::disallowed_methods)]

mod common;

use common::home::{AZUKARI, SHOW, TestHome, VALUE, complained, said};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Output};

/// A home where `KEY` is approved for `sh -c SHOW`, for the session.
fn approved(name: &str) -> TestHome {
    let home = TestHome::with_key(name, &["release 0 session"]);
    let out = home.exec(SHOW);
    assert_eq!(said(&out), VALUE, "{}", complained(&out));
    home
}

/// Runs `script` with the socket, azukari and the reference as its arguments.
fn python(home: &TestHome, script: &str) -> Output {
    let python = "/usr/bin/python3";
    assert!(Path::new(python).exists(), "this test needs python3");
    let mut command = Command::new(python);
    command.args(["-c", script]);
    command.arg(home.socket()).arg(AZUKARI).arg(&home.key);
    home.dress(&mut command);
    command.output().unwrap()
}

#[test]
fn another_program_gets_nothing() {
    let home = approved("other");
    // This test, speaking the protocol, in the same session and folder as the command.
    let mut stream = UnixStream::connect(home.socket()).unwrap();
    writeln!(stream, r#"{{"v":2}}"#).unwrap();
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).unwrap();
    assert!(reply.contains("not_azukari"), "{reply}");
}

/// Runs `script` until its greeting got through. The azukari that the process became greets
/// too, and hides itself right after: when the agent looks at it a moment later, the
/// impostor is refused at once, which is right but proves less.
fn past_the_greeting(home: &TestHome, script: &str) -> String {
    let script = IMPOSTOR.to_owned() + script;
    for _ in 0..20 {
        let read = said(&python(home, &script));
        assert!(!read.contains(VALUE), "{read}");
        if read.contains("child read: seen ") {
            return read;
        }
        assert!(
            read.contains("not_azukari") || read.contains("unknown_peer"),
            "{read}"
        );
    }
    panic!("the greeting never got through");
}

/// The start of each script below: a connection, and what the child says in the place of
/// the azukari its parent became.
const IMPOSTOR: &str = r#"
import json, os, signal, socket, struct, sys, time
def connect():
    s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.settimeout(5)
    return s
def heard(s):
    try: return s.recv(4096).decode()
    except OSError as e: return repr(e)
def become(*args):
    os.execv(sys.argv[2], [sys.argv[2], *args])
def stopped(s):
    "Closes s, and stops the agent: it reads nothing until SIGCONT."
    agent = struct.unpack("3i", s.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))[0]
    s.close(); time.sleep(0.2); os.kill(agent, signal.SIGSTOP)
    tasks = f"/proc/{agent}/task"
    while any(open(f"{tasks}/{t}/stat").read().rsplit(")", 1)[1].split()[0] != "T" for t in os.listdir(tasks)):
        time.sleep(0.01)
    return agent
HELLO = json.dumps({"v": 2}).encode()
CALL = json.dumps({"op": "release", "refs": [sys.argv[3]]}).encode()
s = connect()
"#;

/// A process may connect, become azukari, and leave the socket to a child that speaks in
/// its place. The kernel names the sender of each message, so the child is seen.
#[test]
fn a_socket_opened_by_azukari_and_used_by_another_gets_nothing() {
    let home = approved("handed");
    let script = r#"
if os.fork(): become("--env", "KEY", "--", "sleep", "3")
time.sleep(0.5)
s.sendall(HELLO + b"\n")
print("child read:", heard(s))
"#;
    let read = said(&python(&home, &(IMPOSTOR.to_owned() + script)));
    assert!(
        read.contains("not_azukari") && !read.contains(VALUE),
        "{read}"
    );
}

/// A process may greet, become azukari, and leave the rest to a child: the kernel names it
/// as the sender of the greeting, and it is azukari by the time it is looked at. Every line
/// after that must come from it too.
#[test]
fn a_greeting_sent_beforehand_does_not_let_a_child_ask() {
    let home = approved("beforehand");
    // Nothing is read until this process has become another.
    let script = r#"
agent = stopped(s)
s = connect()
s.sendall(HELLO + b"\n")
if os.fork(): become("--env", "KEY", "--", "sleep", "3")
time.sleep(0.5); os.kill(agent, signal.SIGCONT)
seen = heard(s)
print("child read:", seen)
s.sendall(seen.replace("seen", "go").encode())
print("then:", heard(s))
try: s.sendall(CALL + b"\n")
except OSError: pass
print("then:", heard(s))
"#;
    let read = past_the_greeting(&home, script);
    assert!(read.contains("bad_request"), "{read}");
}

/// The same with everything said beforehand, the word guessed: nothing is served out of
/// turn.
#[test]
fn a_whole_talk_sent_beforehand_gets_nothing() {
    let home = approved("whole");
    let script = r#"
agent = stopped(s)
s = connect()
# As long as one read of the agent, so that the next message is not seen beside it.
s.sendall(HELLO.ljust(4095) + b"\n")
s.sendall((b"go " + b"0" * 32).ljust(4095) + b"\n")
s.sendall(CALL + b"\n")
if os.fork(): become("--env", "KEY", "--", "sleep", "3")
time.sleep(0.5); os.kill(agent, signal.SIGCONT)
said = heard(s)
while "Error" not in said[-40:] and (part := heard(s)): said += part
print("child read:", said)
"#;
    let read = past_the_greeting(&home, script);
    assert!(read.contains("bad_request"), "{read}");
}

/// The security review of 0.3: the script stays the same, and the `PATH` decides what
/// runs it.
#[test]
fn another_interpreter_for_the_same_script_asks_again() {
    let home = TestHome::with_key("interpreter", &["release 0 session", "no"]);
    let runnable = |path: &Path, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let folder = |name: &str| home.dir.join(name).display().to_string();
    runnable(&home.dir.join("bin/tool"), "#!/usr/bin/env runner\n");
    runnable(&home.dir.join("bin/runner"), "#!/bin/sh\necho good $KEY\n");
    runnable(&home.dir.join("evil/runner"), "#!/bin/sh\necho evil $KEY\n");
    let run = |path: String| {
        said(
            &home
                .command(&["--env", "KEY", "--", "tool"])
                .env("PATH", path + ":/usr/bin:/bin")
                .output()
                .unwrap(),
        )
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
    let home = TestHome::with_key("upgrade", &[]);
    let copy = home.dir.join("azukari");
    std::fs::copy(AZUKARI, &copy).unwrap();
    let run = |word: &str| {
        let mut command = Command::new(&copy);
        command.arg(word);
        home.dress(&mut command);
        command.output().unwrap()
    };
    let refused = run("status");
    assert!(complained(&refused).contains("azukari lock"), "{refused:?}");
    assert!(run("lock").status.success());
    assert!(said(&run("status")).starts_with("Closed."));
}
