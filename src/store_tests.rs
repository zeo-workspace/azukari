use super::*;
use crate::test_util::reference;

const FIGMA: &str = "[azukari:FIGMA_API_KEY:f1gma000]";

#[test]
fn answers_come_in_the_order_of_the_questions() {
    let store = InMemorySecretStore::new()
        .with_value(FIGMA, b"v4lue")
        .with_error("[azukari:d0000000]", StoreError::Denied);
    let asked = ["[azukari:d0000000]", FIGMA, "[azukari:zzzzzzzz]"].map(reference);
    let answers = store.lookup(&asked);
    assert!(matches!(answers[0], Err(StoreError::Denied)));
    assert_eq!(&**answers[1].as_ref().unwrap().as_ref().unwrap(), b"v4lue");
    assert!(matches!(answers[2], Ok(None)));
    assert_eq!(
        store.probe(&asked),
        [Err(StoreError::Denied), Ok(true), Ok(false)]
    );
    assert_eq!((store.lookups(), store.probes()), (3, 3));
}

#[test]
fn a_value_is_never_printed() {
    let value = SecretValue::new(b"fixture".to_vec());
    assert_eq!(format!("{value:?}"), "<redacted>");
    let store = InMemorySecretStore::new().with_value(FIGMA, b"fixture-value");
    assert!(!format!("{store:?}").contains("fixture"));
}

#[test]
fn every_error_says_what_to_do_or_what_happened() {
    for error in [
        StoreError::NoSafe,
        StoreError::Denied,
        StoreError::SafeClosed,
        StoreError::Unavailable("gone".into()),
        StoreError::Failed("broken".into()),
        StoreError::Ambiguous(2),
    ] {
        assert!(error.detail().is_some_and(|text| !text.is_empty()));
    }
    assert_eq!(StoreError::Ambiguous(2).code(), "ambiguous");
}

#[test]
fn the_same_value_is_kept_once_and_an_old_reference_is_found() {
    let old = "secret://figma/api-key";
    let store = InMemorySecretStore::new().with_old(FIGMA, old, b"v");
    let asked = [old, "secret://figma/other"].map(str::to_owned);
    assert_eq!(
        store.once_was(&asked, &[]),
        Ok(vec![Some(reference(FIGMA)), None])
    );
    let new = |value: &[u8]| NewSecret {
        home: Home::Shared,
        details: Details::for_variable("FIGMA_API_KEY"),
        value: SecretValue::new(value.to_vec()),
    };
    let kept = store.keep(&[new(b"v"), new(b"w")]).unwrap();
    assert_eq!(kept[0], reference(FIGMA));
    assert_ne!(kept[1], reference(FIGMA));
}
