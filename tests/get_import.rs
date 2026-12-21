//! `get` and `import` as programs: what reaches stdout, a file, and the exit code.
//! Through `azukari-memstore`, whose store lasts one process, so `import --apply` ending
//! in a server that starts is proved in `oo7_daemon_service.rs`.

#![cfg(feature = "test-support")]
// Tests drive the launcher as a child process, which azukari itself never does.
#![allow(clippy::disallowed_methods)]

mod common;

use azukari::fixture::GITHUB_VALUE;
use common::{contains, text};
use std::fs::File;
use std::process::{Command, Output, Stdio};

const MEMSTORE: &str = env!("CARGO_BIN_EXE_azukari-memstore");

fn output(command: &mut Command) -> Output {
    match command.output() {
        Ok(output) => output,
        Err(error) => panic!("{error}"),
    }
}

#[test]
fn get_writes_the_value_to_a_pipe_and_nothing_else() {
    let out = output(common::command(MEMSTORE).args(["get", "secret://github/pat"]));
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(out.stdout, GITHUB_VALUE);
    assert!(out.stderr.is_empty(), "{}", text(&out.stderr));
}

#[test]
fn get_refuses_what_is_not_a_pipe_before_any_lookup() {
    let path = std::env::temp_dir().join(format!("azukari-get-{}", std::process::id()));
    let targets = [
        File::create(&path),
        File::options().write(true).open("/dev/null"),
    ];
    for target in targets {
        let target = match target {
            Ok(target) => target,
            Err(error) => panic!("{error}"),
        };
        let out = output(
            common::command(MEMSTORE)
                .env("AZUKARI_LOG", "debug")
                .args(["get", "secret://github/pat"])
                .stdout(Stdio::from(target))
                .stderr(Stdio::piped()),
        );
        let stderr = text(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{stderr}");
        assert!(stderr.contains("output_refused"), "{stderr}");
        assert!(!stderr.contains("\"resolve\""), "{stderr}");
    }
    assert_eq!(std::fs::read(&path).ok(), Some(Vec::new()));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn get_that_fails_writes_nothing_to_stdout() {
    for (reference, code) in [
        ("secret://none/none", "not_found"),
        ("secret://dup/item", "ambiguous"),
        ("GITHUB_TOKEN", "not_a_reference"),
    ] {
        let out = output(common::command(MEMSTORE).args(["get", reference]));
        assert_eq!(out.status.code(), Some(2), "{reference}");
        assert!(out.stdout.is_empty(), "{reference}");
        assert!(text(&out.stderr).contains(code), "{}", text(&out.stderr));
    }
}

#[test]
fn import_shows_first_and_changes_the_file_only_with_apply() {
    let dir = std::env::temp_dir().join(format!("azukari-import-{}", std::process::id()));
    let path = dir.join(".mcp.json");
    let before =
        r#"{"mcpServers":{"gh":{"command":"gh-mcp","env":{"GH_TOKEN":"import-fixture-0007"}}}}"#;
    if let Err(error) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, before)) {
        panic!("{error}");
    }
    for apply in [false, true] {
        let mut command = common::command(MEMSTORE);
        command.env("AZUKARI_LOG", "debug").arg("import");
        if apply {
            command.arg("--apply");
        }
        let out = output(command.arg(&path));
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        for stream in [&out.stdout, &out.stderr] {
            assert!(!contains(stream, b"import-fixture"), "{}", text(stream));
        }
        let now = std::fs::read(&path).unwrap_or_default();
        assert_eq!(now == before.as_bytes(), !apply);
        assert_eq!(contains(&now, b"import-fixture"), !apply);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
