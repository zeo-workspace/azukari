//! The fixed in-memory store behind `azukari-memstore`, so the integration and leak
//! tests drive the real exec path without any D-Bus. Built only with `test-support`.
//! The values are fixtures, not credentials.

use crate::agent::broker::{Decision, PasswordFor, Prompter, Question, Scope};
use crate::store::InMemorySecretStore;
use std::path::PathBuf;
use std::sync::Mutex;
use zeroize::Zeroizing;

pub const FIGMA_VALUE: &[u8] = b"fixture-figma-value-0001";
pub const GITHUB_VALUE: &[u8] = b"fixture-github-pat-0002";

pub fn store() -> InMemorySecretStore {
    InMemorySecretStore::new()
        .with_value("figma", "api-key", FIGMA_VALUE)
        .with_value("github", "pat", GITHUB_VALUE)
        .with_value("nul", "value", b"a\0b")
        .with_locked("wallet", "locked")
        .with_hang("slow", "item")
        .with_ambiguous("dup", "item", 2)
        // Over MAX_ARG_STRLEN (128 KiB): execve refuses it with E2BIG.
        .with_value("big", "value", &vec![b'a'; 200_000])
}

/// Names a file of answers, one per line, in the order they are used: `password TEXT`,
/// `release 0,2 session`, `slow release 0 session` (after two seconds), or `no`.
pub const SCRIPT: &str = "AZUKARI_TEST_SCRIPT";

/// The operator of the integration tests. What was asked is appended to `FILE.asked`.
#[derive(Debug)]
pub struct Script {
    path: Option<PathBuf>,
    next: Mutex<usize>,
}

impl Script {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            next: Mutex::new(0),
        }
    }

    fn answer(&self, asked: &str) -> Result<String, String> {
        use std::io::Write;
        let path = self.path.as_ref().ok_or("no script")?;
        let mut next = self.next.lock().map_err(|e| e.to_string())?;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path.with_extension("asked"))
            .and_then(|mut file| writeln!(file, "{asked}"))
            .map_err(|e| e.to_string())?;
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let line = text.lines().nth(*next).ok_or("the script ended")?;
        *next += 1;
        Ok(line.to_owned())
    }
}

impl Prompter for Script {
    fn password(&self, what: &PasswordFor) -> Result<Option<Zeroizing<String>>, String> {
        let line = self.answer(&format!("{what:?}"))?;
        Ok(line
            .strip_prefix("password ")
            .map(|text| Zeroizing::new(text.to_owned())))
    }

    fn approve(&self, question: &Question) -> Result<Option<Decision>, String> {
        let mut line = self.answer(&format!("{question:?}"))?;
        if let Some(rest) = line.strip_prefix("slow ") {
            std::thread::sleep(std::time::Duration::from_secs(2));
            line = rest.to_owned();
        }
        let words: Vec<&str> = line.split(' ').collect();
        let ["release", positions, lasts] = words[..] else {
            return Ok(None);
        };
        Ok(Some(Decision {
            released: positions
                .split(',')
                .filter_map(|p| p.parse().ok())
                .collect(),
            scope: match lasts {
                "session" => Scope::Session,
                "hour" => Scope::Hour,
                _ => Scope::Once,
            },
        }))
    }
}
