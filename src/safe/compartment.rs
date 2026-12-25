//! The secrets of one project, or the shared ones: a `KeePass` file with a key of its own.
//!
//! | Field here | In the `KeePass` entry |
//! |---|---|
//! | name | title |
//! | variable | user name |
//! | value | password |
//! | service | the group it is in |
//! | site | URL |
//! | note | notes |
//! | expires | its expiry date |
//! | id, policy, hosts, was | attributes `azukari.…` |
//!
//! What the operator approved for good (`project`) is kept in here too: in a plain file,
//! any process could approve itself.

use super::file::{Key, SafeFile, counts, group_named};
use super::{OWN_GROUP, SafeError};
use crate::reference::{Id, is_variable};
use crate::secret::{self, Day, Details, Policy};
use crate::store::SecretValue;
use keepass::Database;
use keepass::db::{Entry, EntryId, EntryMut, EntryRef, GroupId, History, Times, fields};
use serde::{Deserialize, Serialize};
use std::path::Path;

const RULES_TITLE: &str = "approved-projects";
const ID: &str = "azukari.id";
const POLICY: &str = "azukari.policy";
const HOSTS: &str = "azukari.hosts";
const WAS: &str = "azukari.was";
/// For an entry made in `KeePassXC` whose title and user name give no variable.
const NO_VARIABLE: &str = "SECRET";

/// An approval kept for good: this folder, this command, this secret.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Rule {
    pub folder: String,
    pub program: String,
    pub interpreter: Option<String>,
    pub command: Vec<String>,
    pub environment: String,
    pub secret: Id,
}

#[derive(Debug)]
pub struct Compartment {
    id: Id,
    file: SafeFile,
}

impl Compartment {
    pub fn create(path: &Path, id: Id, key: &str, name: &str) -> Result<Self, SafeError> {
        let file = SafeFile::create(path, key, Key::Random, &format!("azukari: {name}"))?;
        Ok(Self { id, file })
    }

    pub fn open(path: &Path, id: Id, key: &str) -> Result<Self, SafeError> {
        let file = SafeFile::open(path, key)?;
        let mut compartment = Self { id, file };
        compartment.adopt()?;
        Ok(compartment)
    }

    pub fn id(&self) -> &Id {
        &self.id
    }

    pub fn fingerprint(&self) -> String {
        self.file.fingerprint()
    }

    /// Takes in what `KeePassXC` saved; whether there was anything.
    pub fn refresh(&mut self) -> Result<bool, SafeError> {
        let changed = self.file.refresh()?;
        if changed {
            self.adopt()?;
        }
        Ok(changed)
    }

    /// Every secret, in the order of the file.
    pub fn secrets(&self) -> Vec<(Id, Details)> {
        self.live()
            .filter_map(|entry| Some((id_of(&entry)?, details_of(&entry))))
            .collect()
    }

    /// How many entries have this ID. More than one is a copy made in `KeePassXC`.
    pub fn count(&self, id: &Id) -> usize {
        self.with_id(id).count()
    }

    pub fn details(&self, id: &Id) -> Option<Details> {
        self.only(id).map(|entry| details_of(&entry))
    }

    pub fn value(&self, id: &Id) -> Option<SecretValue> {
        self.only(id)?
            .get_password()
            .map(|value| SecretValue::new(value.as_bytes().to_vec()))
    }

    /// When the value it has now was stored, in seconds of Unix time. A new name or note does
    /// not count: the history of the entry, which `KeePassXC` writes too, has the value.
    pub fn value_since(&self, id: &Id) -> Option<i64> {
        let entry = self.only(id)?;
        let mut before: Vec<_> = entry
            .history
            .iter()
            .flat_map(History::get_entries)
            .collect();
        // The two programs keep them in opposite orders.
        before.sort_by_key(|old| std::cmp::Reverse(old.times.last_modification));
        let same = |old: &&&Entry| old.get_password() == entry.get_password();
        let first = before.iter().take_while(same).last();
        first
            .map_or(entry.times.last_modification, |old| {
                old.times.last_modification
            })
            .map(|at| at.and_utc().timestamp())
    }

    /// The secret that already holds this value for this variable.
    pub fn same(&self, variable: &str, value: &str) -> Option<Id> {
        self.live()
            .filter(|entry| entry.get_password() == Some(value))
            .find(|entry| details_of(entry).variable == variable)
            .and_then(|entry| id_of(&entry))
    }

