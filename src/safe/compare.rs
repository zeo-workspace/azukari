//! Whether a file read back holds what was meant to be saved.
//!
//! The crate's own `==` also compares two things a file has no place for, and which differ
//! after an ordinary edit (crate 0.18.9):
//!
//! - an old version of an entry keeps, in memory, the group it was in before a move; the
//!   reader gives it the group its entry is in now;
//! - an icon lists the old versions that show it; an edit adds a version and not the list.
//!
//! Everything else is compared, old versions included.

use keepass::Database;
use keepass::db::{AttachmentId, CustomIconId, EntryRef, GroupId, Icon};
use std::collections::BTreeMap;

pub fn same(read: &Database, meant: &Database) -> bool {
    read == meant
        || (same_entries(read, meant)
            && group_icons(read) == group_icons(meant)
            && images(read) == images(meant)
            && plain(read) == plain(meant))
}

/// The icon and the old versions of each entry. The rest of an entry is in `plain`, and
/// so is an entry that is on one side only.
fn same_entries(read: &Database, meant: &Database) -> bool {
    read.iter_all_entries().all(|one| {
        meant.entry(one.id()).is_some_and(|other| {
            let (olds, others) = (versions(&one), versions(&other));
            one.icon() == other.icon()
                && olds.len() == others.len()
                && olds.iter().zip(&others).all(|(a, b)| same_version(a, b))
        })
    })
}

fn versions<'a>(entry: &'a EntryRef<'_>) -> Vec<EntryRef<'a>> {
    (0..).map_while(|index| entry.historical(index)).collect()
}

fn same_version(a: &EntryRef<'_>, b: &EntryRef<'_>) -> bool {
    a.id() == b.id()
        && a.fields == b.fields
        && a.autotype == b.autotype
        && a.tags == b.tags
        && a.times == b.times
        && a.custom_data == b.custom_data
        && a.icon() == b.icon()
        && a.foreground_color == b.foreground_color
        && a.background_color == b.background_color
        && a.override_url == b.override_url
        && a.quality_check == b.quality_check
        && a.history == b.history
        && files(a) == files(b)
        && a.previous_parent().map(|group| group.id())
            == b.previous_parent().map(|group| group.id())
}

/// The files of an entry by name; what is in them is in `plain`.
fn files(entry: &EntryRef<'_>) -> BTreeMap<String, AttachmentId> {
    entry
        .attachments_named()
        .map(|(name, file)| (name.to_owned(), file.id()))
        .collect()
}

fn group_icons(database: &Database) -> Vec<(GroupId, Option<Icon>)> {
    let mut all: Vec<_> = database
        .iter_all_groups()
        .map(|group| (group.id(), group.icon().cloned()))
        .collect();
    all.sort_by_key(|(id, _)| id.uuid());
    all
}

type Image = (
    CustomIconId,
    Option<String>,
    Option<chrono::NaiveDateTime>,
    Vec<u8>,
);

fn images(database: &Database) -> Vec<Image> {
    let mut all: Vec<_> = database
        .iter_all_custom_icons()
        .map(|icon| {
            (
                icon.id(),
                icon.name.clone(),
                icon.last_modification_time,
                icon.data.clone(),
            )
        })
        .collect();
    all.sort_by_key(|(id, ..)| id.uuid());
    all
}

/// A copy without what the functions above compare. The icons go first: removing one
/// looks at the old versions that show it.
fn plain(database: &Database) -> Database {
    let mut copy = database.clone();
    copy.foreach_custom_icon_mut(|icon| {
        icon.remove();
    });
    copy.foreach_entry_mut(|mut entry| entry.history = None);
    copy
}

#[cfg(test)]
#[path = "compare_tests.rs"]
mod tests;
