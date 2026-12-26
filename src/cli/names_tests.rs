use super::super::tests::{args, mode, usage};
use super::super::{Mode, UsageError};

#[test]
fn an_optional_variable_is_resolved_like_the_others() {
    assert_eq!(
        mode(&[
            "--env",
            "A",
            "--optional",
            "B",
            "--optional=C",
            "--",
            "server"
        ]),
        Mode::Exec {
            names: args(&["A", "B", "C"]),
            optional: args(&["B", "C"]),
            fds: Vec::new(),
            command: args(&["server"]),
        }
    );
    // One name says one thing: needed or not.
    for twice in [
        ["--env", "A", "--optional", "A"],
        ["--optional", "A", "--env", "A"],
        ["--optional", "A", "--optional", "A"],
        ["--optional", "A", "--fd", "A"],
    ] {
        let line = [&twice[..], &["server"]].concat();
        assert_eq!(usage(&line), UsageError::DuplicateName { arg: 4 });
    }
    assert_eq!(
        usage(&["--optional"]),
        UsageError::MissingValue("--optional")
    );
}

#[test]
fn a_name_must_be_an_env_name_and_is_reported_by_position() {
    assert_eq!(
        usage(&["--fd", "1BAD", "server"]),
        UsageError::BadName { arg: 2 }
    );
    assert_eq!(
        usage(&["--env=A=B", "server"]),
        UsageError::BadName { arg: 1 }
    );
    assert_eq!(usage(&["--fd"]), UsageError::MissingValue("--fd"));
    assert_eq!(usage(&["--env"]), UsageError::MissingValue("--env"));
}

#[test]
fn a_name_given_twice_is_refused() {
    // Review L9: one name, one value, one memfd at most.
    assert_eq!(
        usage(&["--env", "A", "--env", "A", "server"]),
        UsageError::DuplicateName { arg: 4 }
    );
    assert_eq!(
        usage(&["--env", "A", "--fd", "A", "server"]),
        UsageError::DuplicateName { arg: 4 }
    );
    assert_eq!(
        usage(&["--fd=K", "--fd=K", "server"]),
        UsageError::DuplicateName { arg: 2 }
    );
}
