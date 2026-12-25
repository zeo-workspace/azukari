use super::*;
use crate::log::MemorySink;
use crate::store::{InMemorySecretStore, StoreError};

fn run(argument: &str) -> (Option<Vec<u8>>, String) {
    let store = InMemorySecretStore::new()
        .with_value("[azukari:GH_TOKEN:g1thvb00]", b"fixture\0value\n")
        .with_error("[azukari:c10sed00]", StoreError::SafeClosed);
    let sink = MemorySink::default();
    let logger = Logger::new(Level::Debug, Box::new(sink.clone()));
    let value = get(OsStr::new(argument), &store, &logger);
    (value.map(|value| value.to_vec()), sink.contents())
}

#[test]
fn the_value_comes_back_byte_for_byte_and_is_not_logged() {
    let (value, log) = run("[azukari:GH_TOKEN:g1thvb00]");
    assert_eq!(value.as_deref(), Some(&b"fixture\0value\n"[..]));
    assert!(
        !log.contains("fixture") && !log.contains("GH_TOKEN"),
        "{log}"
    );
}

#[test]
fn a_reference_that_does_not_resolve_says_why() {
    for (argument, reason) in [
        ("[azukari:zzzzzzzz]", "not_found"),
        ("[azukari:c10sed00]", "safe_closed"),
        ("[azukari:g1thvb]", "bad_id"),
        ("secret://github/pat", "azukari import"),
    ] {
        let (value, log) = run(argument);
        assert!(value.is_none(), "{argument}");
        assert!(log.contains(reason), "{argument}: {log}");
    }
}

#[test]
fn an_argument_that_is_not_a_reference_is_not_echoed() {
    let (value, log) = run("ghp_pasted_by_mistake");
    assert!(value.is_none());
    assert!(log.contains("not_a_reference"), "{log}");
    assert!(!log.contains("pasted"), "{log}");
}
