//! The ring: the one file the operator's password opens. It holds no secret of a project,
//! only the key of each compartment.
//!
//! The entries are in the group `AutoOpen`, which `KeePassXC` knows: opening the ring there
//! opens every compartment beside it, each in a tab of its own. azukari itself takes one
//! key at a time.

use super::compartment::Compartment;
use super::file::{self, Key, SafeFile, counts, group_named};
use super::index::Index;
use super::{OWN_GROUP, SafeError, io};
use crate::reference::Id;
use keepass::db::{EntryRef, fields};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// `KeePassXC` looks for exactly this name, right under the root.
const AUTO_OPEN: &str = "AutoOpen";
/// Beside the ring.
const FOLDER: &str = "compartments";
const INDEX_TITLE: &str = "index";
const COMPARTMENT: &str = "azukari.compartment";
const FOLDERS: &str = "azukari.folders";
const SHARED: &str = "azukari.shared";

/// A compartment, as people see it.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Place {
    pub id: Id,
    pub name: String,
    pub shared: bool,
    /// Where its project is. Empty for the shared one.
    pub folders: Vec<PathBuf>,
}

impl Place {
    pub fn covers(&self, folder: &Path) -> bool {
        self.shared || self.folders.iter().any(|own| folder.starts_with(own))
    }
}

struct Held {
    place: Place,
    key: Zeroizing<String>,
}

#[derive(Debug)]
pub struct Ring {
    file: SafeFile,
}

impl Ring {
    /// A new ring with an empty shared compartment. Never replaces a file.
    pub fn create(path: &Path, password: &str) -> Result<Self, SafeError> {
        let file = SafeFile::create(path, password, Key::Password, "azukari")?;
        let mut ring = Self { file };
        ring.complete()?;
        Ok(ring)
    }

    pub fn open(path: &Path, password: &str) -> Result<Self, SafeError> {
        let file = SafeFile::open(path, password)?;
        let mut ring = Self { file };
        ring.complete()?;
        Ok(ring)
    }

    /// Whether `password` is the operator's.
    pub fn accepts(path: &Path, password: &str) -> Result<bool, SafeError> {
        file::accepts(path, password)
    }

    /// A safe of azukari 0.3 has no compartments; neither has one whose creation was cut.
    fn complete(&mut self) -> Result<(), SafeError> {
        if !self.held().iter().any(|held| held.place.shared) {
            self.add("shared", &[], true)?;
        }
        Ok(())
    }

    /// The compartments, in the order they were made.
    pub fn places(&self) -> Vec<Place> {
        self.held().into_iter().map(|held| held.place).collect()
    }

    pub fn open_place(&self, id: &Id) -> Result<Compartment, SafeError> {
        let held = self
            .held()
            .into_iter()
            .find(|held| held.place.id == *id)
            .ok_or(SafeError::Gone)?;
        let path = self.path_of(id)?;
        Compartment::open(&path, id.clone(), &held.key).map_err(|error| match error {
            SafeError::WrongPassword => SafeError::Other(format!(
                "the safe of {} was given another key: put it in the password of its entry in \
                 the group {AUTO_OPEN}",
                held.place.name
            )),
            SafeError::NotFound => SafeError::Other(format!(
                "the file of the safe of {} is missing: {}",
                held.place.name,
                path.display()
            )),
            other => other,
        })
    }

    /// Of a compartment's file, without opening it.
    pub fn fingerprint(&self, id: &Id) -> Result<String, SafeError> {
        file::fingerprint(&self.path_of(id)?)
    }

    /// A compartment for the project in `folder`, open.
    pub fn add_project(&mut self, folder: &Path) -> Result<Compartment, SafeError> {
        let name = folder
            .file_name()
            .map_or_else(
                || "project".to_owned(),
                |n| n.to_string_lossy().into_owned(),
            )
            .replace(char::is_control, " ");
        self.add(&name, &[folder.to_owned()], false)
    }

