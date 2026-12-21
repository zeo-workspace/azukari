//! The agent's safe: a `KeePass` file (`.kdbx`), so `KeePassXC` can edit it and azukari owns
//! no format of its own.
//!
//! - An entry is a secret when its **group** is the service and its **title** the account.
//!   The value is its password. The recycle bin does not count.
//! - The entry's field `azukari.policy` says how it is released (`Policy`).
//! - What the operator approved for good (`project`) is kept in here too: in a plain file,
//!   any process could approve itself.
//! - A save goes to a copy, which is read back and compared before it takes the file's
//!   place. The Rust crate's writer is young; this is what makes it safe to use
//!   (measured 2026-12-21 against `KeePassXC` 2.8.0).

mod header;

use crate::reference::Reference;
use crate::store::SecretValue;
use keepass::config::{DatabaseConfig, KdfConfig};
use keepass::db::{EntryId, EntryRef, GroupId, fields};
use keepass::{Database, DatabaseKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// The service azukari keeps its own entries under; no reference to it is ever released.
pub const OWN_SERVICE: &str = "azukari";
const RULES_TITLE: &str = "approved-projects";
const POLICY_FIELD: &str = "azukari.policy";
/// About 0.3 s here. The crate's own default takes 1 MiB, which a GPU likes.
const ITERATIONS: u64 = if cfg!(test) { 1 } else { 8 };
const MEMORY: u64 = if cfg!(test) { 64 } else { 128 * 1024 } * 1024;
/// A safe of keys is a few kilobytes; this only bounds what is read into memory.
const MAX_FILE: u64 = 64 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SafeError {
    NotFound,
    AlreadyExists,
    NotASafe,
    /// KDBX 3: readable, but the crate cannot write it back.
    OldFormat,
    Unsupported(&'static str),
    Damaged(&'static str),
    WrongPassword,
    /// Somebody else (`KeePassXC`) saved the file since it was opened.
    ChangedOnDisk,
    /// The copy did not read back as what was saved.
    NotVerified,
    Taken,
    Io(String),
    Other(String),
}

impl fmt::Display for SafeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("there is no safe yet; create one with azukari init"),
            Self::AlreadyExists => f.write_str("the safe already exists"),
            Self::NotASafe => f.write_str("the file is not a KeePass file"),
            Self::OldFormat => f.write_str(
                "the file is in the older KDBX 3 format; in KeePassXC, Database Security, \
                 choose KDBX 4 and save",
            ),
            Self::Unsupported(what) | Self::Damaged(what) => write!(f, "{what}"),
            Self::WrongPassword => f.write_str("wrong password"),
            Self::ChangedOnDisk => {
                f.write_str("the safe was changed by another program; try again")
            }
            Self::NotVerified => {
                f.write_str("the new copy did not read back equal; the safe was not changed")
            }
            Self::Taken => f.write_str("the safe already holds a value under this name"),
            Self::Io(detail) | Self::Other(detail) => f.write_str(detail),
        }
    }
}

/// How a secret is released. An unknown word in the entry is the strictest reading that
/// still works, `Each`: a typo must not make a secret easier to get.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Policy {
    /// Asked once per folder and command, then remembered in the safe.
    Project,
    /// Asked once per session.
    #[default]
    Session,
    /// Asked every time.
    Each,
    /// Asked every time, with the safe's password.
    EachPassword,
}

impl Policy {
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "project" => Some(Self::Project),
            "session" => Some(Self::Session),
            "each" => Some(Self::Each),
            "each+password" => Some(Self::EachPassword),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Session => "session",
            Self::Each => "each",
            Self::EachPassword => "each+password",
        }
    }
}

/// What the safe holds under a reference.
#[derive(Debug)]
pub enum Found {
    Nothing,
    One(Policy),
    Many(usize),
}

/// An approval kept for good: this folder, this command, this secret.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Rule {
    pub folder: String,
    pub program: String,
    pub interpreter: Option<String>,
    pub command: Vec<String>,
    pub environment: String,
    pub reference: String,
}

pub struct Safe {
    path: PathBuf,
    database: Database,
    key: DatabaseKey,
    /// Of the file as last read or written, to notice another program's save.
    digest: [u8; 32],
}

