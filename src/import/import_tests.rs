use super::*;
use crate::log::MemorySink;
use crate::reference::parse;
use crate::store::{InMemorySecretStore, SecretStore, StoreError};
use crate::test_util::{read_file, temp_dir, write_file};
use std::cell::RefCell;

const MCP: &str = r#"{"mcpServers":{"a":{"command":"x","env":{"A_KEY":"value-one-1111"}},"b":{"command":"y","env":{"B_KEY":"value-two-2222"}}}}"#;

/// The old keyring: what it holds, and what it was asked for.
#[derive(Default)]
struct FakeKeyring {
    items: Vec<(&'static str, &'static str, &'static str)>,
    asked: RefCell<Vec<String>>,
}

impl OldPlace for FakeKeyring {
    fn read(&self, service: &str, account: &str) -> Result<SecretValue, String> {
        self.asked.borrow_mut().push(format!("{service}/{account}"));
        self.items
            .iter()
            .find(|(s, a, _)| (*s, *a) == (service, account))
            .map(|(.., value)| SecretValue::new(value.as_bytes().to_vec()))
            .ok_or_else(|| "not in the keyring".to_owned())
    }
}

struct Run {
    code: u8,
    out: String,
    log: String,
}

fn request(path: &Path, apply: bool) -> Request {
    Request {
        apply,
        names: Vec::new(),
        file: path.to_owned(),
        home: None,
        code_only: false,
    }
}

fn run_with(request: &Request, store: &InMemorySecretStore, old: &FakeKeyring) -> Run {
    let sink = MemorySink::default();
    let logger = Logger::new(Level::Debug, Box::new(sink.clone()));
    let mut out = Vec::new();
    let code = import(request, store, old, &logger, &mut out);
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

fn run_on(path: &Path, store: &InMemorySecretStore, apply: bool) -> Run {
    run_with(&request(path, apply), store, &FakeKeyring::default())
}

fn file(name: &str, contents: &str) -> PathBuf {
    let path = temp_dir(name).join(".mcp.json");
    write_file(&path, contents);
    path
}

/// The value behind the reference that `text` holds after `before`.
fn value_after(store: &InMemorySecretStore, text: &str, before: &str) -> Vec<u8> {
    let rest = text.split_once(before).unwrap().1;
    let end = rest.find(']').unwrap() + 1;
    let reference = parse(&rest[..end]).unwrap();
    let answer = store.lookup(&[reference]).remove(0);
    answer.unwrap().unwrap().to_vec()
}

#[test]
fn without_apply_neither_the_file_nor_the_safe_is_touched() {
    let path = file("import-dry", MCP);
    let store = InMemorySecretStore::new();
    let run = run_on(&path, &store, false);
    assert_eq!(run.code, 0, "{}", run.log);
    assert!(
        run.out.contains("[azukari:A_KEY:…]  in the shared safe"),
        "{}",
        run.out
    );
    assert!(run.out.contains("--apply"), "{}", run.out);
    assert_eq!(read_file(&path), MCP);
    assert_eq!(store.lookups() + store.contents().len(), 0);
}

#[test]
fn apply_stores_every_key_and_leaves_references() {
    let path = file("import-apply", MCP);
    let store = InMemorySecretStore::new();
    let run = run_on(&path, &store, true);
    assert_eq!(run.code, 0, "{}", run.log);
    let text = read_file(&path);
    assert!(!text.contains("value-"), "{text}");
    assert_eq!(
        value_after(&store, &text, r#""A_KEY":""#),
        b"value-one-1111"
    );
    assert_eq!(
        value_after(&store, &text, r#""B_KEY":""#),
        b"value-two-2222"
    );
    assert!(text.contains(r#""A_KEY":"[azukari:A_KEY:"#), "{text}");
    assert_eq!(store.contents()[0].2.service, "a");
    // Every reference printed is one that was written.
    let printed = crate::reference::scan(&run.out);
    assert_eq!(printed.iter().filter(|one| one.parsed.is_ok()).count(), 2);
}

#[test]
fn the_form_with_the_code_alone_shows_no_variable() {
    let path = file("import-code", MCP);
    let request = Request {
        code_only: true,
        ..request(&path, true)
    };
    let store = InMemorySecretStore::new();
    let run = run_with(&request, &store, &FakeKeyring::default());
    assert_eq!(run.code, 0, "{}", run.log);
    let text = read_file(&path);
    assert!(!text.contains("[azukari:A_KEY"), "{text}");
    assert_eq!(
        value_after(&store, &text, r#""A_KEY":""#),
        b"value-one-1111"
    );
}

#[test]
fn any_failure_leaves_the_file_as_it_was() {
    let broken = |error| InMemorySecretStore::broken(error);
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
        (
            "down",
            broken(StoreError::Unavailable("gone".into())),
            "unavailable",
        ),
        ("no-safe", broken(StoreError::NoSafe), "azukari init"),
        ("no", broken(StoreError::Denied), "denied"),
    ] {
        let path = file(&format!("import-fail-{name}"), MCP);
        let run = run_on(&path, &store, true);
        assert_eq!(run.code, 2, "{name}");
        assert!(run.log.contains(reason), "{name}: {}", run.log);
        assert_eq!(read_file(&path), MCP, "{name}");
    }
}

#[test]
fn a_second_run_after_a_failure_stores_nothing_twice() {
    let store = InMemorySecretStore::new();
    let path = file("import-again", MCP);
    assert_eq!(run_on(&path, &store, true).code, 0);
    write_file(&path, MCP);
    assert_eq!(run_on(&path, &store, true).code, 0);
    assert_eq!(store.contents().len(), 2);
}

#[test]
fn a_programs_file_goes_to_the_shared_safe_with_the_folders_name() {
    let dir = temp_dir("import-env").join(".bentoo");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("secrets");
    write_file(&path, "GITHUB_TOKEN=value-one-1111\nCITY=Campinas\n");
    let store = InMemorySecretStore::new();
    let run = run_on(&path, &store, true);
    assert_eq!(run.code, 0, "{}", run.log);
    let (reference, home, details) = store.contents().remove(0);
    assert_eq!(
        read_file(&path),
        format!("GITHUB_TOKEN={reference}\nCITY=Campinas\n")
    );
    assert_eq!((home, details.site.as_str()), (Home::Shared, "bentoo"));
    assert!(run.out.contains("azukari get"), "{}", run.out);
}

#[test]
fn a_projects_file_goes_to_the_projects_safe_unless_told() {
    let dir = temp_dir("import-project");
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::create_dir_all(dir.join("web")).unwrap();
    let dir = dir.canonicalize().unwrap();
    let path = dir.join("web/.env");
    let text = "GITHUB_TOKEN=value-one-1111\n";
    for (place, expected) in [
        (None, Home::Around(dir.join("web"))),
        (Some(Where::Shared), Home::Shared),
        (
            Some(Where::Project(dir.join("web"))),
            Home::Project(dir.join("web")),
        ),
    ] {
        write_file(&path, text);
        let store = InMemorySecretStore::new();
        let request = Request {
            home: place,
            ..request(&path, true)
        };
        let run = run_with(&request, &store, &FakeKeyring::default());
        assert_eq!(run.code, 0, "{}", run.log);
        assert_eq!(store.contents()[0].1, expected);
    }
    let shown = run_on(&path, &InMemorySecretStore::new(), false).out;
    assert!(!shown.contains("GITHUB_TOKEN"), "imported already: {shown}");
}

/// `~/.claude.json` has the servers of every project; each goes to its own safe.
#[test]
fn claude_codes_file_sends_each_key_to_its_project() {
    let text = r#"{"mcpServers":{"a":{"command":"x","env":{"A_KEY":"value-one-1111"}}},
"projects":{"/w/site":{"mcpServers":{"b":{"command":"y","env":{"B_KEY":"value-two-2222"}}}}}}"#;
    let path = temp_dir("import-claude").join(".claude.json");
    write_file(&path, text);
    let store = InMemorySecretStore::new();
    let run = run_on(&path, &store, true);
    assert_eq!(run.code, 0, "{}", run.log);
    let homes: Vec<_> = store.contents().into_iter().map(|one| one.1).collect();
    assert_eq!(homes, [Home::Shared, Home::Around("/w/site".into())]);
    assert!(run.out.contains("Close Claude Code first"), "{}", run.out);
    assert!(run.out.contains("in the safe of /w/site"), "{}", run.out);
}

const SETTINGS: &str = r#"// Zeo's settings
{
  "context_servers": {
    "figma": {"env": {"FIGMA_API_KEY": "secret://zeo-mcp/figma.FIGMA_API_KEY"}},
    "again": {"env": {"FIGMA": "SECRET://zeo-mcp/figma.FIGMA_API_KEY"}},
    "gone": {"env": {"GONE_KEY": "secret://zeo-mcp/gone.GONE_KEY"}},
  },
}
"#;

fn figma() -> FakeKeyring {
    FakeKeyring {
        items: vec![("zeo-mcp", "figma.FIGMA_API_KEY", "value-one-1111")],
        ..FakeKeyring::default()
    }
}

/// The operator's own case: settings with comments that azukari 0.3 references are in.
#[test]
fn old_references_are_replaced_and_a_lost_one_stays() {
    let path = temp_dir("import-old").join("settings.json");
    write_file(&path, SETTINGS);
    let (store, old) = (InMemorySecretStore::new(), figma());
    let dry = run_with(&request(&path, false), &store, &old);
    assert_eq!(dry.code, 0, "{}", dry.log);
    assert!(
        dry.out.contains("- secret://zeo-mcp/figma.FIGMA_API_KEY"),
        "{}",
        dry.out
    );
    assert!(old.asked.borrow().is_empty(), "a plan reads no keyring");

    let run = run_with(&request(&path, true), &store, &old);
    assert_eq!(run.code, 2, "one was left behind");
    assert!(run.log.contains("left_behind"), "{}", run.log);
    let [(reference, _, details)] = store.contents().try_into().unwrap();
    assert_eq!(details.service, "figma");
    let code = reference.short();
    let expected = SETTINGS
        .replace(
            "secret://zeo-mcp/figma.FIGMA_API_KEY",
            &reference.to_string(),
        )
        .replace(
            "SECRET://zeo-mcp/figma.FIGMA_API_KEY",
            &reference.to_string(),
        );
    assert_eq!(read_file(&path), expected, "{code}");
    assert!(
        run.out
            .contains("secret://zeo-mcp/gone.GONE_KEY: not in the keyring"),
        "{}",
        run.out
    );
    assert!(
        run.out
            .contains("secret-tool clear service 'zeo-mcp' account 'figma.FIGMA_API_KEY'"),
        "{}",
        run.out
    );
    // Once: the second spelling was the same secret.
    assert_eq!(old.asked.borrow().len(), 2);
}

/// The same secret in two files is one entry, even when the keyring has let it go.
#[test]
fn a_reference_moved_before_is_known_without_the_keyring() {
    let path = temp_dir("import-known").join("other.yaml");
    write_file(&path, "key: secret://zeo-mcp/figma.FIGMA_API_KEY\n");
    let known = "[azukari:FIGMA_API_KEY:f1gma000]";
    let store = InMemorySecretStore::new().with_old(
        known,
        "secret://zeo-mcp/figma.FIGMA_API_KEY",
        b"value-one-1111",
    );
    let old = FakeKeyring::default();
    let run = run_with(&request(&path, true), &store, &old);
    assert_eq!(run.code, 0, "{}", run.log);
    assert_eq!(read_file(&path), format!("key: \"{known}\"\n"));
    assert!(old.asked.borrow().is_empty());
}

#[test]
fn nothing_found_changes_nothing() {
    let path = temp_dir("import-lost").join("notes.md");
    let text = "Write secret://SERVICE/ACCOUNT there.\n";
    write_file(&path, text);
    let run = run_on(&path, &InMemorySecretStore::new(), true);
    assert_eq!(run.code, 2);
    assert_eq!(read_file(&path), text);
    assert!(!run.out.contains("Done"), "{}", run.out);
}

#[test]
fn nothing_to_move_is_a_success_and_a_wrong_file_is_not() {
    let path = file("import-none", r#"{"mcpServers":{}}"#);
    let store = InMemorySecretStore::new();
    let run = run_on(&path, &store, true);
    assert_eq!((run.code, store.lookups()), (0, 0));
    let path = file("import-wrong", r#"{"context_servers":{}}"#);
    let run = run_on(&path, &store, true);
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
    let run = run_on(&path, &store, false);
    assert_eq!(run.code, 0, "{}", run.log);
    assert!(
        run.out.contains("a  Authorization: a header"),
        "{}",
        run.out
    );
    assert!(!run.out.contains("--apply"), "{}", run.out);

    let run = run_on(&path.with_file_name("missing"), &store, false);
    assert_eq!(run.code, 2);
    assert!(run.log.contains("No such file"), "{}", run.log);
}

#[test]
fn a_file_with_nothing_to_report_has_no_list() {
    let run = run_on(
        &file("import-plain", MCP),
        &InMemorySecretStore::new(),
        false,
    );
    assert!(!run.out.contains("Not moved"), "{}", run.out);
}

#[test]
fn a_name_cannot_drive_the_terminal() {
    let path = file(
        "import-escape",
        "{\"mcpServers\":{\"a\\u001b[31m\":{\"command\":\"x\",\"env\":{\"A_KEY\":\"value-one-1111\"}}}}",
    );
    let run = run_on(&path, &InMemorySecretStore::new(), false);
    assert!(!run.out.contains('\u{1b}'), "{:?}", run.out);
}
