use super::*;
use crate::reference::parse;

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime.block_on(future),
        Err(error) => panic!("runtime: {error}"),
    }
}

fn reference(text: &str) -> Reference {
    match parse(text) {
        Ok(reference) => reference,
        Err(error) => panic!("{text}: {error:?}"),
    }
}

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
fn store_error_codes_are_stable() {
    assert_eq!(StoreError::Locked.code(), "locked");
    assert_eq!(StoreError::Unavailable("x".into()).code(), "unavailable");
    assert_eq!(StoreError::Failed("x".into()).code(), "store_error");
}