impl fmt::Debug for Safe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Safe")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl Safe {
    /// Creates an empty safe. Never replaces a file.
    pub fn create(path: &Path, password: &str) -> Result<Self, SafeError> {
        if path.symlink_metadata().is_ok() {
            return Err(SafeError::AlreadyExists);
        }
        let folder = path.parent().ok_or(SafeError::NotFound)?;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)
            .map_err(|e| io(&e))?;
        let mut config = DatabaseConfig::default();
        config.kdf_config = KdfConfig::Argon2id {
            iterations: ITERATIONS,
            memory: MEMORY,
            parallelism: 2,
            version: argon2::Version::Version13,
        };
        let mut database = Database::with_config(config);
        database.meta.database_name = Some("azukari".to_owned());
        let key = DatabaseKey::new().with_password(password);
        let bytes = verified_bytes(&database, &key)?;
        write_file(path, &bytes, true)?;
        Ok(Self {
            path: path.to_owned(),
            database,
            key,
            digest: digest(&bytes),
        })
    }

    pub fn open(path: &Path, password: &str) -> Result<Self, SafeError> {
        let bytes = read_file(path)?;
        let key = DatabaseKey::new().with_password(password);
        let database = parse(&bytes, &key)?;
        Ok(Self {
            path: path.to_owned(),
            database,
            key,
            digest: digest(&bytes),
        })
    }

    /// Whether `password` opens the file, for `each+password`.
    pub fn accepts(&self, password: &str) -> Result<bool, SafeError> {
        let key = DatabaseKey::new().with_password(password);
        match parse(&read_file(&self.path)?, &key) {
            Ok(_) => Ok(true),
            Err(SafeError::WrongPassword) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Takes in what `KeePassXC` saved since the last look. A file the known password no
    /// longer opens is an error: the caller closes the safe and asks again.
    pub fn refresh(&mut self) -> Result<(), SafeError> {
        let bytes = read_file(&self.path)?;
        let now = digest(&bytes);
        if now != self.digest {
            self.database = parse(&bytes, &self.key)?;
            self.digest = now;
        }
        Ok(())
    }

    pub fn find(&self, reference: &Reference) -> Found {
        let mut matches = self.matching(reference);
        match (matches.next(), matches.count()) {
            (None, _) => Found::Nothing,
            (Some(entry), 0) => Found::One(policy_of(&entry)),
            (Some(_), more) => Found::Many(more + 1),
        }
    }

    pub fn value(&self, reference: &Reference) -> Option<SecretValue> {
        let mut matches = self.matching(reference);
        let entry = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        entry
            .get_password()
            .map(|value| SecretValue::new(value.as_bytes().to_vec()))
    }

    /// How many secrets it holds, for `status`.
    pub fn len(&self) -> usize {
        self.database
            .iter_all_entries()
            .filter(|entry| self.counts(entry) && entry.parent().name != OWN_SERVICE)
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Stores a value. `replace` keeps the old one in the entry's history, where
    /// `KeePassXC` shows it.
    pub fn put(
        &mut self,
        reference: &Reference,
        value: &str,
        policy: Option<Policy>,
        replace: bool,
    ) -> Result<(), SafeError> {
        self.refresh()?;
        let known: Vec<EntryId> = self.matching(reference).map(|entry| entry.id()).collect();
        let entry = match (known.as_slice(), replace) {
            ([], _) => None,
            ([one], true) => Some(*one),
            _ => return Err(SafeError::Taken),
        };
        let account = reference.account().to_owned();
        self.change(|database| {
            if let Some(id) = entry {
                let mut entry = database.entry_mut(id)?;
                entry.edit_tracking(|entry| {
                    entry.set_protected(fields::PASSWORD, value);
                    if let Some(policy) = policy {
                        entry.set_unprotected(POLICY_FIELD, policy.word());
                    }
                });
            } else {
                let group = group_named(database, reference.service());
                let mut group = database.group_mut(group)?;
                let mut entry = group.add_entry();
                entry.set_unprotected(fields::TITLE, account);
                entry.set_protected(fields::PASSWORD, value);
                entry.set_unprotected(POLICY_FIELD, policy.unwrap_or_default().word());
            }
            Some(())
        })
    }

    pub fn rules(&self) -> Vec<Rule> {
        self.rules_entry()
            .and_then(|entry| {
                entry
                    .get_password()
                    .and_then(|text| serde_json::from_str(text).ok())
            })
            .unwrap_or_default()
    }

    /// Remembers approvals for good; does nothing when they are all known.
    pub fn remember(&mut self, new: &[Rule]) -> Result<(), SafeError> {
        self.refresh()?;
        let mut rules = self.rules();
        let before = rules.len();
        for rule in new {
            if !rules.contains(rule) {
                rules.push(rule.clone());
            }
        }
        if rules.len() == before {
            return Ok(());
        }
        let text = serde_json::to_string(&rules).map_err(|e| SafeError::Other(e.to_string()))?;
        let known = self.rules_entry().map(|entry| entry.id());
        self.change(|database| {
            if let Some(id) = known {
                database
                    .entry_mut(id)?
                    .set_protected(fields::PASSWORD, text);
            } else {
                let group = group_named(database, OWN_SERVICE);
                let mut group = database.group_mut(group)?;
                let mut entry = group.add_entry();
                entry.set_unprotected(fields::TITLE, RULES_TITLE);
                entry.set_protected(fields::PASSWORD, text);
            }
            Some(())
        })
    }

    fn rules_entry(&self) -> Option<EntryRef<'_>> {
        self.database.iter_all_entries().find(|entry| {
            self.counts(entry)
                && entry.parent().name == OWN_SERVICE
                && entry.get_title() == Some(RULES_TITLE)
        })
    }

    fn matching<'a>(&'a self, reference: &'a Reference) -> impl Iterator<Item = EntryRef<'a>> {
        self.database.iter_all_entries().filter(move |entry| {
            entry.get_title() == Some(reference.account())
                && entry.parent().name == reference.service()
                && self.counts(entry)
        })
    }

    /// Not in the recycle bin, at any depth.
    fn counts(&self, entry: &EntryRef<'_>) -> bool {
        let Some(bin) = self.database.recycle_bin().map(|bin| bin.id()) else {
            return true;
        };
        let mut id = entry.parent().id();
        loop {
            if id == bin {
                return false;
            }
            let Some(parent) = self
                .database
                .group(id)
                .and_then(|g| g.parent().map(|p| p.id()))
            else {
                return true;
            };
            id = parent;
        }
    }

    /// Applies `edit` to a copy and saves it; memory and file change together or not at all.
    fn change(&mut self, edit: impl FnOnce(&mut Database) -> Option<()>) -> Result<(), SafeError> {
        let mut next = self.database.clone();
        // KeePassXC writes 4.0; the crate writes only 4.1. Each reads both.
        next.upgrade()
            .map_err(|e| SafeError::Other(e.to_string()))?;
        edit(&mut next).ok_or_else(|| SafeError::Other("the entry is gone".to_owned()))?;
        let bytes = verified_bytes(&next, &self.key)?;
        if digest(&read_file(&self.path)?) != self.digest {
            return Err(SafeError::ChangedOnDisk);
        }
        write_file(&self.path, &bytes, false)?;
        self.database = next;
        self.digest = digest(&bytes);
        Ok(())
    }
}

fn policy_of(entry: &EntryRef<'_>) -> Policy {
    match entry.get(POLICY_FIELD) {
        None => Policy::default(),
        Some(word) => Policy::parse(word.trim()).unwrap_or(Policy::Each),
    }
}

fn group_named(database: &mut Database, name: &str) -> GroupId {
    let bin = database.recycle_bin().map(|bin| bin.id());
    let known = database
        .root()
        .groups()
        .find(|group| group.name == name && Some(group.id()) != bin)
        .map(|group| group.id());
    known.unwrap_or_else(|| {
        let mut root = database.root_mut();
        let mut group = root.add_group();
        name.clone_into(&mut group.name);
        group.id()
    })
}

fn parse(bytes: &[u8], key: &DatabaseKey) -> Result<Database, SafeError> {
    use keepass::db::DatabaseOpenError;
    header::check(bytes)?;
    Database::parse(bytes, key.clone()).map_err(|error| match error {
        DatabaseOpenError::Key(_) => SafeError::WrongPassword,
        other => SafeError::Other(other.to_string()),
    })
}

/// The file's new bytes, once they are known to read back as `database`.
fn verified_bytes(database: &Database, key: &DatabaseKey) -> Result<Vec<u8>, SafeError> {
    let mut bytes = Vec::new();
    database
        .save(&mut bytes, key.clone())
        .map_err(|e| SafeError::Other(e.to_string()))?;
    if parse(&bytes, key)? == *database {
        Ok(bytes)
    } else {
        Err(SafeError::NotVerified)
    }
}

fn read_file(path: &Path) -> Result<Vec<u8>, SafeError> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => SafeError::NotFound,
        _ => io(&error),
    })?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io(&e))?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(SafeError::Unsupported("the safe is larger than 64 MiB"));
    }
    Ok(bytes)
}

