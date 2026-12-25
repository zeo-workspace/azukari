//! The named-variable rules of the resolver (review H2, L9, M5): which variables are
//! resolved, and how a named one must look. Helpers live in `resolve_tests.rs`.

use super::tests::{Case, VALUE, env_value, ok_plan, plan, store};
use super::*;

#[test]
fn an_unnamed_reference_is_left_untouched_and_named_once_in_a_warning() {
    // Review H2: an ambient GITHUB_TOKEN=[azukari:…] in the client's environment must not
    // become an ambient secret in every wrapped server.
    let store = store();
    let (plan, log) = ok_plan(
        &Case {
            names: &["FIGMA_API_KEY"],
            vars: &[
                ("FIGMA_API_KEY", "[azukari:FIGMA_API_KEY:f1gma000]"),
                ("GITHUB_TOKEN", "[azukari:GH_TOKEN:g1thvb00]"),
                ("BROKEN", "[azukari:short]"),
                ("EMBEDDED", "Bearer [azukari:GH_TOKEN:g1thvb00]"),
            ],
            ..Case::default()
        },
        &store,
    );
    assert_eq!(
        env_value(&plan, "GITHUB_TOKEN").as_deref(),
        Some(&b"[azukari:GH_TOKEN:g1thvb00]"[..])
    );
    assert_eq!(
        env_value(&plan, "BROKEN").as_deref(),
        Some(&b"[azukari:short]"[..])
    );
    assert_eq!(
        env_value(&plan, "EMBEDDED").as_deref(),
        Some(&b"Bearer [azukari:GH_TOKEN:g1thvb00]"[..])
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
    assert!(!warnings[0].contains("g1thvb00"), "names only: {log}");
}

#[test]
fn without_names_the_store_is_never_touched() {
    // R5: nothing named, no agent, nothing that can fail or ask.
    let store = store();
    let (_, _) = ok_plan(
        &Case {
            vars: &[
                ("PATH", "/usr/bin"),
                ("AMBIENT", "[azukari:FIGMA_API_KEY:f1gma000]"),
            ],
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
                ("A", "[azukari:FIGMA_API_KEY:f1gma000]"),
                ("B", "[azukari:f1gma000]"),
            ],
            ..Case::default()
        },
        &store,
    );
    assert_eq!(store.lookups(), 1);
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
                ("K", "[azukari:FIGMA_API_KEY:f1gma000]"),
                ("K", "[azukari:GH_TOKEN:g1thvb00]"),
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
fn a_malformed_named_reference_fails_without_echoing_it() {
    let store = store();
    let (result, log) = plan(
        &Case {
            names: &["K"],
            vars: &[("K", "[azukari:figd_LiteralTokenXYZ]")],
            ..Case::default()
        },
        &store,
    );
    assert!(
        matches!(result, Err(Failure::Malformed { ref var, error: RefError::BadId }) if var == "K")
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
            vars: &[("K", "Bearer [azukari:FIGMA_API_KEY:f1gma000]")],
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
            vars: &[("K", "[azukari:nv110000]")],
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
            vars: &[("KEYFILE", "[azukari:nv110000]")],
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
            vars: &[("KEYFILE", "[azukari:FIGMA_API_KEY:f1gma000]")],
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
