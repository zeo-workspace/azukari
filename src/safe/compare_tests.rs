use super::*;
use keepass::DatabaseKey;
use keepass::db::{EntryId, GroupId, Value, fields};

fn key() -> DatabaseKey {
    DatabaseKey::new().with_password("k")
}

fn reread(database: &Database) -> Database {
    let mut config = database.clone();
    config.config.kdf_config = keepass::config::KdfConfig::Argon2id {
        iterations: 1,
        memory: 64 * 1024,
        parallelism: 1,
        version: argon2::Version::Version13,
    };
    let mut bytes = Vec::new();
    config.save(&mut bytes, key()).unwrap();
    let mut read = Database::parse(&bytes, key()).unwrap();
    read.config = database.config.clone();
    read
}

/// An entry with an icon, a file and a history, which was then moved twice.
fn moved() -> (Database, EntryId, GroupId) {
    let mut database = Database::new();
    let group = |database: &mut Database, name: &str| {
        let mut root = database.root_mut();
        let mut group = root.add_group();
        name.clone_into(&mut group.name);
        group.id()
    };
    let (one, two) = (group(&mut database, "one"), group(&mut database, "two"));
    let mut root = database.root_mut();
    let mut entry = root.add_entry();
    entry.set_protected(fields::PASSWORD, "first");
    entry.set_icon_custom_new(vec![1, 2, 3]);
    entry.add_attachment("key.pem", Value::protected(b"file".to_vec()));
    let id = entry.id();
    for (to, value) in [(one, "second"), (two, "third")] {
        let mut entry = database.entry_mut(id).unwrap();
        let mut tracked = entry.track_changes();
        tracked.set_protected(fields::PASSWORD, value);
        tracked.move_to(to).unwrap();
    }
    (database, id, one)
}

#[test]
fn a_moved_entry_with_an_icon_and_a_history_reads_back_the_same() {
    let (database, ..) = moved();
    let read = reread(&database);
    // If this fails the crate compares only what a file holds, and this file can go.
    assert_ne!(read, database);
    assert!(same(&read, &database));
}

type Loss = fn(&mut Database, EntryId, GroupId);

#[test]
fn anything_lost_is_seen() {
    let (database, id, one) = moved();
    let losses: [(&str, Loss); 10] = [
        ("the value", |db, id, _| {
            db.entry_mut(id)
                .unwrap()
                .set_protected(fields::PASSWORD, "x");
        }),
        ("that it is protected", |db, id, _| {
            db.entry_mut(id)
                .unwrap()
                .set_unprotected(fields::PASSWORD, "third");
        }),
        ("its group", |db, id, one| {
            db.entry_mut(id).unwrap().move_to(one).unwrap();
        }),
        ("its icon", |db, id, _| {
            db.entry_mut(id).unwrap().set_icon_none();
        }),
        ("the image", |db, _, _| {
            db.foreach_custom_icon_mut(|mut icon| icon.data = vec![9]);
        }),
        ("its file", |db, id, _| {
            db.entry_mut(id)
                .unwrap()
                .remove_attachment_by_name("key.pem");
        }),
        ("every old version", |db, id, _| {
            db.entry_mut(id).unwrap().history = None;
        }),
        ("an old value", |db, id, _| {
            let mut entry = db.entry_mut(id).unwrap();
            let mut olds = entry.history.take().unwrap().get_entries().clone();
            olds[1].set_protected(fields::PASSWORD, "x");
            let mut history = keepass::db::History::default();
            for old in olds.into_iter().rev() {
                history.add_entry(old);
            }
            entry.history = Some(history);
        }),
        ("the entry", |db, id, _| db.entry_mut(id).unwrap().remove()),
        ("a group's name", |db, _, one| {
            "x".clone_into(&mut db.group_mut(one).unwrap().name);
        }),
    ];
    for (what, lose) in losses {
        let mut read = reread(&database);
        lose(&mut read, id, one);
        assert!(!same(&read, &database), "{what}");
        assert!(!same(&database, &read), "{what}, the other way");
    }
}
