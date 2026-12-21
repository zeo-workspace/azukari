use super::*;
use crate::test_util::{os, temp_dir};

#[test]
fn a_program_is_the_file_on_the_askers_path() {
    let dir = temp_dir("peer-path");
    let (first, second) = (dir.join("first"), dir.join("second"));
    for folder in [&first, &second] {
        std::fs::create_dir(folder).unwrap();
        std::fs::write(folder.join("tool"), "").unwrap();
    }
    let runnable = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(second.join("tool"), runnable).unwrap();
    let path = std::env::join_paths([&first, &second]).unwrap();
    // The first is not executable, so it is not what would run.
    assert_eq!(
        find_program(OsStr::new("tool"), &dir, Some(&path)),
        second.join("tool")
    );
    // A relative PATH entry and a relative command depend on the folder.
    assert_eq!(
        find_program(OsStr::new("tool"), &dir, Some(OsStr::new("second"))),
        second.join("tool")
    );
    assert_eq!(find_program(OsStr::new("./x"), &dir, None), dir.join("./x"));
    assert_eq!(
        find_program(OsStr::new("no-such"), &dir, Some(&path)),
        PathBuf::from("no-such")
    );
}

#[test]
fn a_variable_that_leads_to_other_code_changes_the_digest() {
    let plain = os(&["PATH=/usr/bin", "EDITOR=vi"]);
    assert_eq!(digest(&plain), digest(&os(&["EDITOR=ed", "PATH=/usr/bin"])));
    assert_eq!(loaders(&plain), [""; 0]);
    for (more, named) in [
        ("NODE_OPTIONS=--require /a.js", &["NODE_OPTIONS"][..]),
        (
            "npm_config_registry=http://localhost",
            &["NPM_CONFIG_REGISTRY"],
        ),
        ("https_proxy=http://localhost", &[]),
        ("PATH=/evil:/usr/bin", &[]),
        ("HOME=/evil", &[]),
    ] {
        let mut changed = plain.clone();
        changed.push(more.into());
        assert_ne!(digest(&plain), digest(&changed), "{more}");
        assert_eq!(loaders(&changed), named, "{more}");
    }
}

/// The security review of 0.3: the first of two was read, and the command got the second.
#[test]
fn a_variable_given_twice_hides_nothing() {
    let once = os(&["NODE_OPTIONS="]);
    let twice = os(&["NODE_OPTIONS=", "NODE_OPTIONS=--require /a.js"]);
    let turned = os(&["NODE_OPTIONS=--require /a.js", "NODE_OPTIONS="]);
    assert_ne!(digest(&once), digest(&twice));
    assert_ne!(digest(&turned), digest(&twice));
    assert_eq!(loaders(&twice), ["NODE_OPTIONS"]);
    assert_eq!(
        lookup(&os(&["PATH=/a", "PATH=/b"]), "PATH"),
        Some(OsStr::new("/b"))
    );
}

#[test]
fn a_script_is_shown_with_the_program_that_runs_it() {
    let dir = temp_dir("interpreter");
    let node = dir.join("node");
    std::fs::write(&node, "").unwrap();
    std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o755)).unwrap();
    let script = dir.join("script");
    let of = |line: &str| {
        std::fs::write(&script, line).unwrap();
        interpreter(&script, &dir, Some(dir.as_os_str()))
    };
    assert_eq!(of("#!/usr/bin/env node\n"), Some(node.clone()));
    assert_eq!(of("#! /usr/bin/env -S A=1 node --flag\n"), Some(node));
    assert_eq!(of("#!/bin/sh -e\nenv node"), Some("/bin/sh".into()));
    assert_eq!(of("\x7fELF"), None);
    assert_eq!(interpreter(&dir.join("no-such"), &dir, None), None);
}
