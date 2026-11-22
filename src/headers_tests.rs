use super::*;
use crate::log::{Level, Logger, MemorySink};
use crate::store::InMemorySecretStore;
use crate::test_util::{block_on, os};
use serde_json::Value;
use std::time::Duration;

fn store() -> InMemorySecretStore {
    InMemorySecretStore::new()
        .with_value("github", "pat", b"fixture-pat-0001")
        .with_value("org", "id", b"fixture-org")
        .with_value("bad", "crlf", b"x\r\nInjected: 1")
        .with_value("bad", "binary", b"\xff\xfe")
        .with_value("empty", "value", b"")
}

fn render_specs(specs: &[&str]) -> (Result<Value, HeaderFailure>, String) {
    let sink = MemorySink::default();
    let logger = Logger::new(Level::Debug, Box::new(sink.clone()));
    let store = store();
    let result = block_on(render(
        &os(specs),
        &store,
        Duration::from_millis(200),
        &logger,
    ))
    .map(|bytes| match serde_json::from_slice::<Value>(&bytes) {
        Ok(value) => value,
        Err(error) => panic!("not JSON: {error}"),
    });
    (result, sink.contents())
}

#[test]
fn renders_a_header_object_with_the_value_substituted() {
    let (result, log) = render_specs(&["Authorization=Bearer secret://github/pat"]);
    assert_eq!(
        result.ok(),
        Some(serde_json::json!({"Authorization": "Bearer fixture-pat-0001"}))
    );
    assert!(!log.contains("fixture-pat"), "{log}");
}

#[test]
fn static_headers_and_several_references_are_kept_in_order() {
    let (result, _) = render_specs(&[
        "X-Static=plain",
        "X-Pair=secret://org/id:secret://github/pat",
    ]);
    let value = result.ok();
    assert_eq!(
        value,
        Some(serde_json::json!({"X-Static": "plain", "X-Pair": "fixture-org:fixture-pat-0001"}))
    );
}

#[test]
fn the_output_preserves_argument_order() {
    let sink = MemorySink::default();
    let logger = Logger::new(Level::Off, Box::new(sink));
    let store = store();
    let bytes = block_on(render(
        &os(&["B=1", "A=2"]),
        &store,
        Duration::from_millis(200),
        &logger,
    ));
    match bytes {
        Ok(bytes) => assert_eq!(&bytes[..], b"{\"B\":\"1\",\"A\":\"2\"}\n"),
        Err(failure) => panic!("{failure:?}"),
    }
}

#[test]
fn a_spec_needs_a_name_and_an_equals_sign() {
    assert!(matches!(
        render_specs(&["NoEquals"]).0,
        Err(HeaderFailure::MissingEquals { index: 0 })
    ));
    assert!(matches!(
        render_specs(&["=value"]).0,
        Err(HeaderFailure::BadName { index: 0 })
    ));
    assert!(matches!(
        render_specs(&["Bad Name=v"]).0,
        Err(HeaderFailure::BadName { index: 0 })
    ));
    assert!(matches!(
        render_specs(&["Bad:Name=v"]).0,
        Err(HeaderFailure::BadName { index: 0 })
    ));
}

#[test]
fn duplicate_names_are_refused_case_insensitively() {
    assert!(matches!(
        render_specs(&["X-A=1", "x-a=2"]).0,
        Err(HeaderFailure::Duplicate { .. })
    ));
}

#[test]
fn an_unresolved_reference_fails_closed() {
    let (result, log) = render_specs(&["Authorization=Bearer secret://github/missing"]);
    assert!(
        matches!(result, Err(HeaderFailure::Unresolved { .. })),
        "{result:?}"
    );
    assert!(log.contains("secret://github/<sha256:"), "{log}");
    assert!(!log.contains("github/missing"), "redacted: {log}");
}

#[test]
fn a_malformed_reference_fails_closed() {
    let (result, _) = render_specs(&["Authorization=Bearer secret://github"]);
    assert!(
        matches!(result, Err(HeaderFailure::Malformed { .. })),
        "{result:?}"
    );
}

#[test]
fn a_value_with_line_breaks_is_refused() {
    // Header injection: a CR/LF in a stored value would split the request.
    let (result, log) = render_specs(&["X-A=secret://bad/crlf"]);
    assert!(
        matches!(result, Err(HeaderFailure::BadValue { .. })),
        "{result:?}"
    );
    assert!(!log.contains("Injected"), "{log}");
    let (literal, _) = render_specs(&["X-A=a\nb"]);
    assert!(matches!(literal, Err(HeaderFailure::BadValue { .. })));
}

#[test]
fn a_value_that_is_not_text_is_refused() {
    let (result, _) = render_specs(&["X-A=secret://bad/binary"]);
    assert!(
        matches!(result, Err(HeaderFailure::BadValue { .. })),
        "{result:?}"
    );
}

#[test]
fn header_failure_codes_are_stable() {
    assert_eq!(
        HeaderFailure::MissingEquals { index: 0 }.code(),
        "header_missing_equals"
    );
    assert_eq!(
        HeaderFailure::BadName { index: 0 }.code(),
        "header_bad_name"
    );
    assert_eq!(
        HeaderFailure::Duplicate { name: "X".into() }.code(),
        "header_duplicate"
    );
}

#[test]
fn an_empty_value_fails_closed() {
    let (result, _) = render_specs(&["Authorization=Bearer secret://empty/value"]);
    assert!(
        matches!(
            result,
            Err(HeaderFailure::Unresolved {
                reason: Reason::EmptyOrLocked,
                ..
            })
        ),
        "{result:?}"
    );
}
