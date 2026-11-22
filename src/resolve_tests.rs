use super::*;
use crate::log::{Level, Logger, MemorySink};
use crate::store::InMemorySecretStore;
use crate::test_util::{block_on, env, os, reference};
use std::time::Duration;

const VALUE: &[u8] = b"fixture-value-for-resolve-tests";

fn store() -> InMemorySecretStore {
    InMemorySecretStore::new()
        .with_value("figma", "api-key", VALUE)
        .with_value("nul", "value", b"a\0b")
        .with_locked("wallet", "locked")
        .with_hang("slow", "item")
}

fn plan(
    command: &[&str],
    fds: &[&str],
    vars: &[(&str, &str)],
    store: &InMemorySecretStore,
) -> (Result<ExecPlan, Failure>, String) {
    let sink = MemorySink::default();
    let logger = Logger::new(Level::Debug, Box::new(sink.clone()));
    let result = block_on(plan_exec(
        os(command),
        &os(fds),
        env(vars),
        store,
        Duration::from_millis(200),
        &logger,
    ));
    (result, sink.contents())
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
fn a_reference_in_env_is_replaced_by_its_value() {
    let store = store();
    let (result, log) = plan(
        &["server", "--stdio"],
        &[],
        &[
            ("FIGMA_API_KEY", "secret://figma/api-key"),
            ("PATH", "/usr/bin"),
        ],
        &store,
    );
    let plan = match result {
        Ok(plan) => plan,
        Err(failure) => panic!("{failure:?}"),
    };
    assert_eq!(plan.program, "server");
    assert_eq!(plan.args, os(&["--stdio"]));
    assert_eq!(env_value(&plan, "FIGMA_API_KEY").as_deref(), Some(VALUE));
    assert_eq!(env_value(&plan, "PATH").as_deref(), Some(&b"/usr/bin"[..]));
    assert!(matches!(
        plan.env.iter().find(|(k, _)| k == "PATH"),
        Some((_, EnvEntry::Plain(_)))
    ));
    assert!(
        !log.contains("fixture-value"),
        "log leaked the value: {log}"
    );
    assert!(log.contains("secret://figma/api-key"), "{log}");
}

#[test]
fn without_references_the_store_is_never_touched() {
    // R5: no reference, no D-Bus, nothing that can fail or hang.
    let store = store();
    let (result, _) = plan(&["server"], &[], &[("PATH", "/usr/bin")], &store);
    assert!(result.is_ok());
    assert_eq!(store.lookups(), 0);
}

#[test]
fn a_reference_used_twice_is_looked_up_once() {
    let store = store();
    let (result, _) = plan(
        &["server"],
        &[],
        &[
            ("A", "secret://figma/api-key"),
            ("B", "keyring://figma/api-key"),
        ],
        &store,
    );
    assert!(result.is_ok());
    assert_eq!(store.lookups(), 1);
}

#[test]
fn a_reference_in_argv_is_refused() {
    // R3: argv is world-readable through /proc; never substitute there.
    let store = store();
    for command in [
        &["server", "--figma-api-key=secret://figma/api-key"][..],
        &["server", "KEYRING://figma/api-key"][..],
        &["secret://figma/api-key"][..],
    ] {
        let (result, log) = plan(command, &[], &[], &store);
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
    let (result, log) = plan(&["server"], &[], &[("K", "secret://figma/missing")], &store);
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
    assert!(log.contains("secret://figma/missing"), "{log}");
}

#[test]
fn one_failure_fails_the_whole_start() {
    // R4: no partial start, even when the other references resolve.
    let store = store();
    let (result, _) = plan(
        &["server"],
        &[],
        &[
            ("A", "secret://figma/api-key"),
            ("B", "secret://figma/missing"),
        ],
        &store,
    );
    assert!(matches!(result, Err(Failure::Unresolved { .. })));
}

#[test]
fn a_locked_item_fails_closed() {
    let store = store();
    let (result, _) = plan(&["server"], &[], &[("K", "secret://wallet/locked")], &store);
    assert!(matches!(
        result,
        Err(Failure::Unresolved {
            reason: Reason::Store(StoreError::Locked),
            ..
        })
    ));
}

#[test]
fn an_unavailable_store_fails_closed() {
    let store = InMemorySecretStore::unavailable();
    let (result, _) = plan(&["server"], &[], &[("K", "secret://figma/api-key")], &store);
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
    let (result, log) = plan(&["server"], &[], &[("K", "secret://slow/item")], &store);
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
fn a_malformed_reference_fails_without_echoing_it() {
    // A malformed "reference" may be a literal key with a scheme pasted in front.
    let store = store();
    let (result, log) = plan(
        &["server"],
        &[],
        &[("K", "secret://figd_LiteralTokenXYZ")],
        &store,
    );
    assert!(
        matches!(result, Err(Failure::Malformed { ref var, error: RefError::MissingAccount }) if var == "K")
    );
    assert!(!log.contains("figd_LiteralTokenXYZ"), "{log}");
    assert!(log.contains("\"K\""), "{log}");
}

#[test]
fn an_embedded_reference_in_env_fails_closed() {
    let store = store();
    let (result, log) = plan(
        &["server"],
        &[],
        &[("K", "Bearer secret://figma/api-key")],
        &store,
    );
    assert!(matches!(result, Err(Failure::Embedded { ref var }) if var == "K"));
    assert!(!log.contains("Bearer"), "{log}");
}

#[test]
fn a_value_holding_nul_cannot_enter_the_environment() {
    let store = store();
    let (result, log) = plan(&["server"], &[], &[("K", "secret://nul/value")], &store);
    assert!(
        matches!(result, Err(Failure::NulInValue { .. })),
        "{result:?}"
    );
    assert!(log.contains("secret://nul/value"), "{log}");
}

#[test]
fn fd_names_move_the_value_out_of_env() {
    let store = store();
    let (result, _) = plan(
        &["server"],
        &["KEYFILE"],
        &[("KEYFILE", "secret://figma/api-key")],
        &store,
    );
    let plan = match result {
        Ok(plan) => plan,
        Err(failure) => panic!("{failure:?}"),
    };
    assert!(
        plan.env.iter().all(|(k, _)| k != "KEYFILE"),
        "the fd var is set at exec time"
    );
    assert_eq!(plan.fds.len(), 1);
    assert_eq!(plan.fds[0].0, "KEYFILE");
    assert_eq!(&plan.fds[0].1[..], VALUE);
}

#[test]
fn an_fd_name_must_be_a_reference_in_env() {
    let store = store();
    let (missing, _) = plan(&["server"], &["KEYFILE"], &[], &store);
    assert!(matches!(missing, Err(Failure::FdNotInEnv { ref var }) if var == "KEYFILE"));
    let (literal, _) = plan(
        &["server"],
        &["KEYFILE"],
        &[("KEYFILE", "/tmp/key")],
        &store,
    );
    assert!(matches!(literal, Err(Failure::FdNotReference { ref var }) if var == "KEYFILE"));
}

#[test]
fn debug_of_a_plan_redacts_secrets() {
    let store = store();
    let (result, _) = plan(
        &["server"],
        &[],
        &[("FIGMA_API_KEY", "secret://figma/api-key")],
        &store,
    );
    let shown = format!("{result:?}");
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
