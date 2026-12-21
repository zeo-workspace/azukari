use super::*;
use crate::log::MemorySink;
use crate::store::InMemorySecretStore;
use crate::test_util::{block_on, os, read_file, reference, temp_dir, write_file};

const MCP: &str = r#"{"mcpServers":{"a":{"command":"x","env":{"A_KEY":"value-one-1111"}},"b":{"command":"y","env":{"B_KEY":"value-two-2222"}}}}"#;

struct Run {
    code: u8,
    out: String,
    log: String,
}

fn run_on(path: &Path, store: &InMemorySecretStore, apply: bool, names: &[&str]) -> Run {
    let sink = MemorySink::default();
    let logger = Logger::new(Level::Debug, Box::new(sink.clone()));
    let request = Request {
        apply,
        names: os(names),
        file: path.to_owned(),
    };
    let mut out = Vec::new();
    let code = block_on(import(
        &request,
        store,
        Duration::from_millis(200),
        &logger,
        &mut out,
    ));
    let run = Run {
        code,
        out: String::from_utf8_lossy(&out).into_owned(),
        log: sink.contents(),
    };
    for text in [&run.out, &run.log] {
        assert!(
            !text.contains("value-one") && !text.contains("value-two"),
            "{text}"
        );
    }
    run
}

fn file(name: &str, contents: &str) -> PathBuf {
    let path = temp_dir(name).join(".mcp.json");
    write_file(&path, contents);
    path
}

fn stored(store: &InMemorySecretStore, text: &str) -> Vec<u8> {
    match block_on(store.lookup(&reference(text))) {
        Ok(Some(value)) => value.to_vec(),
        other => panic!("{text}: {other:?}"),
    }
}

#[test]
fn without_apply_neither_the_file_nor_the_keyring_is_touched() {
    let path = file("import-dry", MCP);
    let store = InMemorySecretStore::new();
    let run = run_on(&path, &store, false, &[]);
    assert_eq!(run.code, 0, "{}", run.log);
    assert!(run.out.contains("secret://zeo-mcp/a.A_KEY"), "{}", run.out);
    assert!(run.out.contains("--apply"), "{}", run.out);
    assert_eq!(read_file(&path), MCP);
    assert_eq!(store.lookups() + store.probes(), 0);
}

