//! One `KeePass` file: opening, noticing another program's save, and saving.
//!
//! A save goes to a copy, which is read back and compared before it takes the file's
//! place. The Rust crate's writer is young; this is what makes it safe to use (measured
//! 2026-12-21 against `KeePassXC` 2.8.0).

use super::{SafeError, compare, header, io};
use keepass::config::{DatabaseConfig, KdfConfig};
use keepass::db::{EntryRef, GroupId};
use keepass::{Database, DatabaseKey};
use sha2::{Digest, Sha256};
use std::fmt;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// A file of keys is a few kilobytes; this only bounds what is read into memory.
const MAX_FILE: u64 = 64 * 1024 * 1024;

/// What the key is, which decides how much work a guess must cost.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    /// A person's: guessing is made slow, about 0.3 s a try here. The crate's own default
    /// takes 1 MiB, which a GPU likes.
    Password,
    /// 256 random bits: no guess can hit, so opening is made quick.
    Random,
}

/// Passes over how many bytes of memory.
const PASSWORD_COST: (u64, u64) = (8, 128 * 1024 * 1024);
const RANDOM_COST: (u64, u64) = (1, 64 * 1024);

impl Key {
    fn derivation(self) -> KdfConfig {
        let (iterations, memory) = match self {
            // The tests open hundreds of safes, side by side.
            Self::Password if !cfg!(any(test, feature = "test-support")) => PASSWORD_COST,
            Self::Password | Self::Random => RANDOM_COST,
        };
        KdfConfig::Argon2id {
            iterations,
            memory,
            parallelism: 2,
            version: argon2::Version::Version13,
        }
    }
}

/// A new key for a file of its own: 256 bits, as text `KeePassXC` can keep in an entry.
pub fn random_key() -> Result<Zeroizing<String>, SafeError> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    rustix::rand::getrandom(&mut *bytes, rustix::rand::GetRandomFlags::empty())
        .map_err(|e| io(&e.into()))?;
    Ok(Zeroizing::new(hex(&*bytes)))
}

pub struct SafeFile {
    path: PathBuf,
    database: Database,
    key: DatabaseKey,
    /// Of the file as last read or written, to notice another program's save.
    digest: [u8; 32],
}

impl fmt::Debug for SafeFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SafeFile")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl SafeFile {
    /// Creates an empty file, and its folder. Never replaces one.
    pub fn create(path: &Path, key: &str, kind: Key, name: &str) -> Result<Self, SafeError> {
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
        config.kdf_config = kind.derivation();
        let mut database = Database::with_config(config);
        database.meta.database_name = Some(name.to_owned());
        let key = DatabaseKey::new().with_password(key);
        let bytes = verified_bytes(&database, &key)?;
        write_file(path, &bytes, true)?;
        Ok(Self {
            path: path.to_owned(),
            database,
            key,
            digest: digest(&bytes),
        })
    }

    pub fn open(path: &Path, key: &str) -> Result<Self, SafeError> {
        let bytes = read_file(path)?;
        let key = DatabaseKey::new().with_password(key);
        let database = parse(&bytes, &key)?;
        Ok(Self {
            path: path.to_owned(),
            database,
            key,
            digest: digest(&bytes),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Of the file as last read or written; the same as `fingerprint` until another program
    /// saves it.
    pub fn fingerprint(&self) -> String {
        hex(&self.digest)
    }

    pub fn database(&self) -> &Database {
        &self.database
    }

    /// Takes in what another program saved since the last look, and says whether there was
    /// anything. A file its key no longer opens is an error.
    pub fn refresh(&mut self) -> Result<bool, SafeError> {
        let bytes = read_file(&self.path)?;
        let now = digest(&bytes);
        if now == self.digest {
            return Ok(false);
        }
        self.database = parse(&bytes, &self.key)?;
        self.digest = now;
        Ok(true)
    }

    /// Applies `edit` to a copy and saves it; memory and file change together or not at
    /// all. `None` from `edit` is something that is not there any more.
    pub fn change<T>(
        &mut self,
        edit: impl FnOnce(&mut Database) -> Option<T>,
    ) -> Result<T, SafeError> {
        let mut next = self.database.clone();
        // KeePassXC writes 4.0; the crate writes only 4.1. Each reads both.
        next.upgrade()
            .map_err(|e| SafeError::Other(e.to_string()))?;
        let done = edit(&mut next).ok_or(SafeError::Gone)?;
        let bytes = verified_bytes(&next, &self.key)?;
        if digest(&read_file(&self.path)?) != self.digest {
            return Err(SafeError::ChangedOnDisk);
        }
        write_file(&self.path, &bytes, false)?;
        self.database = next;
        self.digest = digest(&bytes);
        Ok(done)
    }
}

/// Of the file as it is on disk, without opening it.
pub fn fingerprint(path: &Path) -> Result<String, SafeError> {
    read_file(path).map(|bytes| hex(&digest(&bytes)))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let room = String::with_capacity(bytes.len() * 2);
    bytes.iter().fold(room, |mut text, byte| {
        // Writing to a String cannot fail.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// Whether `password` opens the file at `path`.
pub fn accepts(path: &Path, password: &str) -> Result<bool, SafeError> {
    let key = DatabaseKey::new().with_password(password);
    match parse(&read_file(path)?, &key) {
        Ok(_) => Ok(true),
        Err(SafeError::WrongPassword) => Ok(false),
        Err(error) => Err(error),
    }
}

/// Whether the entry is in use: not in the recycle bin, at any depth.
pub fn counts(database: &Database, entry: &EntryRef<'_>) -> bool {
    let Some(bin) = database.recycle_bin().map(|bin| bin.id()) else {
        return true;
    };
    let mut id = entry.parent().id();
    loop {
        if id == bin {
            return false;
        }
        let parent = database
            .group(id)
            .and_then(|group| group.parent().map(|parent| parent.id()));
        let Some(parent) = parent else { return true };
        id = parent;
    }
}

/// The group of this name under the root, created if there is none.
pub fn group_named(database: &mut Database, name: &str) -> GroupId {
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

pub fn parse(bytes: &[u8], key: &DatabaseKey) -> Result<Database, SafeError> {
    use keepass::db::DatabaseOpenError;
    header::check(bytes)?;
    Database::parse(bytes, key.clone()).map_err(|error| match error {
        DatabaseOpenError::Key(_) => SafeError::WrongPassword,
        other => SafeError::Other(other.to_string()),
    })
}

/// The file's new bytes, once they are known to read back as `database`.
pub fn verified_bytes(database: &Database, key: &DatabaseKey) -> Result<Vec<u8>, SafeError> {
    let mut bytes = Vec::new();
    database
        .save(&mut bytes, key.clone())
        .map_err(|e| SafeError::Other(e.to_string()))?;
    if compare::same(&parse(&bytes, key)?, database) {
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

#[cfg(test)]
#[path = "file_tests.rs"]
mod tests;
