use super::*;
use crate::log::{Level, Logger, MemorySink};
use crate::store::InMemorySecretStore;
use crate::test_util::{block_on, env, os, reference};
use std::time::Duration;

const VALUE: &[u8] = b"fixture-value-for-resolve-tests";

fn store() -> InMemorySecretStore {
    InMemorySecretStore::new()
        .with_value("figma", "api-key", VALUE)
        .with_value("github", "pat", b"fixture-github")
        .with_value("nul", "value", b"a\0b")
        .with_locked("wallet", "locked")
        .with_hang("slow", "item")
        .with_ambiguous("dup", "item", 2)
        .with_value("empty", "value", b"")
}

struct Case<'a> {
    command: &'a [&'a str],
    names: &'a [&'a str],
    fds: &'a [&'a str],
    vars: &'a [(&'a str, &'a str)],
}

impl Default for Case<'_> {
    fn default() -> Self {
        Self {
            command: &["server"],
            names: &[],
            fds: &[],
            vars: &[],
        }
    }
}

fn plan(case: &Case<'_>, store: &InMemorySecretStore) -> (Result<ExecPlan, Failure>, String) {
    let sink = MemorySink::default();
    let logger = Logger::new(Level::Debug, Box::new(sink.clone()));
    let result = block_on(plan_exec(
        os(case.command),
        &os(case.names),
        &os(case.fds),
        env(case.vars),
        store,
        Duration::from_millis(200),
        &logger,
    ));
    (result, sink.contents())
}

fn ok_plan(case: &Case<'_>, store: &InMemorySecretStore) -> (ExecPlan, String) {
    match plan(case, store) {
        (Ok(plan), log) => (plan, log),
        (Err(failure), log) => panic!("{failure:?}\n{log}"),
    }
}

fn env_value(plan: &ExecPlan, name: &str) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    plan.env
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| match v {
            EnvEntry::Plain(value) => value.as_bytes().to_vec(),
            EnvEntry::Secret(value) => value.to_vec(),
        })
}

#[test]
fn a_named_reference_is_replaced_by_its_value() {
    let store = store();
    let (plan, log) = ok_plan(
        &Case {
            command: &["server", "--stdio"],
            names: &["FIGMA_API_KEY"],
            vars: &[
                ("FIGMA_API_KEY", "secret://figma/api-key"),
                ("PATH", "/usr/bin"),
            ],
            ..Case::default()
        },
        &store,
    );
    assert_eq!(plan.program, "server");
    assert_eq!(plan.args, os(&["--stdio"]));
    assert_eq!(env_value(&plan, "FIGMA_API_KEY").as_deref(), Some(VALUE));
    assert!(matches!(
        plan.env.iter().find(|(k, _)| k == "PATH"),
        Some((_, EnvEntry::Plain(_)))
    ));
    assert!(
        !log.contains("fixture-value"),
        "log leaked the value: {log}"
    );
}

#[test]
fn an_unnamed_reference_is_left_untouched_and_named_once_in_a_warning() {
    // Review H2: an ambient GITHUB_TOKEN=secret://… in the client's environment must not
    // become an ambient secret in every wrapped server.
    let store = store();
    let (plan, log) = ok_plan(
        &Case {
            names: &["FIGMA_API_KEY"],
            vars: &[
                ("FIGMA_API_KEY", "secret://figma/api-key"),
                ("GITHUB_TOKEN", "secret://github/pat"),
                ("BROKEN", "secret://no-account"),
                ("EMBEDDED", "Bearer secret://github/pat"),
            ],
            ..Case::default()
        },
        &store,
    );
    assert_eq!(
        env_value(&plan, "GITHUB_TOKEN").as_deref(),
        Some(&b"secret://github/pat"[..])
    );
    assert_eq!(
        env_value(&plan, "BROKEN").as_deref(),
        Some(&b"secret://no-account"[..])
    );
    assert_eq!(
        env_value(&plan, "EMBEDDED").as_deref(),
        Some(&b"Bearer secret://github/pat"[..])
    );
    assert_eq!(store.lookups(), 1, "only the named variable was looked up");
    let warnings: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("unnamed_reference"))
        .collect();
    assert_eq!(warnings.len(), 1, "{log}");
    assert!(
        warnings[0].contains("GITHUB_TOKEN") && warnings[0].contains("EMBEDDED"),
        "{log}"
    );
    assert!(warnings[0].contains("\"warn\""), "{log}");
    assert!(!warnings[0].contains("github/pat"), "names only: {log}");
}

