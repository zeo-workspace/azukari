use super::*;

fn ok(text: &str) -> Reference {
    match parse(text) {
        Ok(reference) => reference,
        Err(error) => panic!("{text:?} should parse, got {error:?}"),
    }
}

fn err(text: &str) -> RefError {
    match parse(text) {
        Ok(reference) => panic!("{text:?} should be rejected, parsed as {reference:?}"),
        Err(error) => error,
    }
}

#[test]
fn parses_service_and_account() {
    let reference = ok("secret://figma/api-key");
    assert_eq!(reference.service(), "figma");
    assert_eq!(reference.account(), "api-key");
}

#[test]
fn keyring_is_not_a_scheme_of_ours() {
    // Dropped (review H2/I): vaultexec uses keyring://, and every scheme we claim is one
    // more chance that an unrelated inherited value looks like ours.
    assert_eq!(
        parse("keyring://figma/api-key"),
        Err(RefError::NotAReference)
    );
}

#[test]
fn scheme_is_case_insensitive() {
    // RFC 3986 §3.1: schemes compare case-insensitively. Treating SECRET:// as a
    // literal would start a server with a reference for a key (R4).
    assert_eq!(ok("SECRET://figma/api-key"), ok("secret://figma/api-key"));
    assert_eq!(ok("Secret://figma/api-key"), ok("secret://figma/api-key"));
}

#[test]
fn account_allows_at_sign_and_dots() {
    let reference = ok("secret://github.com/me@example.org");
    assert_eq!(reference.service(), "github.com");
    assert_eq!(reference.account(), "me@example.org");
}

#[test]
fn percent_escapes_are_decoded() {
    let reference = ok("secret://my%20service/a%2Fb%40c");
    assert_eq!(reference.service(), "my service");
    assert_eq!(reference.account(), "a/b@c");
}

#[test]
fn display_is_canonical_and_round_trips() {
    let reference = ok("SECRET://my%20service/a%2fb");
    assert_eq!(reference.to_string(), "secret://my%20service/a%2Fb");
    assert_eq!(ok(&reference.to_string()), reference);
}

