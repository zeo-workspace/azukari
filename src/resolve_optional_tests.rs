//! What the operator may leave out: a variable named with `--optional`, when another secret
//! was released. Everything else still stops the start. Helpers live in `resolve_tests.rs`.

use super::tests::{Case, VALUE, env_value, ok_plan, plan, store};
use super::*;
use crate::store::InMemorySecretStore;

const FIGMA: &str = "[azukari:FIGMA_API_KEY:f1gma000]";
const REFUSED: &str = "[azukari:SHOP_TOKEN:ref0sed0]";

fn with_a_refusal() -> InMemorySecretStore {
    store().with_error(REFUSED, StoreError::Denied)
}

fn reason(result: Result<ExecPlan, Failure>) -> (String, Reason) {
    match result {
        Err(Failure::Unresolved { var, reason, .. }) => (var, reason),
        other => panic!("{other:?}"),
    }
}

#[test]
fn what_was_not_released_is_out_of_the_environment() {
    let (plan, log) = ok_plan(
        &Case {
            names: &["FIGMA", "SHOP"],
            optional: &["FIGMA", "SHOP"],
            vars: &[("PATH", "/usr/bin"), ("FIGMA", FIGMA), ("SHOP", REFUSED)],
            ..Case::default()
        },
        &with_a_refusal(),
    );
    assert_eq!(env_value(&plan, "FIGMA").as_deref(), Some(VALUE));
    // Not empty, and not the reference either.
    let names: Vec<_> = plan.env.iter().map(|(name, _)| name.clone()).collect();
    assert_eq!(names, ["PATH", "FIGMA"]);
    let left_out: Vec<&str> = log.lines().filter(|l| l.contains("left_out")).collect();
    assert_eq!(left_out.len(), 1, "{log}");
    assert!(left_out[0].contains("SHOP") && left_out[0].contains("\"warn\""));
}

#[test]
fn a_no_to_everything_starts_nothing() {
    // The command would run as if azukari had never asked.
    let (result, _) = plan(
        &Case {
            names: &["SHOP"],
            optional: &["SHOP"],
            vars: &[("SHOP", REFUSED)],
            ..Case::default()
        },
        &with_a_refusal(),
    );
    assert_eq!(
        reason(result),
        ("SHOP".to_owned(), Reason::Store(StoreError::Denied))
    );
}

#[test]
fn every_variable_that_was_refused_is_named() {
    let (result, log) = plan(
        &Case {
            names: &["SHOP", "OTHER"],
            optional: &["SHOP", "OTHER"],
            vars: &[("SHOP", REFUSED), ("OTHER", "[azukari:ref0sed1]")],
            ..Case::default()
        },
        &with_a_refusal().with_error("[azukari:ref0sed1]", StoreError::Denied),
    );
    let told: Vec<&str> = log.lines().filter(|l| l.contains("unresolved")).collect();
    assert_eq!(told.len(), 2, "{log}");
    assert!(told[0].contains("\"SHOP\"") && told[1].contains("\"OTHER\""));
    assert_eq!(reason(result).0, "OTHER");
}

#[test]
fn a_needed_variable_is_never_left_out() {
    for (optional, vars) in [
        (&["FIGMA"][..], &[("FIGMA", FIGMA), ("SHOP", REFUSED)][..]),
        // The same secret in two variables, and one of them needs it.
        (
            &["FIGMA", "SAME"][..],
            &[("FIGMA", FIGMA), ("SAME", REFUSED), ("SHOP", REFUSED)][..],
        ),
    ] {
        let names: Vec<&str> = vars.iter().map(|(name, _)| *name).collect();
        let (result, _) = plan(
            &Case {
                names: &names,
                optional,
                vars,
                ..Case::default()
            },
            &with_a_refusal(),
        );
        assert_eq!(reason(result).1, Reason::Store(StoreError::Denied));
    }
}

#[test]
fn only_a_no_is_left_out_and_never_a_mistake() {
    for (broken, expected) in [
        ("[azukari:zzzzzzzz]", Reason::NotFound),
        ("[azukari:empty000]", Reason::Empty),
        ("[azukari:c10sed00]", Reason::Store(StoreError::SafeClosed)),
        (
            "[azukari:d0p00000]",
            Reason::Store(StoreError::Ambiguous(2)),
        ),
    ] {
        let (result, _) = plan(
            &Case {
                names: &["FIGMA", "K"],
                optional: &["FIGMA", "K"],
                vars: &[("FIGMA", FIGMA), ("K", broken)],
                ..Case::default()
            },
            &with_a_refusal(),
        );
        assert_eq!(reason(result), ("K".to_owned(), expected));
    }
}