#[test]
fn without_names_the_store_is_never_touched() {
    // R5: nothing named, no D-Bus, nothing that can fail or hang.
    let store = store();
    let (_, _) = ok_plan(
        &Case {
            vars: &[("PATH", "/usr/bin"), ("AMBIENT", "secret://figma/api-key")],
            ..Case::default()
        },
        &store,
    );
    assert_eq!(store.lookups(), 0);
}

#[test]
fn a_reference_named_twice_is_looked_up_once() {
    let store = store();
    let _ = ok_plan(
        &Case {
            names: &["A", "B"],
            vars: &[
                ("A", "secret://figma/api-key"),
                ("B", "SECRET://figma/api-key"),
            ],
            ..Case::default()
        },
        &store,
    );
    assert_eq!(store.lookups(), 1);
}

#[test]
fn a_reference_in_argv_is_refused() {
    // R3: argv is world-readable through /proc; never substitute there.
    let store = store();
    for command in [
        &["server", "--figma-api-key=secret://figma/api-key"][..],
        &["server", "SECRET://figma/api-key"][..],
        &["secret://figma/api-key"][..],
    ] {
        let (result, log) = plan(
            &Case {
                command,
                ..Case::default()
            },
            &store,
        );
        assert!(
            matches!(result, Err(Failure::ArgvReference { .. })),
            "{command:?}: {result:?}"
        );
        assert!(log.contains("env"), "the error should point at env: {log}");
    }
    assert_eq!(store.lookups(), 0, "refusal comes before any lookup");
}

#[test]
fn a_named_variable_must_be_set() {
    let store = store();
    let (result, _) = plan(
        &Case {
            names: &["K"],
            ..Case::default()
        },
        &store,
    );
    assert!(
        matches!(result, Err(Failure::NotSet { ref var }) if var == "K"),
        "{result:?}"
    );
    let (fd, _) = plan(
        &Case {
            fds: &["KEYFILE"],
            ..Case::default()
        },
        &store,
    );
    assert!(
        matches!(fd, Err(Failure::NotSet { ref var }) if var == "KEYFILE"),
        "{fd:?}"
    );
}

#[test]
fn a_named_variable_must_hold_a_reference() {
    // A literal where a reference was promised may be the key itself: fail closed.
    let store = store();
    let (result, log) = plan(
        &Case {
            names: &["K"],
            vars: &[("K", "figd_literal_key")],
            ..Case::default()
        },
        &store,
    );
    assert!(
        matches!(result, Err(Failure::NotAReference { ref var }) if var == "K"),
        "{result:?}"
    );
    assert!(!log.contains("figd_literal_key"), "{log}");
    let (fd, _) = plan(
        &Case {
            fds: &["KEYFILE"],
            vars: &[("KEYFILE", "/tmp/key")],
            ..Case::default()
        },
        &store,
    );
    assert!(matches!(fd, Err(Failure::NotAReference { ref var }) if var == "KEYFILE"));
}

#[test]
fn a_named_variable_present_twice_in_envp_is_refused() {
    // Review L9: an envp can carry a key twice; which one wins must not be a guess.
    let store = store();
    let (result, _) = plan(
        &Case {
            fds: &["K"],
            vars: &[
                ("K", "secret://figma/api-key"),
                ("K", "secret://github/pat"),
            ],
            ..Case::default()
        },
        &store,
    );
    assert!(
        matches!(result, Err(Failure::DuplicateEnv { ref var }) if var == "K"),
        "{result:?}"
    );
    assert_eq!(store.lookups(), 0);
}

