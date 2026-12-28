//! `azukari tui` in a real terminal (a pty that python3 opens), and `azukari attach` from an
//! application. The scripted operator is what a window would be: when a test's script has
//! no line left, no window may open.
#![cfg(feature = "test-support")]
#![allow(clippy::unwrap_used, clippy::disallowed_methods)]

mod common;

use common::home::{AZUKARI, PASSWORD, SHOW, TYPED, TestHome, VALUE, complained, said};
use serde_json::json;
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

/// Runs azukari in a terminal of 100 by 30. Each step waits for a text on the screen, and a
/// moment, then types. Prints what came from the terminal, and exits as azukari did.
const TERMINAL: &str = r#"
import fcntl, json, os, pty, re, select, struct, sys, termios, time
binary, steps, folder = sys.argv[1], json.loads(sys.argv[2]), sys.argv[3]
pid, fd = pty.fork()
if pid == 0: os.execv(binary, [binary, "tui", *json.loads(sys.argv[4])])
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("4H", 30, 100, 0, 0))
everything = new = ""
def read(wait):
    global everything, new
    if not select.select([fd], [], [], wait)[0]: return True
    try: text = os.read(fd, 65536).decode(errors="replace")
    except OSError: return False
    everything += text; new += text
    return True
for number, (expected, pause, keys) in enumerate(steps):
    until = time.time() + 20
    while expected not in re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", new):
        if time.time() > until or not read(0.2):
            print(everything); sys.exit(f"step {number}: no {expected!r}")
    until = time.time() + pause
    while time.time() < until: read(0.05)
    new = ""
    os.write(fd, keys.encode())
    open(f"{folder}/step-{number}", "w").close()
while read(1): pass
print(everything)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
"#;

/// Longer than the moment in which no key counts.
const CALM: f32 = 1.2;

fn python(home: &TestHome, script: &str) -> Command {
    let python = "/usr/bin/python3";
    assert!(Path::new(python).exists(), "this test needs python3");
    let mut command = Command::new(python);
    command.args(["-c", script, AZUKARI]);
    home.dress(&mut command);
    command
}

fn terminal(home: &TestHome, args: &[&str], steps: &[(&str, f32, &str)]) -> Child {
    python(home, TERMINAL)
        .arg(json!(steps).to_string())
        .arg(&home.dir)
        .arg(json!(args).to_string())
        .spawn()
        .unwrap()
}

