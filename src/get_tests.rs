use super::*;
use crate::log::MemorySink;
use crate::store::InMemorySecretStore;
use crate::test_util::block_on;

fn run(argument: &str) -> (Option<Vec<u8>>, String) {
    let store = InMemorySecretStore::new()
        .with_value("github", "pat", b"fixture\0value\n")
        .with_locked("wallet", "locked");
    let sink = MemorySink::default();
    let logger = Logger::new(Level::Debug, Box::new(sink.clone()));
    let value = block_on(get(
        OsStr::new(argument),
        &store,
        Duration::from_millis(200),
        &logger,
    ));
    (value.map(|value| value.to_vec()), sink.contents())
}

#[test]
fn the_value_comes_back_byte_for_byte_and_is_not_logged() {
    let (value, log) = run("secret://github/pat");
    assert_eq!(value.as_deref(), Some(&b"fixture\0value\n"[..]));
    assert!(!log.contains("fixture") && !log.contains("pat"), "{log}");
}

#[test]
fn a_reference_that_does_not_resolve_says_why() {
    for (argument, reason) in [
        ("secret://github/none", "not_found"),
        ("secret://wallet/locked", "locked"),
        ("secret://github", "missing_account"),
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