    pub fn add(&mut self, id: &Id, details: &Details, value: &str) -> Result<(), SafeError> {
        self.refresh()?;
        self.file.change(|database| {
            let group = group_of_service(database, &details.service);
            let mut group = database.group_mut(group)?;
            let mut entry = group.add_entry();
            entry.set_unprotected(ID, id.as_str());
            entry.set_protected(fields::PASSWORD, value);
            write_details(&mut entry, None, details);
            Some(())
        })
    }

    /// Writes what differs between `old` and `new`, and `value` if there is one. The entry
    /// as it was stays in its history, where `KeePassXC` shows it.
    pub fn edit(&mut self, id: &Id, new: &Details, value: Option<&str>) -> Result<(), SafeError> {
        self.refresh()?;
        let entry = self.only(id).ok_or(SafeError::Gone)?;
        let (key, old) = (entry.id(), details_of(&entry));
        self.file.change(|database| {
            let group =
                (old.service != new.service).then(|| group_of_service(database, &new.service));
            let mut entry = database.entry_mut(key)?;
            let mut tracked = entry.track_changes();
            tracked.times.last_modification = Some(Times::now());
            if let Some(value) = value {
                tracked.set_protected(fields::PASSWORD, value);
            }
            write_details(&mut tracked.as_mut(), Some(&old), new);
            if let Some(group) = group {
                tracked.move_to(group).ok()?;
            }
            Some(())
        })
    }

    /// Moves a secret to the recycle bin, where `KeePassXC` can still find it.
    pub fn retire(&mut self, id: &Id) -> Result<(), SafeError> {
        self.refresh()?;
        let key = self.only(id).ok_or(SafeError::Gone)?.id();
        self.forget_rules_of(id)?;
        self.file.change(|database| {
            let bin = recycle_bin(database);
            let mut entry = database.entry_mut(key)?;
            let mut tracked = entry.track_changes();
            tracked.move_to(bin).ok()
        })
    }

    /// Takes a secret out for good, once it is in another compartment.
    pub fn take_out(&mut self, id: &Id) -> Result<(), SafeError> {
        self.refresh()?;
        let key = self.only(id).ok_or(SafeError::Gone)?.id();
        self.forget_rules_of(id)?;
        self.file.change(|database| {
            let mut entry = database.entry_mut(key)?;
            entry.track_changes().remove();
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

    /// Remembers approvals for good; saves nothing when they are all known.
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
        self.write_rules(&rules)
    }

    /// Without this, a later secret could not be told from the one approved; and a secret
    /// put back from the bin must ask again.
    fn forget_rules_of(&mut self, id: &Id) -> Result<(), SafeError> {
        let mut rules = self.rules();
        let before = rules.len();
        rules.retain(|rule| rule.secret != *id);
        if rules.len() == before {
            return Ok(());
        }
        self.write_rules(&rules)
    }

    fn write_rules(&mut self, rules: &[Rule]) -> Result<(), SafeError> {
        let text = serde_json::to_string(rules).map_err(|e| SafeError::Other(e.to_string()))?;
        let known = self.rules_entry().map(|entry| entry.id());
        self.file.change(|database| {
            if let Some(id) = known {
                database
                    .entry_mut(id)?
                    .set_protected(fields::PASSWORD, text);
            } else {
                let group = group_named(database, OWN_GROUP);
                let mut group = database.group_mut(group)?;
                let mut entry = group.add_entry();
                entry.set_unprotected(fields::TITLE, RULES_TITLE);
                entry.set_protected(fields::PASSWORD, text);
            }
            Some(())
        })
    }

    /// Gives an ID to what was written by hand in `KeePassXC`, so that it can be referred to.
    fn adopt(&mut self) -> Result<(), SafeError> {
        let without: Vec<EntryId> = self
            .live()
            .filter(|entry| id_of(entry).is_none())
            .filter(|entry| entry.get_password().is_some_and(|value| !value.is_empty()))
            .map(|entry| entry.id())
            .collect();
        if without.is_empty() {
            return Ok(());
        }
        let mut named = Vec::with_capacity(without.len());
        for key in without {
            named.push((key, Id::random().map_err(|e| super::io(&e))?));
        }
        self.file.change(|database| {
            for (key, id) in &named {
                database.entry_mut(*key)?.set_unprotected(ID, id.as_str());
            }
            Some(())
        })
    }

    fn rules_entry(&self) -> Option<EntryRef<'_>> {
        let database = self.file.database();
        database.iter_all_entries().find(|entry| {
            counts(database, entry)
                && entry.parent().name == OWN_GROUP
                && entry.get_title() == Some(RULES_TITLE)
        })
    }

    fn live(&self) -> impl Iterator<Item = EntryRef<'_>> {
        let database = self.file.database();
        database
            .iter_all_entries()
            .filter(move |entry| counts(database, entry) && entry.parent().name != OWN_GROUP)
    }

