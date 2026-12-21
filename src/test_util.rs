//! Helpers shared by the unit tests.

use crate::reference::{Reference, parse};
use std::ffi::OsString;

pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime.block_on(future),
        Err(error) => panic!("runtime: {error}"),
    }
}

pub fn reference(text: &str) -> Reference {
    match parse(text) {
        Ok(reference) => reference,
        Err(error) => panic!("{text}: {error:?}"),
    }
}

pub fn os(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

pub fn env(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    pairs
        .iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect()
}

/// A fresh directory of this test's own, under the system's temporary one.
pub fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("azukari-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(error) = std::fs::create_dir_all(&dir) {
        panic!("{error}");
    }
    dir
}

pub fn write_file(path: &std::path::Path, contents: &str) {
    if let Err(error) = std::fs::write(path, contents) {
        panic!("{error}");
    }
}

pub fn read_file(path: &std::path::Path) -> String {
    match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

/// Somebody asking from a session of their own, to run `command`.
pub fn peer(session: i32, command: &str) -> crate::agent::peer::Peer {
    use crate::agent::peer::{Peer, Process, Purpose};
    let started = 1;
    Peer {
        process: Process {
            pid: session + 1000,
            started,
        },
        session: Process {
            pid: session,
            started,
        },
        session_name: "zeo-fixture".to_owned(),
        purpose: Purpose {
            folder: "/work".into(),
            handed: true,
            program: "/usr/bin/tool".into(),
            interpreter: None,
            command: command.split(' ').map(str::to_owned).collect(),
            environment: String::new(),
            loaders: Vec::new(),
        },
    }
}
