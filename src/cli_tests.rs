use super::*;
use crate::agent::commands::{Add, Edit};
use crate::secret::{Changes, Day, Policy};
use std::ffi::OsString;

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn mode(list: &[&str]) -> Mode {
    match parse(args(list)) {
        Ok(mode) => mode,
        Err(error) => panic!("{list:?}: {error:?}"),
    }
}

fn usage(list: &[&str]) -> UsageError {
    match parse(args(list)) {
        Ok(mode) => panic!("{list:?} should fail, got {mode:?}"),
        Err(error) => error,
    }
}

fn exec(names: &[&str], fds: &[&str], command: &[&str]) -> Mode {
    Mode::Exec {
        names: args(names),
        fds: args(fds),
        command: args(command),
    }
}

#[test]
fn a_bare_command_is_exec_mode_resolving_nothing() {
    assert_eq!(
        mode(&["npx", "-y", "figma-developer-mcp", "--stdio"]),
        exec(&[], &[], &["npx", "-y", "figma-developer-mcp", "--stdio"])
    );
}

#[test]
fn env_names_the_variables_to_resolve() {
    // Review H2: only names given explicitly are resolved, never the whole inherited env.
    assert_eq!(
        mode(&["--env", "FIGMA_API_KEY", "--env=OTHER", "--", "server"]),
        exec(&["FIGMA_API_KEY", "OTHER"], &[], &["server"])
    );
}

#[test]
fn double_dash_ends_azukari_options() {
    assert_eq!(
        mode(&["--", "--weird-program", "--help"]),
        exec(&[], &[], &["--weird-program", "--help"])
    );
}

#[test]
fn options_after_the_command_belong_to_the_command() {
    assert_eq!(
        mode(&["server", "--headers", "--fd", "X", "--env", "Y"]),
        exec(
            &[],
            &[],
            &["server", "--headers", "--fd", "X", "--env", "Y"]
        )
    );
}

