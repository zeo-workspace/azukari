use super::*;
use crate::log::{Level, Logger, MemorySink};
use crate::store::InMemorySecretStore;
use crate::test_util::{env, os, reference};

pub(super) const VALUE: &[u8] = b"fixture-value-for-resolve-tests";

pub(super) fn store() -> InMemorySecretStore {
    InMemorySecretStore::new()
        .with_value("[azukari:FIGMA_API_KEY:f1gma000]", VALUE)
        .with_value("[azukari:GH_TOKEN:g1thvb00]", b"fixture-github")
        .with_value("[azukari:nv110000]", b"a\0b")
        .with_error("[azukari:c10sed00]", StoreError::SafeClosed)
        .with_error("[azukari:d0p00000]", StoreError::Ambiguous(2))
        .with_value("[azukari:empty000]", b"")
}

pub(super) struct Case<'a> {
    pub(super) command: &'a [&'a str],
    pub(super) names: &'a [&'a str],
    pub(super) optional: &'a [&'a str],
    pub(super) fds: &'a [&'a str],
    pub(super) vars: &'a [(&'a str, &'a str)],
}

impl Default for Case<'_> {
    fn default() -> Self {
        Self {
            command: &["server"],
            names: &[],
            optional: &[],
            fds: &[],
            vars: &[],
        }
    }
}

pub(super) fn plan(
    case: &Case<'_>,
    store: &InMemorySecretStore,
) -> (Result<ExecPlan, Failure>, String) {
    let sink = MemorySink::default();
    let logger = Logger::new(Level::Debug, Box::new(sink.clone()));
    let result = plan_exec(
        os(case.command),
        &Wanted {
            names: &os(case.names),
            optional: &os(case.optional),
            fds: &os(case.fds),
        },
        env(case.vars),
        store,
        &logger,
    );
    (result, sink.contents())
}

pub(super) fn ok_plan(case: &Case<'_>, store: &InMemorySecretStore) -> (ExecPlan, String) {
    match plan(case, store) {
        (Ok(plan), log) => (plan, log),
        (Err(failure), log) => panic!("{failure:?}\n{log}"),
    }
}

pub(super) fn env_value(plan: &ExecPlan, name: &str) -> Option<Vec<u8>> {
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
                ("FIGMA_API_KEY", "[azukari:FIGMA_API_KEY:f1gma000]"),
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
fn a_reference_in_argv_is_refused() {
    // R3: argv is world-readable through /proc; never substitute there.
    let store = store();
    for command in [
        &["server", "--figma-api-key=[azukari:FIGMA_API_KEY:f1gma000]"][..],
        &["server", "[AZUKARI:f1gma000]"][..],
        &["[azukari:FIGMA_API_KEY:f1gma000]"][..],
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
fn a_missing_item_fails_closed() {
    let store = store();
    let (result, log) = plan(
        &Case {
            names: &["K"],
            vars: &[("K", "[azukari:zzzzzzzz]")],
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
            assert_eq!(r, reference("[azukari:zzzzzzzz]"));
        }
        other => panic!("{other:?}"),
    }
    assert!(log.contains("not_found"), "{log}");
}

#[test]
fn references_are_logged_without_their_label() {
    // Review L5: a file can say anything in the label, a pasted token too.
    let store = store();
    let (_, log) = plan(
        &Case {
            names: &["K"],
            vars: &[("K", "[azukari:ghp_pasted_as_a_label:f1gma000]")],
            ..Case::default()
        },
        &store,
    );
    assert!(!log.contains("ghp_pasted"), "{log}");
    assert!(log.contains("[azukari:f1gma000]"), "{log}");
}

#[test]
fn an_old_reference_says_what_to_do() {
    let store = store();
    for (command, vars) in [
        (&["server"][..], &[("K", "secret://figma/api-key")][..]),
        (&["server", "secret://figma/api-key"][..], &[][..]),
    ] {
        let names: &[&str] = if vars.is_empty() { &[] } else { &["K"] };
        let (result, log) = plan(
            &Case {
                command,
                names,
                vars,
                ..Case::default()
            },
            &store,
        );
        assert!(result.is_err());
        assert!(!log.contains("figma"), "{log}");
        assert!(vars.is_empty() || log.contains("azukari import"), "{log}");
    }
    assert_eq!(store.lookups(), 0);
}

#[test]
fn one_failure_fails_the_whole_start() {
    let store = store();
    let (result, _) = plan(
        &Case {
            names: &["A", "B"],
            vars: &[
                ("A", "[azukari:FIGMA_API_KEY:f1gma000]"),
                ("B", "[azukari:zzzzzzzz]"),
            ],
            ..Case::default()
        },
        &store,
    );
    assert!(matches!(result, Err(Failure::Unresolved { .. })));
}

#[test]
fn a_closed_safe_fails_closed() {
    let store = store();
    let (result, _) = plan(
        &Case {
            names: &["K"],
            vars: &[("K", "[azukari:c10sed00]")],
            ..Case::default()
        },
        &store,
    );
    assert!(matches!(
        result,
        Err(Failure::Unresolved {
            reason: Reason::Store(StoreError::SafeClosed),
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
            vars: &[("K", "[azukari:d0p00000]")],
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
        log.contains("ambiguous") && log.contains("delete the copies"),
        "{log}"
    );
}

#[test]
fn an_empty_value_fails_closed() {
    // Many servers take an empty key as "no login needed".
    let store = store();
    for case in [
        Case {
            names: &["K"],
            vars: &[("K", "[azukari:empty000]")],
            ..Case::default()
        },
        Case {
            fds: &["K"],
            vars: &[("K", "[azukari:empty000]")],
            ..Case::default()
        },
    ] {
        let (result, log) = plan(&case, &store);
        assert!(
            matches!(
                result,
                Err(Failure::Unresolved {
                    reason: Reason::Empty,
                    ..
                })
            ),
            "{result:?}"
        );
        assert!(log.contains("empty"), "{log}");
    }
    assert_eq!(Reason::Empty.code(), "empty");
}

#[test]
fn an_unavailable_store_fails_closed() {
    let store = InMemorySecretStore::broken(StoreError::Unavailable("gone".into()));
    let (result, _) = plan(
        &Case {
            names: &["K"],
            vars: &[("K", "[azukari:FIGMA_API_KEY:f1gma000]")],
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
fn debug_of_a_plan_redacts_secrets() {
    let store = store();
    let (plan, _) = ok_plan(
        &Case {
            names: &["FIGMA_API_KEY"],
            vars: &[("FIGMA_API_KEY", "[azukari:FIGMA_API_KEY:f1gma000]")],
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
            reference: reference("[azukari:zzzzzzzz]"),
            reason: Reason::NotFound
        }
        .code(),
        "unresolved"
    );
    assert_eq!(Reason::NotFound.code(), "not_found");
    assert_eq!(Reason::Store(StoreError::SafeClosed).code(), "safe_closed");
}
