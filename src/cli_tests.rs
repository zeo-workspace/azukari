use super::*;
use std::ffi::OsString;
use std::time::Duration;

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn invocation(list: &[&str]) -> Invocation {
    match parse(args(list)) {
        Ok(invocation) => invocation,
        Err(error) => panic!("{list:?}: {error:?}"),
    }
}

fn mode(list: &[&str]) -> Mode {
    invocation(list).mode
}

fn usage(list: &[&str]) -> UsageError {
    match parse(args(list)) {
        Ok(invocation) => panic!("{list:?} should fail, got {invocation:?}"),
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
            "Authorization=Bearer secret://github/pat",
            "X-A=b"
        ]),
        Mode::Headers(args(&["Authorization=Bearer secret://github/pat", "X-A=b"]))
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

#[test]
fn plain_sessions_need_an_explicit_flag() {
    // Review M2: the encrypted (DH) session is required unless the config says otherwise.
    assert!(!invocation(&["--", "server"]).allow_plain_session);
    let exec_mode = invocation(&["--allow-plain-session", "--env", "K", "--", "server"]);
    assert!(exec_mode.allow_plain_session);
    assert_eq!(exec_mode.mode, exec(&["K"], &[], &["server"]));
    assert!(invocation(&["--allow-plain-session", "--headers", "A=b"]).allow_plain_session);
    assert!(invocation(&["check", "--allow-plain-session"]).allow_plain_session);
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

fn settings(pairs: &[(&str, &str)]) -> Result<Settings, UsageError> {
    let pairs: Vec<(String, OsString)> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), OsString::from(v)))
        .collect();
    settings_from(|name| {
        pairs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    })
}

#[test]
fn settings_default_to_five_seconds_error_level_and_no_plain_session() {
    assert_eq!(
        settings(&[]),
        Ok(Settings {
            timeout: Duration::from_secs(5),
            log_level: crate::log::Level::Error,
            allow_plain_session: false,
        })
    );
}

#[test]
fn the_timeout_accepts_decimal_seconds() {
    assert_eq!(
        settings(&[("AZUKARI_TIMEOUT", "0.5")]).map(|s| s.timeout),
        Ok(Duration::from_millis(500))
    );
    assert_eq!(
        settings(&[("AZUKARI_TIMEOUT", "30")]).map(|s| s.timeout),
        Ok(Duration::from_secs(30))
    );
}

#[test]
fn the_timeout_rejects_nonsense() {
    for bad in ["0", "-1", "abc", "301", "", "1e3", "NaN", "inf"] {
        assert!(
            matches!(
                settings(&[("AZUKARI_TIMEOUT", bad)]),
                Err(UsageError::BadSetting {
                    name: "AZUKARI_TIMEOUT",
                    ..
                })
            ),
            "{bad:?} should be rejected"
        );
    }
}

#[test]
fn the_log_level_comes_from_azukari_log() {
    assert_eq!(
        settings(&[("AZUKARI_LOG", "debug")]).map(|s| s.log_level),
        Ok(crate::log::Level::Debug)
    );
    assert!(matches!(
        settings(&[("AZUKARI_LOG", "loud")]),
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
fn get_takes_one_reference() {
    assert_eq!(
        mode(&["get", "secret://a/b"]),
        Mode::Get("secret://a/b".into())
    );
    assert!(invocation(&["get", "--allow-plain-session", "secret://a/b"]).allow_plain_session);
    assert_eq!(usage(&["get"]), UsageError::MissingValue("get"));
    assert_eq!(
        usage(&["get", "secret://a/b", "secret://c/d"]),
        UsageError::ExtraArgument { arg: 3 }
    );
    assert_eq!(usage(&["get", "-x"]), UsageError::UnknownOption { arg: 2 });
}

#[test]
fn import_takes_one_file_and_changes_nothing_unless_told() {
    let request = |apply, names: &[&str], file: &str| {
        Mode::Import(Request {
            apply,
            names: args(names),
            file: file.into(),
        })
    };
    assert_eq!(mode(&["import", "f"]), request(false, &[], "f"));
    assert_eq!(
        mode(&["import", "--apply", "--env", "A", "--env=B", "f"]),
        request(true, &["A", "B"], "f")
    );
    assert_eq!(
        mode(&["import", "--", "--apply"]),
        request(false, &[], "--apply")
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
fn programs_named_as_a_subcommand_run_after_double_dash() {
    for name in ["get", "import"] {
        assert_eq!(mode(&["--", name, "x"]), exec(&[], &[], &[name, "x"]));
        assert_eq!(mode(&["--env", "A", name]), exec(&["A"], &[], &[name]));
    }
}