    fn with_id<'a>(&'a self, id: &'a Id) -> impl Iterator<Item = EntryRef<'a>> {
        self.live()
            .filter(move |entry| id_of(entry).as_ref() == Some(id))
    }

    fn only(&self, id: &Id) -> Option<EntryRef<'_>> {
        let mut matches = self
            .live()
            .filter(|entry| id_of(entry).as_ref() == Some(id));
        let entry = matches.next()?;
        matches.next().is_none().then_some(entry)
    }
}

fn id_of(entry: &EntryRef<'_>) -> Option<Id> {
    entry.get(ID).and_then(|text| Id::parse(text.trim()))
}

/// What an entry says, whoever wrote it. What `KeePassXC` allows and azukari cannot show is
/// left out here and left alone in the file.
fn details_of(entry: &EntryRef<'_>) -> Details {
    let line = |field: &str| one_line(entry.get(field).unwrap_or_default());
    let parent = entry.parent();
    let title = line(fields::TITLE);
    let variable = Some(line(fields::USERNAME))
        .filter(|name| is_variable(name))
        .unwrap_or_else(|| variable_from(&title));
    Details {
        name: if title == variable {
            String::new()
        } else {
            title
        },
        variable,
        service: if parent.parent().is_some() {
            one_line(&parent.name)
        } else {
            String::new()
        },
        site: line(fields::URL),
        note: entry
            .get(fields::NOTES)
            .unwrap_or_default()
            .replace("\r\n", "\n")
            .replace(|c: char| c.is_control() && c != '\n', " "),
        hosts: secret::hosts(entry.get(HOSTS).unwrap_or_default()),
        expires: (entry.times.expires == Some(true)).then(|| Day::of(entry.times.expiry)),
        policy: match entry.get(POLICY) {
            None => Policy::default(),
            // A typo must not make a secret easier to get.
            Some(word) => Policy::parse(word.trim()).unwrap_or(Policy::Each),
        },
        was: entry.get(WAS).map(str::to_owned),
    }
}

/// Writes the fields that differ from `old`; the group is the caller's to move.
fn write_details(entry: &mut EntryMut<'_>, old: Option<&Details>, new: &Details) {
    let mut set = |field: &str, before: Option<String>, text: String| {
        if before.as_ref() != Some(&text) {
            entry.set_unprotected(field, text);
        }
    };
    let title = |details: &Details| details.title().to_owned();
    set(fields::TITLE, old.map(title), title(new));
    set(
        fields::USERNAME,
        old.map(|old| old.variable.clone()),
        new.variable.clone(),
    );
    set(
        fields::URL,
        old.map(|old| old.site.clone()),
        new.site.clone(),
    );
    set(
        fields::NOTES,
        old.map(|old| old.note.clone()),
        new.note.clone(),
    );
    set(
        HOSTS,
        old.map(|old| old.hosts.join(", ")),
        new.hosts.join(", "),
    );
    set(
        POLICY,
        old.map(|old| old.policy.word().to_owned()),
        new.policy.word().to_owned(),
    );
    if let Some(was) = &new.was {
        set(WAS, old.and_then(|old| old.was.clone()), was.clone());
    }
    if old.map(|old| old.expires) != Some(new.expires) {
        entry.times.expires = Some(new.expires.is_some());
        if let Some(day) = new.expires {
            entry.times.expiry = day.end();
        }
    }
}

fn group_of_service(database: &mut Database, service: &str) -> GroupId {
    if service.is_empty() {
        database.root().id()
    } else {
        group_named(database, service)
    }
}

/// The one `KeePassXC` uses, created as it would create it.
fn recycle_bin(database: &mut Database) -> GroupId {
    if let Some(bin) = database.recycle_bin() {
        return bin.id();
    }
    let mut root = database.root_mut();
    let mut group = root.add_group();
    "Recycle Bin".clone_into(&mut group.name);
    let id = group.id();
    database.meta.recyclebin_enabled = Some(true);
    database.meta.recyclebin_uuid = Some(id.uuid());
    database.meta.recyclebin_changed = Some(Times::now());
    id
}

fn one_line(text: &str) -> String {
    text.replace(char::is_control, " ").trim().to_owned()
}

/// `Cloudflare token` as `CLOUDFLARE_TOKEN`.
fn variable_from(title: &str) -> String {
    let name: String = title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    let name = name.trim_matches('_');
    if is_variable(name) {
        name.to_owned()
    } else {
        NO_VARIABLE.to_owned()
    }
}

#[cfg(test)]
#[path = "compartment_tests.rs"]
mod tests;