#[test]
fn a_missing_item_fails_closed() {
    let store = store();
    let (result, log) = plan(
        &Case {
            names: &["K"],
            vars: &[("K", "secret://figma/missing")],
            ..Case::default()
        },
        &store,
    );
    match result {
        Err(Failure::Unresolved {
            var,
            reference: r,
            reason: Reason::NotFound,
        }) => {
            assert_eq!(var, "K");
            assert_eq!(r, reference("secret://figma/missing"));
        }
        other => panic!("{other:?}"),
    }
    assert!(log.contains("not_found"), "{log}");
}

#[test]
fn references_are_logged_redacted() {
    // Review L5: the account may be a pasted token; logs carry the service and a hash.
    let store = store();
    let (_, log) = plan(
        &Case {
            names: &["K"],
            vars: &[("K", "secret://figma/figd_pasted_as_account")],
            ..Case::default()
        },
        &store,
    );
    assert!(!log.contains("figd_pasted_as_account"), "{log}");
    assert!(log.contains("secret://figma/<sha256:"), "{log}");
}

#[test]
fn one_failure_fails_the_whole_start() {
    let store = store();
    let (result, _) = plan(
        &Case {
            names: &["A", "B"],
            vars: &[
                ("A", "secret://figma/api-key"),
                ("B", "secret://figma/missing"),
            ],
            ..Case::default()
        },
        &store,
    );
    assert!(matches!(result, Err(Failure::Unresolved { .. })));
}

#[test]
fn a_locked_item_fails_closed() {
    let store = store();
    let (result, _) = plan(
        &Case {
            names: &["K"],
            vars: &[("K", "secret://wallet/locked")],
            ..Case::default()
        },
        &store,
    );
    assert!(matches!(
        result,
        Err(Failure::Unresolved {
            reason: Reason::Store(StoreError::Locked),
            ..
        })
    ));
}

#[test]
fn several_matching_items_fail_closed() {
    let store = store();
    let (result, log) = plan(
        &Case {
            names: &["K"],
            vars: &[("K", "secret://dup/item")],
            ..Case::default()
        },
        &store,
    );
    assert!(matches!(
        result,
        Err(Failure::Unresolved {
            reason: Reason::Store(StoreError::Ambiguous(2)),
            ..
        })
    ));
    assert!(
        log.contains("ambiguous") && log.contains("remove the duplicate"),
        "{log}"
    );
}

#[test]
fn an_empty_value_fails_closed() {
    // Measured on ksecretd 6.32: an item of a locked collection reads back as an empty
    // secret instead of IsLocked. An empty value is never handed over, whatever
    // is_locked said a moment earlier.
    let store = store();
    for case in [
        Case {
            names: &["K"],
            vars: &[("K", "secret://empty/value")],
            ..Case::default()
        },
        Case {
            fds: &["K"],
            vars: &[("K", "secret://empty/value")],
            ..Case::default()
        },
    ] {
        let (result, log) = plan(&case, &store);
        assert!(
            matches!(
                result,
                Err(Failure::Unresolved {
                    reason: Reason::EmptyOrLocked,
                    ..
                })
            ),
            "{result:?}"
        );
        assert!(log.contains("empty_or_locked"), "{log}");
    }
    assert_eq!(Reason::EmptyOrLocked.code(), "empty_or_locked");
}

#[test]
fn an_unavailable_store_fails_closed() {
    let store = InMemorySecretStore::unavailable();
    let (result, _) = plan(
        &Case {
            names: &["K"],
            vars: &[("K", "secret://figma/api-key")],
            ..Case::default()
        },
        &store,
    );
    assert!(matches!(
        result,
        Err(Failure::Unresolved {
            reason: Reason::Store(StoreError::Unavailable(_)),
            ..
        })
    ));
}

