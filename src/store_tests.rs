use super::*;
use crate::test_util::{block_on, reference};

#[test]
fn in_memory_store_returns_a_stored_value() {
    let store = InMemorySecretStore::new().with_value("figma", "api-key", b"v4lue");
    let found = block_on(store.lookup(&reference("secret://figma/api-key")));
    assert_eq!(
        found.map(|v| v.map(|v| v.to_vec())),
        Ok(Some(b"v4lue".to_vec()))
    );
}

#[test]
fn in_memory_store_returns_none_for_a_missing_item() {
    let store = InMemorySecretStore::new().with_value("figma", "api-key", b"v");
    let found = block_on(store.lookup(&reference("secret://figma/other")));
    assert_eq!(found.map(|v| v.is_none()), Ok(true));
}

#[test]
fn in_memory_store_reports_a_locked_item() {
    let store = InMemorySecretStore::new().with_locked("wallet", "locked");
    let found = block_on(store.lookup(&reference("secret://wallet/locked")));
    assert_eq!(found.map(|v| v.is_some()), Err(StoreError::Locked));
}

#[test]
fn several_matching_items_are_ambiguous() {
    // Operator, 2026-11-22: a stale copy beside the real item must not be picked silently.
    let store = InMemorySecretStore::new().with_ambiguous("dup", "item", 2);
    let found = block_on(store.lookup(&reference("secret://dup/item")));
    assert_eq!(found.map(|v| v.is_some()), Err(StoreError::Ambiguous(2)));
    assert_eq!(StoreError::Ambiguous(2).code(), "ambiguous");
}

#[test]
fn an_unavailable_store_fails_every_lookup() {
    let store = InMemorySecretStore::unavailable();
    let found = block_on(store.lookup(&reference("secret://figma/api-key")));
    assert!(matches!(found, Err(StoreError::Unavailable(_))));
}

#[test]
fn a_hanging_item_never_completes() {
    let store = InMemorySecretStore::new().with_hang("slow", "item");
    let outcome = block_on(async {
        tokio::time::timeout(
            std::time::Duration::from_millis(50),
            store.lookup(&reference("secret://slow/item")),
        )
        .await
    });
    assert!(outcome.is_err(), "the lookup should still be pending");
}

#[test]
fn probe_reports_presence_without_reading_the_value() {
    // check (R9) must never fetch a value: under KeePassXC every read raises a prompt.
    let store = InMemorySecretStore::new()
        .with_value("figma", "api-key", b"v")
        .with_locked("wallet", "locked")
        .with_ambiguous("dup", "item", 3);
    assert_eq!(
        block_on(store.probe(&reference("secret://figma/api-key"))),
        Ok(true)
    );
    assert_eq!(
        block_on(store.probe(&reference("secret://figma/none"))),
        Ok(false)
    );
    assert_eq!(
        block_on(store.probe(&reference("secret://wallet/locked"))),
        Err(StoreError::Locked)
    );
    assert_eq!(
        block_on(store.probe(&reference("secret://dup/item"))),
        Err(StoreError::Ambiguous(3))
    );
    assert_eq!(store.lookups(), 0, "a probe is not a lookup");
    assert_eq!(store.probes(), 4);
}

#[test]
fn lookups_are_counted() {
    let store = InMemorySecretStore::new().with_value("a", "b", b"v");
    assert_eq!(store.lookups(), 0);
    let _ = block_on(store.lookup(&reference("secret://a/b")));
    let _ = block_on(store.lookup(&reference("secret://a/missing")));
    assert_eq!(store.lookups(), 2);
}

#[test]
fn debug_output_never_shows_values() {
    let store = InMemorySecretStore::new().with_value("figma", "api-key", b"hunter2-value");
    let shown = format!("{store:?}");
    assert!(shown.contains("figma"), "{shown}");
    assert!(!shown.contains("hunter2-value"), "{shown}");
}

#[test]
fn a_secret_value_debugs_as_redacted() {
    // A newtype, so no future `{:?}` can print the bytes (review I1).
    let value = SecretValue::new(b"hunter2-value".to_vec());
    assert_eq!(format!("{value:?}"), "<redacted>");
    assert_eq!(&value[..], b"hunter2-value");
}

#[test]
fn store_error_codes_are_stable() {
    assert_eq!(StoreError::Locked.code(), "locked");
    assert_eq!(StoreError::Unavailable("x".into()).code(), "unavailable");
    assert_eq!(StoreError::Failed("x".into()).code(), "store_error");
    assert_eq!(StoreError::EncryptionRefused.code(), "encryption_refused");
}
