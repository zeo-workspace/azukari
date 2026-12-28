//! The fixed in-memory store behind `azukari-memstore`, so the integration and leak
//! tests drive the real exec path without a safe. Built only with `test-support`.
//! The values are fixtures, not credentials.

use crate::agent::peer::Process;
use crate::agent::window::{Change, Decision, PasswordFor, Prompter, Question, Scope};
use crate::agent_store::AgentStore;
use crate::reference::Reference;
use crate::secret::Home;
use crate::store::{InMemorySecretStore, Keeper, NewSecret, SecretStore, SecretValue, StoreError};
use std::path::PathBuf;
use std::sync::Mutex;
use zeroize::Zeroizing;

pub const FIGMA_VALUE: &[u8] = b"fixture-figma-value-0001";
pub const GITHUB_VALUE: &[u8] = b"fixture-github-pat-0002";

/// The references of the fixed store, for the tests that start the binary.
pub const FIGMA: &str = "[azukari:FIGMA_API_KEY:f1gma000]";
pub const GITHUB: &str = "[azukari:GH_TOKEN:g1thvb00]";
pub const NUL: &str = "[azukari:nv110000]";
pub const CLOSED: &str = "[azukari:c10sed00]";
pub const COPIED: &str = "[azukari:d0p00000]";
pub const BIG: &str = "[azukari:b1g00000]";
pub const NONE: &str = "[azukari:zzzzzzzz]";

pub fn store() -> InMemorySecretStore {
    InMemorySecretStore::new()
        .with_value(FIGMA, FIGMA_VALUE)
        .with_value(GITHUB, GITHUB_VALUE)
        .with_value(NUL, b"a\0b")
        .with_error(CLOSED, StoreError::SafeClosed)
        .with_error(COPIED, StoreError::Ambiguous(2))
        // Over MAX_ARG_STRLEN (128 KiB): execve refuses it with E2BIG.
        .with_value(BIG, &vec![b'a'; 200_000])
}

/// The agent when the test wrote a script for its operator, the fixed store otherwise:
/// never a safe the developer keeps.
#[derive(Debug)]
pub enum Store {
    Fixed(InMemorySecretStore),
    Agent(AgentStore),
}

impl SecretStore for Store {
    fn lookup(&self, references: &[Reference]) -> Vec<Result<Option<SecretValue>, StoreError>> {
        match self {
            Self::Fixed(store) => store.lookup(references),
            Self::Agent(store) => store.lookup(references),
        }
    }

    fn probe(&self, references: &[Reference]) -> Vec<Result<bool, StoreError>> {
        match self {
            Self::Fixed(store) => store.probe(references),
            Self::Agent(store) => store.probe(references),
        }
    }
}

impl Keeper for Store {
    fn keep(&self, secrets: &[NewSecret]) -> Result<Vec<Reference>, StoreError> {
        match self {
            Self::Fixed(store) => store.keep(secrets),
            Self::Agent(store) => store.keep(secrets),
        }
    }

    fn once_was(
        &self,
        old: &[String],
        homes: &[Home],
    ) -> Result<Vec<Option<Reference>>, StoreError> {
        match self {
            Self::Fixed(store) => store.once_was(old, homes),
            Self::Agent(store) => store.once_was(old, homes),
        }
    }
}

/// Names a file of answers, one per line, in the order they are used: `password TEXT`,
/// `release 0,2 session`, `yes`, or `no`. With `slow ` before it, it takes two seconds.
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
        drop(next);
        let answer = line.strip_prefix("slow ");
        if answer.is_some() {
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
        Ok(answer.unwrap_or(line).to_owned())
    }
}

impl Prompter for Script {
    fn password(
        &self,
        _: Process,
        what: &PasswordFor,
    ) -> Result<Option<Zeroizing<String>>, String> {
        let line = self.answer(&format!("{what:?}"))?;
        Ok(line
            .strip_prefix("password ")
            .map(|text| Zeroizing::new(text.to_owned())))
    }

    fn approve(&self, question: &Question) -> Result<Option<Decision>, String> {
        let line = self.answer(&format!("{question:?}"))?;
        let words: Vec<&str> = line.split(' ').collect();
        let positions = |text: &str| text.split(',').filter_map(|p| p.parse().ok()).collect();
        // `release 0,1 session`, or `release 0,1 session 0,2` for some of the folders.
        let (released, lasts, folders) = match words[..] {
            ["release", released, lasts] => (released, lasts, None),
            ["release", released, lasts, folders] => (released, lasts, Some(folders)),
            _ => return Ok(None),
        };
        Ok(Some(Decision {
            released: positions(released),
            folders: folders.map(positions),
            scope: Scope::of(lasts),
        }))
    }

    fn confirm(&self, change: &Change) -> Result<bool, String> {
        Ok(self.answer(&format!("{change:?}"))? == "yes")
    }
}