#[test]
fn redacted_shows_the_service_and_a_hash_of_the_account() {
    // A token pasted as the account is a valid reference too: logs carry only a short
    // hash of it (review L5). sha256("api-key") starts with these eight hex digits.
    let reference = ok("secret://figma/api-key");
    let shown = reference.redacted();
    assert_eq!(
        shown,
        format!("secret://figma/<sha256:{}>", &sha256_hex(b"api-key")[..8])
    );
    assert!(!shown.contains("api-key"));
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

#[test]
fn new_validates_decoded_components() {
    assert!(Reference::new("figma", "api-key").is_ok());
    assert_eq!(Reference::new("", "a"), Err(RefError::EmptyService));
    assert_eq!(Reference::new("s", ""), Err(RefError::EmptyAccount));
    assert_eq!(Reference::new("s", "a\nb"), Err(RefError::ControlChar));
}

#[test]
fn rejects_text_without_a_scheme() {
    assert_eq!(err("figma/api-key"), RefError::NotAReference);
    assert_eq!(err("https://figma/api-key"), RefError::NotAReference);
    assert_eq!(err(""), RefError::NotAReference);
}

#[test]
fn rejects_a_missing_account() {
    assert_eq!(err("secret://figma"), RefError::MissingAccount);
}

#[test]
fn rejects_empty_components() {
    assert_eq!(err("secret:///api-key"), RefError::EmptyService);
    assert_eq!(err("secret://figma/"), RefError::EmptyAccount);
    assert_eq!(err("secret://"), RefError::MissingAccount);
}

#[test]
fn rejects_extra_segments() {
    assert_eq!(err("secret://figma/api/key"), RefError::ExtraSegment);
}

#[test]
fn rejects_characters_outside_the_classes() {
    for text in [
        "secret://fig ma/api-key",
        "secret://figma/api key",
        "secret://figma/api-key?x=1",
        "secret://figma/api-key#frag",
        "secret://user:pw@figma/api-key",
        "secret://figma@host/api-key",
        "secret://figma/api-key ",
        "secret://figma/ключ",
    ] {
        assert!(
            matches!(err(text), RefError::InvalidChar { .. }),
            "{text:?} should be an invalid character"
        );
    }
}

#[test]
fn invalid_char_reports_its_offset() {
    assert_eq!(
        err("secret://figma/api key"),
        RefError::InvalidChar { offset: 18 }
    );
}

#[test]
fn rejects_bad_percent_escapes() {
    assert_eq!(
        err("secret://figma/a%G1"),
        RefError::BadEscape { offset: 16 }
    );
    assert_eq!(
        err("secret://figma/a%4"),
        RefError::BadEscape { offset: 16 }
    );
    assert_eq!(err("secret://figma/a%"), RefError::BadEscape { offset: 16 });
}

#[test]
fn rejects_decoded_bytes_that_are_not_utf8() {
    assert_eq!(err("secret://figma/%FF"), RefError::NotUtf8);
}

#[test]
fn rejects_decoded_control_characters() {
    // D-Bus strings cannot carry NUL; a newline in an attribute is a mistake.
    assert_eq!(err("secret://figma/a%00b"), RefError::ControlChar);
    assert_eq!(err("secret://figma/a%0Ab"), RefError::ControlChar);
}

#[test]
fn rejects_overlong_references() {
    let long = format!("secret://figma/{}", "a".repeat(MAX_REFERENCE_LEN));
    assert_eq!(err(&long), RefError::TooLong);
}

#[test]
fn parse_bytes_rejects_raw_non_utf8() {
    assert!(matches!(
        parse_bytes(b"secret://figma/\xff"),
        Err(RefError::InvalidChar { .. })
    ));
    assert_eq!(
        parse_bytes(b"secret://figma/api-key"),
        Ok(ok("secret://figma/api-key"))
    );
}

#[test]
fn scheme_len_detects_the_scheme() {
    assert_eq!(scheme_len(b"secret://x/y"), Some(9));
    assert_eq!(scheme_len(b"SECRET://x/y"), Some(9));
    assert_eq!(scheme_len(b"keyring://x/y"), None);
    assert_eq!(scheme_len(b"secret:/x/y"), None);
    assert_eq!(scheme_len(b" secret://x/y"), None);
}

#[test]
fn contains_scheme_finds_it_anywhere() {
    assert!(contains_scheme(b"--figma-api-key=secret://figma/api-key"));
    assert!(contains_scheme(b"Bearer SECRET://a/b"));
    assert!(!contains_scheme(b"Bearer keyring://a/b"));
    assert!(!contains_scheme(b"--figma-api-key=figd_literal"));
    assert!(!contains_scheme(b"secret:/"));
}

#[test]
fn scan_finds_references_inside_json() {
    let text =
        r#"{"env": {"A": "secret://figma/api-key", "B": "secret://gh/pat", "C": "keyring://x/y"}}"#;
    let found = scan(text);
    assert_eq!(found.len(), 2);
    assert_eq!(&text[found[0].range.clone()], "secret://figma/api-key");
    assert_eq!(found[0].parsed, Ok(ok("secret://figma/api-key")));
    assert_eq!(&text[found[1].range.clone()], "secret://gh/pat");
}

#[test]
fn scan_finds_a_reference_inside_a_header_value() {
    let text = "Bearer secret://github/pat";
    let found = scan(text);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].range, 7..text.len());
    assert_eq!(found[0].parsed, Ok(ok("secret://github/pat")));
}

#[test]
fn scan_reports_malformed_tokens() {
    let found = scan("x secret://figma y");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].parsed, Err(RefError::MissingAccount));
}

#[test]
fn scan_of_plain_text_is_empty() {
    assert_eq!(
        scan("no references here, https://example.org/x"),
        Vec::<Embedded>::new()
    );
}

#[test]
fn every_error_has_a_stable_code() {
    let errors = [
        RefError::NotAReference,
        RefError::MissingAccount,
        RefError::EmptyService,
        RefError::EmptyAccount,
        RefError::ExtraSegment,
        RefError::InvalidChar { offset: 0 },
        RefError::BadEscape { offset: 0 },
        RefError::NotUtf8,
        RefError::ControlChar,
        RefError::TooLong,
    ];
    let mut codes: Vec<&str> = errors.iter().map(RefError::code).collect();
    assert!(codes.iter().all(|code| !code.is_empty()));
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes.len(), errors.len(), "codes must be distinct");
}
