//! What exists, without a single value: the names, fields and places of every secret. It
//! stays open while the agent has the operator's password behind it, so that listing, and
//! telling that a secret is missing, open no compartment.

use super::SafeError;
use super::compartment::Compartment;
use super::file::{Key, SafeFile};
use super::ring::Place;
use crate::reference::Id;
use crate::secret::Details;
use keepass::Database;
use keepass::db::fields;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

const TITLE: &str = "contents";

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Listed {
    pub id: Id,
    pub place: Id,
    pub details: Details,
    /// [`Compartment::value_since`].
    pub value_since: Option<i64>,
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
struct Contents {
    places: Vec<Place>,
    secrets: Vec<Listed>,
    /// Each compartment's file as it was when its names were read, to notice what
    /// `KeePassXC` saved in one that is not open.
    seen: BTreeMap<Id, String>,
}

#[derive(Debug)]
pub struct Index {
    file: SafeFile,
    contents: Contents,
}

impl Index {
    pub fn create(path: &Path, key: &str) -> Result<Self, SafeError> {
        let mut file = SafeFile::create(path, key, Key::Random, "azukari: index")?;
        let contents = Contents::default();
        write(&mut file, &contents)?;
        Ok(Self { file, contents })
    }

    pub fn open(path: &Path, key: &str) -> Result<Self, SafeError> {
        let file = SafeFile::open(path, key)?;
        let contents = read(file.database()).ok_or(SafeError::Damaged("the index is broken"))?;
        Ok(Self { file, contents })
    }

    pub fn places(&self) -> &[Place] {
        &self.contents.places
    }

    pub fn secrets(&self) -> &[Listed] {
        &self.contents.secrets
    }

    pub fn place(&self, id: &Id) -> Option<&Place> {
        self.contents.places.iter().find(|place| place.id == *id)
    }

    pub fn shared(&self) -> Option<&Place> {
        self.contents.places.iter().find(|place| place.shared)
    }

    /// The project `folder` is in: the closest one, when one is inside another.
    pub fn project_of(&self, folder: &Path) -> Option<&Place> {
        self.contents
            .places
            .iter()
            .filter(|place| !place.shared)
            .filter_map(|place| {
                let depth = place
                    .folders
                    .iter()
                    .filter(|own| folder.starts_with(own))
                    .map(|own| own.components().count())
                    .max()?;
                Some((depth, place))
            })
            .max_by_key(|(depth, _)| *depth)
            .map(|(_, place)| place)
    }

    /// Where the secret is. Several places when it was copied between files by hand.
    pub fn at<'a>(&'a self, id: &'a Id) -> impl Iterator<Item = &'a Listed> {
        self.contents
            .secrets
            .iter()
            .filter(move |listed| listed.id == *id)
    }

    pub fn is_current(&self, place: &Id, fingerprint: &str) -> bool {
        self.contents
            .seen
            .get(place)
            .is_some_and(|seen| seen == fingerprint)
    }

    /// Takes the ring's word for which compartments there are.
    pub fn set_places(&mut self, places: Vec<Place>) -> Result<(), SafeError> {
        self.update(|contents| {
            let known = |id: &Id| places.iter().any(|place| place.id == *id);
            contents.secrets.retain(|listed| known(&listed.place));
            contents.seen.retain(|id, _| known(id));
            contents.places = places;
        })
    }

    /// Takes a compartment's word for what is in it.
    pub fn take_in(&mut self, compartment: &Compartment) -> Result<(), SafeError> {
        self.set_secrets(
            compartment.id(),
            compartment.fingerprint(),
            compartment
                .secrets()
                .into_iter()
                .map(|(id, details)| Listed {
                    value_since: compartment.value_since(&id),
                    place: compartment.id().clone(),
                    id,
                    details,
                }),
        )
    }

    fn set_secrets(
        &mut self,
        place: &Id,
        fingerprint: String,
        secrets: impl Iterator<Item = Listed>,
    ) -> Result<(), SafeError> {
        self.update(|contents| {
            contents.seen.insert(place.clone(), fingerprint);
            contents.secrets.retain(|listed| listed.place != *place);
            contents.secrets.extend(secrets);
            contents.secrets.sort_by(|a, b| {
                (a.details.title().to_lowercase(), &a.id)
                    .cmp(&(b.details.title().to_lowercase(), &b.id))
            });
        })
    }

    fn update(&mut self, change: impl FnOnce(&mut Contents)) -> Result<(), SafeError> {
        let mut next = self.contents.clone();
        change(&mut next);
        if next == self.contents {
            return Ok(());
        }
        // Only the agent writes it. If something else did, what is written now is newer.
        self.file.refresh()?;
        write(&mut self.file, &next)?;
        self.contents = next;
        Ok(())
    }
}

fn read(database: &Database) -> Option<Contents> {
    let entry = database
        .iter_all_entries()
        .find(|entry| entry.get_title() == Some(TITLE))?;
    serde_json::from_str(entry.get_password()?).ok()
}

fn write(file: &mut SafeFile, contents: &Contents) -> Result<(), SafeError> {
    let text = serde_json::to_string(contents).map_err(|e| SafeError::Other(e.to_string()))?;
    file.change(|database| {
        let known = database
            .iter_all_entries()
            .find(|entry| entry.get_title() == Some(TITLE))
            .map(|entry| entry.id());
        if let Some(id) = known {
            database
                .entry_mut(id)?
                .set_protected(fields::PASSWORD, text);
        } else {
            let mut root = database.root_mut();
            let mut entry = root.add_entry();
            entry.set_unprotected(fields::TITLE, TITLE);
            entry.set_protected(fields::PASSWORD, text);
        }
        Some(())
    })
}

#[cfg(test)]
#[path = "index_tests.rs"]
mod tests;