/// Writes beside the file, syncs, checks what the disk holds, then takes its place. The
/// copy's name is new each time: a leftover of an interrupted save must not block the next.
fn write_file(path: &Path, bytes: &[u8], create: bool) -> Result<(), SafeError> {
    // The file itself, not a link to it: renaming over a link would replace the link.
    let target = if create {
        path.to_owned()
    } else {
        std::fs::canonicalize(path).map_err(|e| io(&e))?
    };
    let folder = target.parent().ok_or(SafeError::NotFound)?;
    let mut random = [0u8; 8];
    rustix::rand::getrandom(&mut random, rustix::rand::GetRandomFlags::empty())
        .map_err(|e| io(&e.into()))?;
    let copy = folder.join(format!(
        ".azukari-{:016x}.kdbx.new",
        u64::from_le_bytes(random)
    ));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&copy)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        if std::fs::read(&copy)? != bytes {
            return Err(std::io::Error::other("the disk returned other bytes"));
        }
        if create {
            // Fails if the name was taken meanwhile, where a rename would replace it.
            std::fs::hard_link(&copy, &target)?;
            std::fs::remove_file(&copy)?;
        } else {
            std::fs::rename(&copy, &target)?;
        }
        std::fs::File::open(folder)?.sync_all()
    })();
    result.map_err(|error| {
        let _ = std::fs::remove_file(&copy);
        io(&error)
    })
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn io(error: &std::io::Error) -> SafeError {
    SafeError::Io(error.to_string())
}

#[cfg(test)]
#[path = "safe_tests.rs"]
mod tests;