#[test]
fn fd_takes_a_name_in_both_spellings() {
    assert_eq!(
        mode(&["--fd", "KEYFILE", "--fd=OTHER", "--", "server"]),
        exec(&[], &["KEYFILE", "OTHER"], &["server"])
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

#[test]
fn a_missing_command_is_a_usage_error() {
    assert_eq!(usage(&[]), UsageError::NoCommand);
    assert_eq!(usage(&["--"]), UsageError::NoCommand);
    assert_eq!(usage(&["--fd", "K"]), UsageError::NoCommand);
}

#[test]
fn an_unknown_option_is_reported_by_position_never_by_text() {
    // Review L4: a token pasted as an option must not reach a persisted log.
    let error = usage(&["--env", "A", "--token=ghp_pasted", "server"]);
    assert_eq!(error, UsageError::UnknownOption { arg: 3 });
    assert!(!format!("{error:?}").contains("ghp_pasted"));
}

#[test]
fn headers_mode_takes_the_rest_as_specs() {
    assert_eq!(
        mode(&[
            "--headers",
            "Authorization=Bearer [azukari:g1thvb00]",
            "X-A=b"
        ]),
        Mode::Headers(args(&["Authorization=Bearer [azukari:g1thvb00]", "X-A=b"]))
    );
    assert_eq!(usage(&["--headers"]), UsageError::EmptyHeaders);
}

#[test]
fn check_mode_takes_json_names_and_files() {
    assert_eq!(
        mode(&["check"]),
        Mode::Check {
            json: false,
            names: vec![],
            files: vec![]
        }
    );
    assert_eq!(
        mode(&["check", "--json", "--env", "K", "a.json", "--", "-b.json"]),
        Mode::Check {
            json: true,
            names: args(&["K"]),
            files: vec!["a.json".into(), "-b.json".into()]
        }
    );
    assert_eq!(
        usage(&["check", "--bogus"]),
        UsageError::UnknownOption { arg: 2 }
    );
}

/// Gone with the keyring in 0.4: a configuration that still has it should hear about it.
#[test]
fn the_flag_for_a_plain_keyring_session_is_unknown() {
    assert_eq!(
        usage(&["--allow-plain-session", "--", "server"]),
        UsageError::UnknownOption { arg: 1 }
    );
}

#[test]
fn a_program_named_check_runs_after_double_dash() {
    assert_eq!(mode(&["--", "check"]), exec(&[], &[], &["check"]));
}

#[test]
fn help_and_version() {
    assert_eq!(mode(&["--help"]), Mode::Help);
    assert_eq!(mode(&["-h"]), Mode::Help);
    assert_eq!(mode(&["--version"]), Mode::Version);
    assert_eq!(mode(&["-V"]), Mode::Version);
}

#[test]
fn the_log_level_comes_from_azukari_log() {
    let level = |value: Option<&str>| {
        log_level_from(|name| {
            assert_eq!(name, "AZUKARI_LOG");
            value.map(OsString::from)
        })
    };
    assert_eq!(level(None), Ok(Level::Error));
    assert_eq!(level(Some("debug")), Ok(Level::Debug));
    assert!(matches!(
        level(Some("loud")),
        Err(UsageError::BadSetting {
            name: "AZUKARI_LOG",
            ..
        })
    ));
}

#[test]
fn usage_errors_have_codes() {
    assert_eq!(UsageError::NoCommand.code(), "no_command");
    assert_eq!(UsageError::EmptyHeaders.code(), "no_headers");
    assert_eq!(
        UsageError::DuplicateName { arg: 1 }.code(),
        "duplicate_name"
    );
    assert_eq!(UsageError::BadName { arg: 1 }.code(), "bad_name");
}

#[test]
fn get_and_rm_take_one_reference() {
    let one = "[azukari:k7m2q9x4]";
    assert_eq!(mode(&["get", one]), Mode::Get(one.into()));
    assert_eq!(
        mode(&["rm", "--", one]),
        Mode::Safe(Command::Remove(one.into()))
    );
    for command in ["get", "rm"] {
        assert_eq!(usage(&[command]), UsageError::MissingValue(command));
        assert_eq!(
            usage(&[command, one, one]),
            UsageError::ExtraArgument { arg: 3 }
        );
        assert_eq!(
            usage(&[command, "-x"]),
            UsageError::UnknownOption { arg: 2 }
        );
    }
}

fn import(apply: bool, names: &[&str], file: &str) -> Request {
    Request {
        apply,
        names: names.iter().map(|name| (*name).to_owned()).collect(),
        file: file.into(),
        home: None,
        code_only: false,
    }
}

#[test]
fn import_takes_one_file_and_changes_nothing_unless_told() {
    assert_eq!(
        mode(&["import", "f"]),
        Mode::Import(import(false, &[], "f"))
    );
    assert_eq!(
        mode(&["import", "--apply", "--env", "A", "--env=B", "f"]),
        Mode::Import(import(true, &["A", "B"], "f"))
    );
    assert_eq!(
        mode(&["import", "--", "--apply"]),
        Mode::Import(import(false, &[], "--apply"))
    );
    assert_eq!(
        mode(&["import", "--shared", "--code-only", "f"]),
        Mode::Import(Request {
            home: Some(Where::Shared),
            code_only: true,
            ..import(false, &[], "f")
        })
    );
    assert_eq!(usage(&["import"]), UsageError::MissingValue("import"));
    assert_eq!(
        usage(&["import", "f", "g"]),
        UsageError::ExtraArgument { arg: 3 }
    );
    assert_eq!(
        usage(&["import", "--fd", "A", "f"]),
        UsageError::UnknownOption { arg: 2 }
    );
}

#[test]
fn add_takes_a_variable_and_what_is_known_about_it() {
    let bare = Add {
        variable: "CF_TOKEN".into(),
        home: None,
        fields: Changes::default(),
        stdin: false,
        json: false,
        code_only: false,
    };
    assert_eq!(
        mode(&["add", "CF_TOKEN"]),
        Mode::Safe(Command::Add(bare.clone()))
    );
    let full = mode(&[
        "add",
        "--project=/w/site",
        "--name",
        "DNS of example.com",
        "--service",
        "cloudflare",
        "--hosts",
        "api.cloudflare.com, X.example.com",
        "--expires",
        "2027-01-31",
        "--policy=each",
        "--stdin",
        "--json",
        "CF_TOKEN",
    ]);
    let expected = Add {
        home: Some(Where::Project("/w/site".into())),
        fields: Changes {
            name: Some("DNS of example.com".into()),
            service: Some("cloudflare".into()),
            hosts: Some(vec!["api.cloudflare.com".into(), "x.example.com".into()]),
            expires: Some(Day::parse("2027-01-31")),
            policy: Some(Policy::Each),
            ..Changes::default()
        },
        stdin: true,
        json: true,
        ..bare
    };
    assert_eq!(full, Mode::Safe(Command::Add(expected)));
}

#[test]
fn what_add_cannot_take_is_named_by_position() {
    assert_eq!(usage(&["add"]), UsageError::MissingValue("add"));
    assert_eq!(
        usage(&["add", "ghp-pasted"]),
        UsageError::BadName { arg: 2 }
    );
    assert_eq!(
        usage(&["add", "A", "B"]),
        UsageError::ExtraArgument { arg: 3 }
    );
    assert_eq!(
        usage(&["add", "--value", "x", "A"]),
        UsageError::UnknownOption { arg: 2 }
    );
    assert_eq!(
        usage(&["add", "--shared", "--project", "/w", "A"]),
        UsageError::DuplicateName { arg: 3 }
    );
    for (option, value) in [
        ("--policy", "always"),
        ("--expires", "31/01/2027"),
        ("--variable", "B"),
    ] {
        assert!(
            matches!(usage(&["add", option, value, "A"]), UsageError::BadSetting { name, .. } if name == option),
            "{option}"
        );
    }
}

#[test]
fn edit_says_what_to_change() {
    let one = "[azukari:k7m2q9x4]";
    let bare = Edit {
        reference: one.into(),
        home: None,
        changes: Changes::default(),
        new_value: false,
    };
    assert_eq!(
        mode(&["edit", "--new-value", one]),
        Mode::Safe(Command::Edit(Edit {
            new_value: true,
            ..bare.clone()
        }))
    );
    assert_eq!(
        mode(&[
            "edit",
            one,
            "--shared",
            "--expires=never",
            "--variable",
            "B"
        ]),
        Mode::Safe(Command::Edit(Edit {
            home: Some(Where::Shared),
            changes: Changes {
                variable: Some("B".into()),
                expires: Some(None),
                ..Changes::default()
            },
            ..bare
        }))
    );
    assert_eq!(usage(&["edit"]), UsageError::MissingValue("edit"));
    assert!(matches!(
        usage(&["edit", one]),
        UsageError::BadSetting { name: "edit", .. }
    ));
}

#[test]
fn the_plain_commands_take_their_flags_and_nothing_else() {
    for (list, expected) in [
        (&["init"][..], Command::Init),
        (&["open"][..], Command::Open),
        (&["lock"][..], Command::Lock),
        (&["status", "--json"][..], Command::Status { json: true }),
        (
            &["list", "--json", "--if-open"][..],
            Command::List {
                json: true,
                all: false,
                if_open: true,
            },
        ),
        (
            &["list", "--all"][..],
            Command::List {
                if_open: false,
                json: false,
                all: true,
            },
        ),
    ] {
        assert_eq!(mode(list), Mode::Safe(expected), "{list:?}");
    }
    assert_eq!(
        mode(&["agent", "--background"]),
        Mode::Agent { background: true }
    );
    assert_eq!(
        mode(&["agent", "--helper", "7", "/bin/echo", "--json"]),
        Mode::Helper {
            parent: 7,
            line: vec!["/bin/echo".into(), "--json".into()]
        }
    );
    assert_eq!(
        usage(&["agent", "--helper", "7"]),
        UsageError::NoCommand,
        "a helper has a program"
    );
    assert_eq!(
        usage(&["agent", "--helper", "no", "/bin/echo"]),
        UsageError::ExtraArgument { arg: 3 }
    );
    assert_eq!(
        usage(&["init", "--json"]),
        UsageError::UnknownOption { arg: 2 }
    );
    assert_eq!(
        usage(&["list", "--json=yes"]),
        UsageError::UnknownOption { arg: 2 }
    );
    assert_eq!(usage(&["open", "x"]), UsageError::ExtraArgument { arg: 2 });
}

#[test]
fn what_stays_to_answer_takes_no_command() {
    assert_eq!(mode(&["tui"]), Mode::Tui { all: false });
    assert_eq!(mode(&["tui", "--answer-all"]), Mode::Tui { all: true });
    assert_eq!(mode(&["attach"]), Mode::Attach);
    for name in ["tui", "attach"] {
        assert_eq!(usage(&[name, "sh"]), UsageError::ExtraArgument { arg: 2 });
        assert_eq!(
            usage(&[name, "--all"]),
            UsageError::UnknownOption { arg: 2 }
        );
    }
}

#[test]
fn programs_named_as_a_subcommand_run_after_double_dash() {
    for name in SUBCOMMANDS {
        assert_eq!(mode(&["--", name, "x"]), exec(&[], &[], &[name, "x"]));
        assert_eq!(mode(&["--env", "A", name]), exec(&["A"], &[], &[name]));
    }
}
