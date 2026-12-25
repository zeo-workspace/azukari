use super::*;
use crate::test_util::{Damage, reference};

#[test]
fn both_forms_name_the_same_secret() {
    let long = reference("[azukari:CLOUDFLARE_API_TOKEN:k7m2q9x4]");
    let short = reference("[azukari:k7m2q9x4]");
    assert_eq!(long, short);
    assert_eq!(long.variable(), Some("CLOUDFLARE_API_TOKEN"));
    assert_eq!(long.to_string(), "[azukari:CLOUDFLARE_API_TOKEN:k7m2q9x4]");
    assert_eq!(short.to_string(), "[azukari:k7m2q9x4]");
    assert_eq!(long.short(), short.to_string());
}

#[test]
fn what_is_refused_and_why() {
    for (text, error) in [
        ("", RefError::NotAReference),
        ("figd_abc", RefError::NotAReference),
        (" [azukari:k7m2q9x4]", RefError::NotAReference),
        ("secret://figma/api-key", RefError::Old),
        ("SECRET://figma/api-key", RefError::Old),
        ("[azukari:k7m2q9x4", RefError::Unclosed),
        ("[azukari:k7m2q9x4] ", RefError::Unclosed),
        ("[azukari:]", RefError::BadId),
        ("[azukari:K]", RefError::BadId),
        ("[azukari:CLOUDFLARE_API_TOKEN]", RefError::BadId),
        ("[azukari:K7M2Q9X4]", RefError::BadId),
        // The letters left out of the alphabet.
        ("[azukari:k7m2q9xo]", RefError::BadId),
        ("[azukari::k7m2q9x4]", RefError::BadVariable),
        ("[azukari:1A:k7m2q9x4]", RefError::BadVariable),
        ("[azukari:A:B:k7m2q9x4]", RefError::BadVariable),
        ("[azukari:A B:k7m2q9x4]", RefError::BadVariable),
    ] {
        assert_eq!(parse(text), Err(error), "{text}");
    }
    let long = format!("[azukari:{}:k7m2q9x4]", "A".repeat(300));
    assert_eq!(parse(&long), Err(RefError::TooLong));
    assert_eq!(
        parse_bytes(b"[azukari:\xff:k7m2q9x4]"),
        Err(RefError::BadVariable)
    );
}

#[test]
fn ids_are_random_and_read_back() {
    let ids: std::collections::BTreeSet<Id> = (0..500).map(|_| Id::random().unwrap()).collect();
    assert_eq!(ids.len(), 500);
    for id in &ids {
        assert_eq!(Id::parse(id.as_str()).as_ref(), Some(id));
    }
    // Every character of the alphabet turns up: none is out of reach of the random bytes.
    let used: std::collections::BTreeSet<char> =
        ids.iter().flat_map(|id| id.as_str().chars()).collect();
    assert_eq!(used.len(), ALPHABET.len());
}

#[test]
fn a_label_that_is_no_variable_is_left_out() {
    let id = Id::parse("k7m2q9x4").unwrap();
    assert_eq!(
        Reference::new(id, Some("not a name")).to_string(),
        "[azukari:k7m2q9x4]"
    );
}

#[test]
fn they_are_found_in_any_text() {
    let text = "a: \"[azukari:K:k7m2q9x4]\", b=[azukari:k7m2q9x5];\nBearer [azukari:k7m2q9x6]";
    let found: Vec<&str> = scan(text).iter().map(|e| &text[e.range.clone()]).collect();
    assert_eq!(
        found,
        [
            "[azukari:K:k7m2q9x4]",
            "[azukari:k7m2q9x5]",
            "[azukari:k7m2q9x6]"
        ]
    );
    assert!(scan(text).iter().all(|e| e.parsed.is_ok()));
}

#[test]
fn what_does_not_parse_is_reported_and_not_skipped() {
    let text = "[azukari:k7m2q9x4 and [azukari:nope] and secret://a/b.";
    let found: Vec<_> = scan(text)
        .into_iter()
        .map(|e| (&text[e.range], e.parsed.unwrap_err()))
        .collect();
    assert_eq!(
        found,
        [
            ("[azukari:k7m2q9x4", RefError::Unclosed),
            ("[azukari:nope]", RefError::BadId),
            ("secret://a/b.", RefError::Old),
        ]
    );
}

#[test]
fn either_form_is_seen_inside_an_argument() {
    assert!(contains_one(b"--key=[azukari:k7m2q9x4]"));
    assert!(contains_one(b"--key=secret://a/b"));
    assert!(!contains_one(b"--key=azukari"));
    assert!(looks_like_one(b"[azukari:"));
    assert!(!looks_like_one(b"x[azukari:"));
}

#[test]
fn a_damaged_text_is_scanned_without_a_panic_and_ranges_stay_in_order() {
    let sample = "a [azukari:GH_TOKEN:k7m2q9x4] ç secret://figma/api-key [azukari:k7m2q9x4]";
    let pieces: [&[u8]; 6] = [
        b"[azukari:",
        b"[AZUKARI:",
        b"secret://",
        b"]",
        b":",
        "ç😀".as_bytes(),
    ];
    let mut damage = Damage::new(0x5ca9);
    for _ in 0..20_000 {
        let bytes = damage.spoil(sample.as_bytes(), &pieces);
        let text = String::from_utf8_lossy(&bytes);
        let mut last = 0;
        for found in scan(&text) {
            assert!(found.range.start >= last, "{text}");
            last = found.range.end;
            let part = text.get(found.range).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(parse(part), found.parsed, "{text}");
        }
        assert_eq!(contains_one(text.as_bytes()), !scan(&text).is_empty());
    }
}