#[test]
fn a_hanging_lookup_times_out() {
    // R11: a locked wallet's prompt or a stuck bus must not hang the MCP spawn.
    let store = store();
    let started = std::time::Instant::now();
    let (result, log) = plan(
        &Case {
            names: &["K"],
            vars: &[("K", "secret://slow/item")],
            ..Case::default()
        },
        &store,
    );
    assert!(
        matches!(
            result,
            Err(Failure::Unresolved {
                reason: Reason::Timeout,
                ..
            })
        ),
        "{result:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(log.contains("timeout"), "{log}");
}

#[test]
fn a_malformed_named_reference_fails_without_echoing_it() {
    let store = store();
    let (result, log) = plan(
        &Case {
            names: &["K"],
            vars: &[("K", "secret://figd_LiteralTokenXYZ")],
            ..Case::default()
        },
        &store,
    );
    assert!(
        matches!(result, Err(Failure::Malformed { ref var, error: RefError::MissingAccount }) if var == "K")
    );
    assert!(!log.contains("figd_LiteralTokenXYZ"), "{log}");
    assert!(log.contains("\"K\""), "{log}");
}

#[test]
fn an_embedded_reference_in_a_named_variable_fails_closed() {
    let store = store();
    let (result, log) = plan(
        &Case {
            names: &["K"],
            vars: &[("K", "Bearer secret://figma/api-key")],
            ..Case::default()
        },
        &store,
    );
    assert!(matches!(result, Err(Failure::Embedded { ref var }) if var == "K"));
    assert!(!log.contains("Bearer"), "{log}");
}

#[test]
fn a_value_holding_nul_cannot_enter_the_environment() {
    let store = store();
    let (result, _) = plan(
        &Case {
            names: &["K"],
            vars: &[("K", "secret://nul/value")],
            ..Case::default()
        },
        &store,
    );
    assert!(
        matches!(result, Err(Failure::NulInValue { .. })),
        "{result:?}"
    );
}

#[test]
fn a_value_holding_nul_is_fine_through_a_memfd() {
    // Review M5: binary key files (DER, PKCS#12) are what --fd is for.
    let store = store();
    let (plan, _) = ok_plan(
        &Case {
            fds: &["KEYFILE"],
            vars: &[("KEYFILE", "secret://nul/value")],
            ..Case::default()
        },
        &store,
    );
    assert_eq!(plan.fds.len(), 1);
    assert_eq!(&plan.fds[0].1[..], b"a\0b");
}

#[test]
fn fd_names_move_the_value_out_of_env() {
    let store = store();
    let (plan, _) = ok_plan(
        &Case {
            fds: &["KEYFILE"],
            vars: &[("KEYFILE", "secret://figma/api-key")],
            ..Case::default()
        },
        &store,
    );
    assert!(
        plan.env.iter().all(|(k, _)| k != "KEYFILE"),
        "the fd var is set at exec time"
    );
    assert_eq!(plan.fds.len(), 1);
    assert_eq!(plan.fds[0].0, "KEYFILE");
    assert_eq!(&plan.fds[0].1[..], VALUE);
}

#[test]
fn debug_of_a_plan_redacts_secrets() {
    let store = store();
    let (plan, _) = ok_plan(
        &Case {
            names: &["FIGMA_API_KEY"],
            vars: &[("FIGMA_API_KEY", "secret://figma/api-key")],
            ..Case::default()
        },
        &store,
    );
    let shown = format!("{plan:?}");
    assert!(!shown.contains("fixture-value"), "{shown}");
}

#[test]
fn failure_codes_are_stable() {
    assert_eq!(
        Failure::ArgvReference { index: 1 }.code(),
        "reference_in_argv"
    );
    assert_eq!(
        Failure::Embedded { var: "K".into() }.code(),
        "embedded_reference"
    );
    assert_eq!(Failure::NotSet { var: "K".into() }.code(), "not_set");
    assert_eq!(
        Failure::NotAReference { var: "K".into() }.code(),
        "not_a_reference"
    );
    assert_eq!(
        Failure::DuplicateEnv { var: "K".into() }.code(),
        "duplicate_env"
    );
    assert_eq!(
        Failure::Unresolved {
            var: "K".into(),
            reference: reference("secret://a/b"),
            reason: Reason::Timeout
        }
        .code(),
        "unresolved"
    );
    assert_eq!(Reason::Timeout.code(), "timeout");
    assert_eq!(Reason::NotFound.code(), "not_found");
    assert_eq!(Reason::Store(StoreError::Locked).code(), "locked");
}
