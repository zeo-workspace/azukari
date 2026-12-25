use super::*;

#[test]
fn a_named_or_prefixed_value_is_a_secret() {
    for (name, value) in [
        ("FIGMA_API_KEY", "xxxxxxxxxxxx"),
        ("GH_TOKEN", "xxxxxxxxxxxx"),
        ("APIKEY", "xxxxxxxxxxxx"),
        ("LARA_ACCESS_KEY_ID", "xxxxxxxxxxxx"),
        ("ANYTHING", "figd_x1"),
    ] {
        assert!(looks_like_secret(name, value), "{name}");
    }
}

#[test]
fn settings_references_and_expansions_are_not() {
    for (name, value) in [
        ("IMAGE_OUTPUT_DIR", "/home/someone/pictures"),
        ("KEYBOARD_LAYOUT", "us-international"),
        ("API_KEY", "short"),
        ("API_KEY", "change me please"),
        ("API_KEY", ""),
        ("API_KEY", "[azukari:FIGMA_API_KEY:f1gma000]"),
        ("API_KEY", "$FIGMA_API_KEY"),
        ("API_KEY", "prefix-${FIGMA_API_KEY}"),
    ] {
        assert!(!looks_like_secret(name, value), "{name}={value}");
    }
}

#[test]
fn headers_and_arguments_have_their_own_shape() {
    assert!(header_looks_secret("authorization", "Bearer xxxxxxxxxxxx"));
    assert!(header_looks_secret("X-Api-Key", "xxxxxxxxxxxx"));
    assert!(!header_looks_secret("Authorization", "Bearer ${TOKEN}"));
    assert!(!header_looks_secret("Accept", "application/json"));
    assert!(argument_looks_secret("--key=ghp_xxxx"));
    assert!(argument_looks_secret("ghp_xxxx"));
    assert!(!argument_looks_secret("--port=8080"));
    assert!(!argument_looks_secret("sk-"));
}
