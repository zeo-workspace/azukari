//! Helpers shared by the unit tests.

use crate::reference::{Id, Reference, parse};
use std::ffi::OsString;

pub fn id(text: &str) -> Id {
    match Id::parse(text) {
        Some(id) => id,
        None => panic!("{text} is not an id"),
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
            identity: command.split(' ').map(str::to_owned).collect(),
            environment: String::new(),
            loaders: Vec::new(),
        },
        command: command.split(' ').map(str::to_owned).collect(),
        sends: Vec::new(),
        optional: Vec::new(),
        seat: None,
    }
}

/// A shell script that stands in for a window. `$WAS` is the PATH it was given.
pub fn program(dir: &std::path::Path, name: &str, text: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    write_file(
        &path,
        &format!("#!/bin/sh\nWAS=$PATH PATH=/usr/bin:/bin\n{text}"),
    );
    if let Err(error) = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)) {
        panic!("{error}");
    }
    path
}

/// Damages text and bytes the way a broken disk, an interrupted write or a hostile file
/// would. Seeded, so that a failure comes back on the next run.
pub struct Damage(u64);

impl Damage {
    pub fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    pub fn below(&mut self, limit: usize) -> usize {
        // xorshift64
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % (limit.max(1) as u64)).unwrap_or(0)
    }

    /// `bytes` with one to four changes; `pieces` are what this format is sensitive to.
    pub fn spoil(&mut self, bytes: &[u8], pieces: &[&[u8]]) -> Vec<u8> {
        let mut out = bytes.to_vec();
        for _ in 0..=self.below(4) {
            let at = self.below(out.len());
            let end = (at + 1 + self.below(24)).min(out.len());
            match self.below(6) {
                0 if at < out.len() => out[at] = u8::try_from(self.below(256)).unwrap_or(0),
                1 if at < out.len() => out[at] ^= 1 << self.below(8),
                2 => drop(out.drain(at..end)),
                3 => {
                    let copy = out[at..end].to_vec();
                    let to = self.below(out.len());
                    out.splice(to..to, copy);
                }
                4 => out.truncate(at),
                _ => {
                    let piece = pieces[self.below(pieces.len())];
                    out.splice(at..at, piece.iter().copied());
                }
            }
        }
        out
    }
}