/// Until the terminal has done that step.
fn wait_for(home: &TestHome, step: usize) {
    let started = Instant::now();
    while !home.dir.join(format!("step-{step}")).exists() {
        assert!(started.elapsed() < Duration::from_secs(20), "step {step}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn finish(child: Child) -> String {
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}\n{}", said(&out), complained(&out));
    said(&out)
}

#[test]
fn a_safe_is_made_and_filled_without_one_window() {
    let home = TestHome::new("tui-new", &[]);
    let password = format!("{PASSWORD}\r");
    let value = format!("CF_TOKEN\t\x1b[200~{VALUE}\n\x1b[201~\tCloudflare\x13");
    let screen = finish(terminal(
        &home,
        &[],
        &[
            ("There is no safe yet", 0.0, &password),
            ("The same password again", 0.0, &password),
            ("Nothing yet", 0.0, "a"),
            ("New secret", 0.0, &value),
            // The project gets a safe of its own, whose key goes under the password.
            ("To make the safe of a new project", CALM, &password),
            ("Stored. Its reference: [azukari:CF_TOKEN:", 0.0, "q"),
        ],
    ));
    assert!(!screen.contains(VALUE) && !screen.contains(PASSWORD));
    // The terminal is left as it was found.
    assert!(screen.ends_with("\x1b[?1049l"), "{screen:?}");
    let list = said(&home.run(&["list"]));
    assert!(list.contains("Cloudflare"), "{list}");
    assert_eq!(home.asked(), "");
}

#[test]
fn what_other_commands_ask_for_is_answered_in_the_terminal() {
    let home = TestHome::with_key("tui-answers", &[]);
    let password = format!("{PASSWORD}\r");
    let asked = home.asked();
    let screen = terminal(
        &home,
        &["--answer-all"],
        &[
            ("Password:", 0.0, "wrong\r"),
            ("Wrong password.", 0.0, &password),
            ("KEY", 0.0, ""),
            // The first one comes too early to count.
            ("asks for a secret", 0.0, "r"),
            ("r release 1", CALM, "r"),
            ("a add", 0.0, "q"),
        ],
    );
    wait_for(&home, 2);
    let out = home.exec(SHOW);
    assert_eq!(said(&out), VALUE, "{}", complained(&out));
    let screen = finish(screen);
    assert!(screen.contains("echo $KEY") && !screen.contains(VALUE));
    assert_eq!(home.asked(), asked, "no window was opened");
    // It is approved for the session, and the interface is not needed any more.
    assert_eq!(said(&home.exec(SHOW)), VALUE);
}

/// A program that runs `azukari tui` in a terminal of its own answers nothing: it does not
/// have the password.
#[test]
fn without_the_password_windows_are_still_used() {
    let home = TestHome::with_key("tui-closed", &["release 0 session"]);
    let steps = [("Password:", 0.0, "guess\r"), ("Wrong password.", 0.0, "")];
    let mut child = terminal(&home, &["--answer-all"], &steps);
    wait_for(&home, 1);
    assert_eq!(said(&home.exec(SHOW)), VALUE);
    assert_eq!(home.windows(), 1);
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn locking_from_elsewhere_closes_the_interface_too() {
    let home = TestHome::with_key("tui-lock", &[]);
    let password = format!("{PASSWORD}\r");
    let child = terminal(
        &home,
        &[],
        &[
            ("Password:", 0.0, &password),
            ("[azukari:KEY:", 1.0, ""),
            ("The safe is closed.", 0.0, &password),
            ("[azukari:KEY:", 0.0, "\x03"),
        ],
    );
    wait_for(&home, 1);
    assert!(home.run(&["lock"]).status.success());
    finish(child);
}

#[test]
fn it_needs_a_terminal() {
    let home = TestHome::new("tui-pipe", &[]);
    let out = home.run(&["tui"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(complained(&out).contains("needs a terminal"));
}

/// An application in a session of its own: it attaches, starts a command, and answers.
const APPLICATION: &str = r#"
import json, os, pty, subprocess, sys
binary, result = sys.argv[1], sys.argv[2]
pid, fd = pty.fork()
if pid:
    try:
        while os.read(fd, 4096): pass
    except OSError: pass
    sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
P = subprocess.PIPE
said = {}
# A shell between the two: a program the application runs, not the application.
other = subprocess.run(["sh", "-c", f"{binary} attach; exit $?"], stdin=P, stdout=P, stderr=P)
said["other"] = [other.returncode, other.stdout.decode(), other.stderr.decode()]
seat = subprocess.Popen([binary, "attach"], stdin=P, stdout=P, text=True)
said["first"] = json.loads(seat.stdout.readline())
def answer(text):
    ask = json.loads(seat.stdout.readline())["ask"]
    answer = {"answer": {"n": ask["n"], "answer": text}}
    seat.stdin.write(json.dumps(answer) + "\n"); seat.stdin.flush()
    return ask
def run(script):
    return subprocess.Popen([binary, "--env", "KEY", "--", "sh", "-c", script], stdout=P, stderr=P, text=True)
one = run("echo $KEY")
said["ask"] = answer({"release": {"items": [0], "lasts": "session"}})
said["one"] = one.communicate()[0]
two = run("echo two $KEY")
answer({"release": {"items": [], "lasts": "session"}})
said["two"] = two.communicate()[1]
# Not an answer: the seat is over.
seat.stdin.write(json.dumps({"call": {"n": 1, "call": {"op": "list"}}}) + "\n"); seat.stdin.flush()
said["rest"] = seat.stdout.read()
said["end"] = seat.wait()
json.dump(said, open(result, "w"))
"#;

#[test]
fn an_application_answers_for_what_it_starts() {
    let home = TestHome::with_key("attach", &[]);
    // A closed safe, as at the start of the day.
    assert!(home.run(&["lock"]).status.success());
    home.script(&[TYPED]);
    let result = home.dir.join("result");
    let out = python(&home, APPLICATION).arg(&result).output().unwrap();
    assert!(out.status.success(), "{}{}", said(&out), complained(&out));
    let text = std::fs::read_to_string(&result).unwrap();
    let heard: serde_json::Value = serde_json::from_str(&text).unwrap();
    let words = |name: &str| heard[name].to_string();
    assert_eq!(heard["other"][0], 2, "{heard}");
    assert!(
        words("other").contains("only the application itself"),
        "{heard}"
    );
    assert_eq!(heard["first"], json!({"attached": true}));
    let item = &heard["ask"]["question"]["release"]["items"][0];
    assert_eq!(item["variable"], "KEY", "{heard}");
    assert_eq!(heard["one"], format!("{VALUE}\n"));
    assert!(words("two").contains("denied"), "{heard}");
    assert_eq!((words("rest"), words("end")), ("\"\"".into(), "0".into()));
    // What the application heard never held a value or the password.
    assert!(!words("ask").contains(VALUE) && !text.contains(PASSWORD));
    assert_eq!(home.windows(), 0);
    // One password for the safe and for the application, and only with the first question.
    assert_eq!(home.asked_for("Attach"), 0, "{}", home.asked());
    let asked = home.asked();
    let last = asked.lines().last().unwrap();
    assert!(last.contains("attaches: Some"), "{asked}");
    assert_eq!(
        home.asked_for("Open"),
        2,
        "one to add the key, one now: {asked}"
    );
}

/// An application with two projects, each of which starts the same command.
const TWO_PROJECTS: &str = r#"
import json, os, pty, signal, subprocess, sys
signal.alarm(30)
binary, result, folders = sys.argv[1], sys.argv[2], sys.argv[3:]
pid, fd = pty.fork()
if pid:
    try:
        while os.read(fd, 4096): pass
    except OSError: pass
    sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
P = subprocess.PIPE
seat = subprocess.Popen([binary, "attach"] + folders, stdin=P, stdout=P, text=True)
seat.stdout.readline()
def start(folder):
    os.makedirs(folder, exist_ok=True)
    line = [binary, "--env", "SHARED", "--", "sh", "-c", "echo $SHARED"]
    return subprocess.Popen(line, stdout=P, stderr=P, text=True, cwd=folder)
running = [start("one"), start("two")]
questions = []
while any(one.poll() is None for one in running) and len(questions) < 2:
    ask = json.loads(seat.stdout.readline())["ask"]
    questions.append(ask["question"]["release"])
    yes = {"items": [0], "lasts": "session"}
    if "folders" in questions[-1]: yes["folders"] = [1]
    line = {"answer": {"n": ask["n"], "answer": {"release": yes}}}
    seat.stdin.write(json.dumps(line) + "\n"); seat.stdin.flush()
    if "folders" in questions[-1]: break
said = [one.communicate()[0].strip() for one in running]
json.dump({"questions": questions, "said": said}, open(result, "w"))
"#;

/// Zeo 0.68.0 does not say that it can show several folders: it gets a question for each, as
/// before.
#[test]
fn only_an_application_that_can_gets_one_question_about_two_folders() {
    const SHARED: &str = "fixture-shared-value-0006";
    for (option, asked, first) in [(None, 2, SHARED), (Some("--folders"), 1, "")] {
        // The first question brings the password that lets the application ask.
        let home = TestHome::with_key(&format!("two-projects-{asked}"), &[TYPED]);
        let shared = home.add(&["--shared", "SHARED"], SHARED);
        let result = home.dir.join("result");
        let mut command = python(&home, TWO_PROJECTS);
        command.arg(&result).args(option).env("SHARED", &shared);
        let out = command.output().unwrap();
        assert!(out.status.success(), "{}{}", said(&out), complained(&out));
        let text = std::fs::read_to_string(&result).unwrap();
        let heard: serde_json::Value = serde_json::from_str(&text).unwrap();
        let questions = heard["questions"].as_array().unwrap();
        assert_eq!(questions.len(), asked, "{heard}");
        let folder = |one: &serde_json::Value| one["folder"].as_str().unwrap().to_owned();
        if option.is_none() {
            // Both started at once, so either can be the first.
            let mut of_each: Vec<String> = questions.iter().map(folder).collect();
            of_each.sort();
            assert!(of_each[0].ends_with("/one"), "{heard}");
            assert!(of_each[1].ends_with("/two"), "{heard}");
            assert_eq!(questions[0].get("folders"), None);
        } else {
            assert!(folder(&questions[0]).ends_with("/one"), "{heard}");
            let folders = questions[0]["folders"].as_array().unwrap();
            assert_eq!((folders.len(), &folders[1]["items"]), (2, &json!([0])));
        }
        assert_eq!(heard["said"], json!([first, SHARED]), "{heard}");
        assert_eq!(home.windows(), 0);
    }
}