    fn add(
        &mut self,
        name: &str,
        folders: &[PathBuf],
        shared: bool,
    ) -> Result<Compartment, SafeError> {
        let id = Id::random().map_err(|e| io(&e))?;
        let key = file::random_key()?;
        // The file first: an entry without its file would be an error for ever after, and a
        // file nobody has the key of is only litter.
        let made = Compartment::create(&self.path_of(&id)?, id.clone(), &key, name)?;
        let folders = folders
            .iter()
            .map(|folder| folder.to_string_lossy())
            .collect::<Vec<_>>()
            .join("\n");
        self.file.change(|database| {
            let group = group_named(database, AUTO_OPEN);
            let mut group = database.group_mut(group)?;
            let mut entry = group.add_entry();
            entry.set_unprotected(fields::TITLE, name);
            // KeePassXC reads the user name as the path of a key file: there is none.
            entry.set_unprotected(fields::USERNAME, "");
            entry.set_unprotected(fields::URL, format!("{{DB_DIR}}/{FOLDER}/{id}.kdbx"));
            entry.set_protected(fields::PASSWORD, key.as_str());
            entry.set_unprotected(COMPARTMENT, id.as_str());
            if shared {
                entry.set_unprotected(SHARED, "yes");
            } else {
                entry.set_unprotected(FOLDERS, folders);
            }
            Some(())
        })?;
        Ok(made)
    }

    /// The index, and whether it has to be filled again. It holds nothing that is not in
    /// the compartments, so one that is missing or broken is simply made anew.
    pub fn index(&mut self) -> Result<(Index, bool), SafeError> {
        let database = self.file.database();
        let known = database
            .iter_all_entries()
            .find(|entry| {
                counts(database, entry)
                    && entry.parent().name == OWN_GROUP
                    && entry.get_title() == Some(INDEX_TITLE)
            })
            .and_then(|entry| {
                let id = Id::parse(entry.get(COMPARTMENT)?)?;
                Some((
                    entry.id(),
                    id,
                    Zeroizing::new(entry.get_password()?.to_owned()),
                ))
            });
        if let Some((_, id, key)) = &known
            && let Ok(index) = Index::open(&self.path_of(id)?, key)
        {
            return Ok((index, false));
        }
        let id = Id::random().map_err(|e| io(&e))?;
        let key = file::random_key()?;
        let index = Index::create(&self.path_of(&id)?, &key)?;
        self.file.change(|database| {
            if let Some((old, ..)) = known {
                database.entry_mut(old)?.remove();
            }
            let group = group_named(database, OWN_GROUP);
            let mut group = database.group_mut(group)?;
            let mut entry = group.add_entry();
            entry.set_unprotected(fields::TITLE, INDEX_TITLE);
            entry.set_unprotected(COMPARTMENT, id.as_str());
            entry.set_protected(fields::PASSWORD, key.as_str());
            Some(())
        })?;
        Ok((index, true))
    }

    /// The path is made from the ID and never read from the entry: what the entry says is
    /// for `KeePassXC`.
    fn path_of(&self, id: &Id) -> Result<PathBuf, SafeError> {
        let folder = folder_of(self.file.path()).ok_or(SafeError::NotFound)?;
        Ok(folder.join(format!("{id}.kdbx")))
    }

    fn held(&self) -> Vec<Held> {
        let database = self.file.database();
        database
            .iter_all_entries()
            .filter(|entry| counts(database, entry) && entry.parent().name == AUTO_OPEN)
            .filter_map(|entry| held(&entry))
            .collect()
    }
}

/// Where the compartments of a safe are: what changes there may be a secret.
pub fn folder_of(safe: &Path) -> Option<PathBuf> {
    Some(safe.parent()?.join(FOLDER))
}

/// An entry azukari made; the operator may have others there for `KeePassXC`.
fn held(entry: &EntryRef<'_>) -> Option<Held> {
    let shared = entry.get(SHARED).is_some();
    Some(Held {
        place: Place {
            id: Id::parse(entry.get(COMPARTMENT)?.trim())?,
            name: entry
                .get_title()
                .unwrap_or_default()
                .replace(char::is_control, " "),
            shared,
            folders: entry
                .get(FOLDERS)
                .unwrap_or_default()
                .lines()
                .map(|line| PathBuf::from(line.trim()))
                // `/` would make every folder part of the project.
                .filter(|folder| folder.is_absolute() && folder.parent().is_some())
                .collect(),
        },
        key: Zeroizing::new(entry.get_password()?.to_owned()),
    })
}

#[cfg(test)]
#[path = "ring_tests.rs"]
mod tests;
