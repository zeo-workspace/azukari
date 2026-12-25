use super::*;
use crate::test_util::temp_dir;
use keepass::db::fields;

const PASSWORD: &str = "fixture password ção";

fn new_file(name: &str) -> SafeFile {
    let path = temp_dir(name).join("azukari/agents.kdbx");
    SafeFile::create(&path, PASSWORD, Key::Password, "azukari").unwrap()
}

fn add(title: &'static str) -> impl FnOnce(&mut Database) -> Option<()> {
    move |database| {
        let mut root = database.root_mut();
        root.add_entry().set_unprotected(fields::TITLE, title);
        Some(())
    }
}

fn titles(file: &SafeFile) -> Vec<String> {
    let mut all: Vec<String> = file
        .database()
        .iter_all_entries()
        .filter_map(|entry| entry.get_title().map(str::to_owned))
        .collect();
    all.sort();
    all
}

#[test]
fn the_wrong_password_is_told_from_a_broken_file() {
    let file = new_file("file-password");
    assert_eq!(
        SafeFile::open(file.path(), "other").unwrap_err(),
        SafeError::WrongPassword
    );
    assert!(accepts(file.path(), PASSWORD).unwrap());
    assert!(!accepts(file.path(), "other").unwrap());
    std::fs::write(file.path(), b"not a safe at all").unwrap();
    assert_eq!(
        SafeFile::open(file.path(), PASSWORD).unwrap_err(),
        SafeError::NotASafe
    );
}

#[test]
fn creating_never_replaces_a_file() {
    let file = new_file("file-create");
    let before = std::fs::read(file.path()).unwrap();
    assert_eq!(
        SafeFile::create(file.path(), "x", Key::Password, "azukari").unwrap_err(),
        SafeError::AlreadyExists
    );
    assert_eq!(std::fs::read(file.path()).unwrap(), before);
}

#[test]
fn another_programs_save_is_taken_in_and_never_overwritten() {
    let mut mine = new_file("file-other");
    let mut other = SafeFile::open(mine.path(), PASSWORD).unwrap();
    other.change(add("theirs")).unwrap();
    // Without looking first, a save must refuse.
    let refused = mine.change(add("mine"));
    assert_eq!(refused.unwrap_err(), SafeError::ChangedOnDisk);
    assert_eq!(mine.refresh(), Ok(true));
    assert_eq!(mine.refresh(), Ok(false));
    mine.change(add("mine")).unwrap();
    let again = SafeFile::open(mine.path(), PASSWORD).unwrap();
    assert_eq!(titles(&again), ["mine", "theirs"]);
}

#[test]
fn a_change_that_finds_nothing_saves_nothing() {
    let mut file = new_file("file-gone");
    let before = std::fs::read(file.path()).unwrap();
    let result = file.change(|database| {
        add("half done")(database);
        None::<()>
    });
    assert_eq!(result.unwrap_err(), SafeError::Gone);
    assert_eq!(std::fs::read(file.path()).unwrap(), before);
    assert_eq!(titles(&file), Vec::<String>::new());
}

#[test]
fn a_save_leaves_no_copy_and_a_leftover_does_not_block_it() {
    let mut file = new_file("file-leftover");
    let folder = file.path().parent().unwrap().to_owned();
    std::fs::write(folder.join(".azukari-0000000000000000.kdbx.new"), b"cut").unwrap();
    file.change(add("one")).unwrap();
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
}

/// The other tests use a cheaper one.
#[test]
fn a_file_with_the_real_cost_of_a_guess_opens() {
    assert_eq!(PASSWORD_COST, (8, 128 << 20));
    let mut config = DatabaseConfig::default();
    config.kdf_config = KdfConfig::Argon2id {
        iterations: PASSWORD_COST.0,
        memory: PASSWORD_COST.1,
        parallelism: 2,
        version: argon2::Version::Version13,
    };
    let key = DatabaseKey::new().with_password(PASSWORD);
    let bytes = verified_bytes(&Database::with_config(config), &key).unwrap();
    assert!(parse(&bytes, &key).is_ok());
}

#[test]
fn keys_of_files_are_long_and_never_the_same() {
    let (one, two) = (random_key().unwrap(), random_key().unwrap());
    assert_eq!(one.len(), 64);
    assert_ne!(*one, *two);
}

#[test]
fn no_damaged_copy_opens_with_other_content_or_panics() {
    // The cheapest derivation the header check lets through, or this takes an hour.
    let mut config = DatabaseConfig::default();
    config.kdf_config = KdfConfig::Argon2id {
        iterations: 1,
        memory: 8 * 1024,
        parallelism: 1,
        version: argon2::Version::Version13,
    };
    let mut database = Database::with_config(config);
    let mut public = keepass::config::VariantDictionary::new();
    public.set("plugin", 7_u32);
    database.config.public_custom_data = Some(public);
    database
        .root_mut()
        .add_entry()
        .set_protected(fields::PASSWORD, "v");
    let key = DatabaseKey::new().with_password(PASSWORD);
    let good = verified_bytes(&database, &key).unwrap();
    for at in 0..good.len() {
        for bit in (0..8).map(|bit| 1 << bit) {
            let mut bad = good.clone();
            bad[at] ^= bit;
            assert!(
                parse(&bad, &key).is_err(),
                "bit {bit:#x} at {at} went unseen"
            );
        }
        if let Ok(read) = parse(&good[..at], &key) {
            assert!(read == database, "cut at {at} changed the content");
        }
    }
}

#[test]
fn an_older_format_is_named_as_such() {
    let key = DatabaseKey::new().with_password(PASSWORD);
    let mut old = Vec::new();
    Database::new().save(&mut old, key).unwrap();
    old[10] = 3;
    assert_eq!(header::check(&old).unwrap_err(), SafeError::OldFormat);
}
