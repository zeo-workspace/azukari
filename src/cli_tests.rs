use super::*;
use std::ffi::OsString;
use std::time::Duration;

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

#[test]
fn a_bare_command_is_exec_mode() {
    assert_eq!(
        mode(&["npx", "-y", "figma-developer-mcp", "--stdio"]),
        Mode::Exec {
            fds: vec![],
            command: args(&["npx", "-y", "figma-developer-mcp", "--stdio"]),
        }
    );
}

#[test]
fn double_dash_ends_azukari_options() {
    assert_eq!(
        mode(&["--", "--weird-program", "--help"]),
        Mode::Exec {
            fds: vec![],
            command: args(&["--weird-program", "--help"])
        }
    );
}

#[test]
fn options_after_the_command_belong_to_the_command() {
    assert_eq!(
        mode(&["server", "--headers", "--fd", "X"]),
        Mode::Exec {
            fds: vec![],
            command: args(&["server", "--headers", "--fd", "X"])
        }
    );
}

#[test]
fn fd_takes_a_name_in_both_spellings() {
    assert_eq!(
        mode(&["--fd", "KEYFILE", "--fd=OTHER", "--", "server"]),
        Mode::Exec {
            fds: args(&["KEYFILE", "OTHER"]),
            command: args(&["server"])
        }
    );
}

#[test]
fn fd_rejects_a_name_that_is_not_an_env_name() {
    assert!(matches!(
        usage(&["--fd", "1BAD", "server"]),
        UsageError::BadFdName(_)
    ));
    assert!(matches!(
        usage(&["--fd", "A=B", "server"]),
        UsageError::BadFdName(_)
    ));
    assert_eq!(usage(&["--fd"]), UsageError::MissingValue("--fd"));
}

#[test]
fn a_missing_command_is_a_usage_error() {
    assert_eq!(usage(&[]), UsageError::NoCommand);
    assert_eq!(usage(&["--"]), UsageError::NoCommand);
    assert_eq!(usage(&["--fd", "K"]), UsageError::NoCommand);
}

#[test]
fn an_unknown_option_is_a_usage_error() {
    assert_eq!(
        usage(&["--frobnicate", "server"]),
        UsageError::UnknownOption("--frobnicate".into())
    );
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
fn check_mode_takes_json_and_files() {
    assert_eq!(
        mode(&["check"]),
        Mode::Check {
            json: false,
            files: vec![]
        }
    );
    assert_eq!(
        mode(&["check", "--json", "a.json", "--", "-b.json"]),
        Mode::Check {
            json: true,
            files: vec!["a.json".into(), "-b.json".into()]
        }
    );
    assert_eq!(
        usage(&["check", "--bogus"]),
        UsageError::UnknownOption("--bogus".into())
    );
}

#[test]
fn a_program_named_check_runs_after_double_dash() {
    assert_eq!(
        mode(&["--", "check"]),
        Mode::Exec {
            fds: vec![],
            command: args(&["check"])
        }
    );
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
fn settings_default_to_five_seconds_and_error_level() {
    assert_eq!(
        settings(&[]),
        Ok(Settings {
            timeout: Duration::from_secs(5),
            log_level: crate::log::Level::Error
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
}
