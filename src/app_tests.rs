use super::*;
use crate::log::{Level, Logger, MemorySink};
use crate::store::InMemorySecretStore;

fn outcome(mode: Mode, vars: &[(&str, &str)]) -> (Outcome, Vec<u8>) {
    let logger = Logger::new(Level::Off, Box::new(MemorySink::default()));
    let mut stdout = Vec::new();
    let store = InMemorySecretStore::new();
    let env = crate::test_util::env(vars);
    let outcome = run(mode, env, &store, &logger, &mut stdout);
    (outcome, stdout)
}

#[test]
fn an_exec_plan_comes_back_without_running_anything() {
    let mode = Mode::Exec {
        names: vec![],
        optional: vec![],
        fds: vec![],
        command: vec!["server".into()],
    };
    let (outcome, stdout) = outcome(mode, &[("PATH", "/usr/bin")]);
    assert!(
        matches!(outcome, Outcome::Exec(ref plan) if plan.program == "server"),
        "{outcome:?}"
    );
    assert_eq!(stdout, b"");
}

#[test]
fn a_report_with_a_problem_is_printed_and_exits_2() {
    for (vars, code) in [(&[][..], 0), (&[("A", "[azukari:zzzzzzzz]")][..], 2)] {
        let mode = Mode::Check {
            json: true,
            names: vec![],
            files: vec![],
        };
        let (outcome, stdout) = outcome(mode, vars);
        assert!(
            matches!(outcome, Outcome::Exit(c) if c == code),
            "{outcome:?}"
        );
        assert!(stdout.starts_with(b"{"));
    }
}

/// The help is the only place that lists every command.
#[test]
fn the_help_names_every_command_and_fits_a_terminal() {
    for command in [
        "check", "get", "import", "init", "open", "lock", "status", "list", "add", "edit", "rm",
    ] {
        let named = HELP
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| word == command);
        assert!(named, "{command}");
    }
    for line in HELP.lines() {
        assert!(line.chars().count() <= 90, "{line}");
    }
}