#[test]
fn apply_stores_every_key_and_leaves_references() {
    let path = file("import-apply", MCP);
    let store = InMemorySecretStore::new();
    let run = run_on(&path, &store, true, &[]);
    assert_eq!(run.code, 0, "{}", run.log);
    assert_eq!(
        stored(&store, "secret://zeo-mcp/a.A_KEY"),
        b"value-one-1111"
    );
    assert_eq!(
        stored(&store, "secret://zeo-mcp/b.B_KEY"),
        b"value-two-2222"
    );
    let text = read_file(&path);
    assert!(!text.contains("value-"), "{text}");
    assert!(
        text.contains(r#""A_KEY":"secret://zeo-mcp/a.A_KEY""#),
        "{text}"
    );
}

#[test]
fn a_stored_value_is_reused_and_another_is_never_overwritten() {
    let path = file("import-beside", MCP);
    let store = InMemorySecretStore::new()
        .with_value("zeo-mcp", "a.A_KEY", b"value-one-1111")
        .with_value("zeo-mcp", "b.B_KEY", b"another")
        .with_ambiguous("zeo-mcp", "b.B_KEY-2", 2);
    let run = run_on(&path, &store, true, &[]);
    assert_eq!(run.code, 0, "{}", run.log);
    let text = read_file(&path);
    assert!(text.contains(r#""secret://zeo-mcp/a.A_KEY""#), "{text}");
    assert!(text.contains(r#""secret://zeo-mcp/b.B_KEY-3""#), "{text}");
    assert_eq!(stored(&store, "secret://zeo-mcp/b.B_KEY"), b"another");
}

#[test]
fn any_failure_leaves_the_file_as_it_was() {
    for (name, store, reason) in [
        (
            "read-only",
            InMemorySecretStore::new().read_only(),
            "store_error",
        ),
        (
            "garbled",
            InMemorySecretStore::new().garbling(),
            "read_back_differs",
        ),
        ("down", InMemorySecretStore::unavailable(), "unavailable"),
        (
            "locked",
            InMemorySecretStore::new().with_locked("zeo-mcp", "b.B_KEY"),
            "locked",
        ),
        (
            "hang",
            InMemorySecretStore::new().with_hang("zeo-mcp", "b.B_KEY"),
            "timeout",
        ),
    ] {
        let path = file(&format!("import-fail-{name}"), MCP);
        let run = run_on(&path, &store, true, &[]);
        assert_eq!(run.code, 2, "{name}");
        assert!(run.log.contains(reason), "{name}: {}", run.log);
        assert_eq!(read_file(&path), MCP, "{name}");
    }
}

#[test]
fn a_second_run_after_a_failure_finishes_the_work() {
    let path = file("import-again", MCP);
    let first = InMemorySecretStore::new().with_locked("zeo-mcp", "b.B_KEY");
    assert_eq!(run_on(&path, &first, true, &[]).code, 2);
    // The first key was stored; the second store holds it and nothing is locked now.
    let value = stored(&first, "secret://zeo-mcp/a.A_KEY");
    let second = InMemorySecretStore::new().with_value("zeo-mcp", "a.A_KEY", &value);
    assert_eq!(run_on(&path, &second, true, &[]).code, 0);
    assert!(read_file(&path).contains(r#""secret://zeo-mcp/a.A_KEY""#));
}

#[test]
fn an_env_file_is_named_after_its_folder() {
    let dir = temp_dir("import-env").join(".bentoo");
    if let Err(error) = std::fs::create_dir_all(&dir) {
        panic!("{error}");
    }
    let path = dir.join("secrets");
    write_file(&path, "GITHUB_TOKEN=value-one-1111\nCITY=Campinas\n");
    let store = InMemorySecretStore::new();
    let run = run_on(&path, &store, true, &[]);
    assert_eq!(run.code, 0, "{}", run.log);
    assert_eq!(
        read_file(&path),
        "GITHUB_TOKEN=secret://bentoo/GITHUB_TOKEN\nCITY=Campinas\n"
    );
    assert!(run.out.contains("azukari get"), "{}", run.out);
}

#[test]
fn nothing_to_move_is_a_success_and_a_wrong_file_is_not() {
    let path = file("import-none", r#"{"mcpServers":{}}"#);
    let store = InMemorySecretStore::new();
    let run = run_on(&path, &store, true, &[]);
    assert_eq!((run.code, store.lookups()), (0, 0));
    let path = file("import-wrong", r#"{"context_servers":{}}"#);
    let run = run_on(&path, &store, true, &[]);
    assert_eq!(run.code, 2);
    assert!(run.log.contains("no_mcp_servers"), "{}", run.log);
}

#[test]
fn a_key_that_stays_is_listed_and_a_missing_file_says_so() {
    let path = file(
        "import-skipped",
        r#"{"mcpServers":{"a":{"url":"https://example.com","headers":{"Authorization":"value-one-1111"}}}}"#,
    );
    let store = InMemorySecretStore::new();
    let run = run_on(&path, &store, false, &[]);
    assert_eq!(run.code, 0, "{}", run.log);
    assert!(
        run.out.contains("a  Authorization: a header"),
        "{}",
        run.out
    );
    assert!(!run.out.contains("--apply"), "{}", run.out);

    let run = run_on(&path.with_file_name("missing"), &store, false, &[]);
    assert_eq!(run.code, 2);
    assert!(run.log.contains("No such file"), "{}", run.log);
}

#[test]
fn a_file_with_nothing_to_report_has_no_list() {
    let run = run_on(
        &file("import-plain", MCP),
        &InMemorySecretStore::new(),
        false,
        &[],
    );
    assert!(!run.out.contains("Not moved"), "{}", run.out);
}

#[test]
fn claude_code_is_named_when_its_own_file_is_imported() {
    let path = temp_dir("import-claude").join(".claude.json");
    write_file(&path, MCP);
    let run = run_on(&path, &InMemorySecretStore::new(), false, &[]);
    assert!(run.out.contains("Close Claude Code first"), "{}", run.out);
}

#[test]
fn a_name_cannot_drive_the_terminal() {
    let path = file(
        "import-escape",
        "{\"mcpServers\":{\"a\\u001b[31m\":{\"command\":\"x\",\"env\":{\"A_KEY\":\"value-one-1111\"}}}}",
    );
    let run = run_on(&path, &InMemorySecretStore::new(), false, &[]);
    assert!(!run.out.contains('\u{1b}'), "{:?}", run.out);
}
