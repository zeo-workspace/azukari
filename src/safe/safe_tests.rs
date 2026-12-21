use super::*;
use crate::test_util::temp_dir;
use std::path::Path;

const PASSWORD: &str = "fixture password ção";

fn reference(service: &str, account: &str) -> Reference {
    Reference::new(service, account).unwrap()
}

fn new_safe(dir: &Path) -> Safe {
    Safe::create(&dir.join("azukari/agents.kdbx"), PASSWORD).unwrap()
}

#[test]
fn a_value_comes_back_after_reopening_whatever_it_holds() {
    let dir = temp_dir("safe-values");
    let mut safe = new_safe(&dir);
    let values = [
        "plain",
        "ção·日本·🔑",
        "<a>&\"']]>",
        "  spaces  ",
        "l1\nl2\r\n\t",
    ];
    for (index, value) in values.iter().enumerate() {
        let name = reference("svc", &format!("a{index}"));
        safe.put(&name, value, None, false).unwrap();
    }
    let again = Safe::open(&safe.path, PASSWORD).unwrap();
    assert_eq!(again.len(), values.len());
    for (index, value) in values.iter().enumerate() {
        let name = reference("svc", &format!("a{index}"));
        assert_eq!(&*again.value(&name).unwrap(), value.as_bytes());
    }
}

#[test]
fn the_wrong_password_is_told_from_a_broken_file() {
    let dir = temp_dir("safe-password");
    let safe = new_safe(&dir);
    assert_eq!(
        Safe::open(&safe.path, "other").unwrap_err(),
        SafeError::WrongPassword
    );
    assert!(safe.accepts(PASSWORD).unwrap());
    assert!(!safe.accepts("other").unwrap());
    std::fs::write(&safe.path, b"not a safe at all").unwrap();
    assert_eq!(
        Safe::open(&safe.path, PASSWORD).unwrap_err(),
        SafeError::NotASafe
    );
}

#[test]
fn creating_never_replaces_a_file() {
    let dir = temp_dir("safe-create");
    let safe = new_safe(&dir);
    let before = std::fs::read(&safe.path).unwrap();
    assert_eq!(
        Safe::create(&safe.path, "x").unwrap_err(),
        SafeError::AlreadyExists
    );
    assert_eq!(std::fs::read(&safe.path).unwrap(), before);
}

#[test]
fn a_known_name_is_replaced_only_when_asked() {
    let dir = temp_dir("safe-replace");
    let mut safe = new_safe(&dir);
    let name = reference("svc", "key");
    safe.put(&name, "one", Some(Policy::Each), false).unwrap();
    assert_eq!(
        safe.put(&name, "two", None, false).unwrap_err(),
        SafeError::Taken
    );
    assert_eq!(&*safe.value(&name).unwrap(), b"one");
    safe.put(&name, "two", None, true).unwrap();
    assert_eq!(&*safe.value(&name).unwrap(), b"two");
    // The policy stays when the new value says nothing about it.
    assert!(matches!(safe.find(&name), Found::One(Policy::Each)));
}

#[test]
fn another_programs_save_is_taken_in_and_never_overwritten() {
    let dir = temp_dir("safe-other");
    let mut mine = new_safe(&dir);
    let mut other = Safe::open(&mine.path, PASSWORD).unwrap();
    other
        .put(&reference("svc", "theirs"), "t", None, false)
        .unwrap();
    // Without looking first, a save must refuse.
    assert_eq!(
        mine.change(|_| Some(())).unwrap_err(),
        SafeError::ChangedOnDisk
    );
    mine.put(&reference("svc", "mine"), "m", None, false)
        .unwrap();
    let again = Safe::open(&mine.path, PASSWORD).unwrap();
    assert_eq!(&*again.value(&reference("svc", "theirs")).unwrap(), b"t");
    assert_eq!(&*again.value(&reference("svc", "mine")).unwrap(), b"m");
}

#[test]
fn a_misspelt_policy_is_the_strict_one() {
    let dir = temp_dir("safe-policy");
    let mut safe = new_safe(&dir);
    let name = reference("svc", "key");
    safe.put(&name, "v", None, false).unwrap();
    assert!(matches!(safe.find(&name), Found::One(Policy::Session)));
    let id = safe.matching(&name).next().unwrap().id();
    safe.change(|database| {
        database
            .entry_mut(id)?
            .set_unprotected(POLICY_FIELD, "sesion");
        Some(())
    })
    .unwrap();
    assert!(matches!(safe.find(&name), Found::One(Policy::Each)));
    for policy in [
        Policy::Project,
        Policy::Session,
        Policy::Each,
        Policy::EachPassword,
    ] {
        assert_eq!(Policy::parse(policy.word()), Some(policy));
    }
}

#[test]
fn doubled_and_deleted_entries() {
    let dir = temp_dir("safe-doubled");
    let mut safe = new_safe(&dir);
    let name = reference("svc", "key");
    safe.put(&name, "v", None, false).unwrap();
    safe.change(|database| {
        let group = group_named(database, "svc");
        let mut group = database.group_mut(group)?;
        group.add_entry().set_unprotected(fields::TITLE, "key");
        Some(())
    })
    .unwrap();
    assert!(matches!(safe.find(&name), Found::Many(2)));
    assert!(safe.value(&name).is_none());

    // KeePassXC moves a deleted entry, or a whole group, into the bin.
    safe.change(|database| {
        let bin = group_named(database, "Recycle Bin");
        database.meta.recyclebin_uuid = Some(bin.uuid());
        let group = group_named(database, "svc");
        database.group_mut(group)?.move_to(bin).ok()
    })
    .unwrap();
    assert!(matches!(safe.find(&name), Found::Nothing));
    assert!(safe.is_empty());
}

#[test]
fn approvals_are_kept_in_the_safe_and_are_not_a_secret_of_it() {
    let dir = temp_dir("safe-rules");
    let mut safe = new_safe(&dir);
    let rule = Rule {
        folder: "/work".into(),
        program: "/usr/bin/npx".into(),
        command: vec!["npx".into(), "server@1".into()],
        interpreter: None,
        environment: String::new(),
        reference: "secret://svc/key".into(),
    };
    safe.remember(std::slice::from_ref(&rule)).unwrap();
    let saved = std::fs::read(&safe.path).unwrap();
    safe.remember(std::slice::from_ref(&rule)).unwrap();
    assert_eq!(
        std::fs::read(&safe.path).unwrap(),
        saved,
        "nothing new, no save"
    );
    let again = Safe::open(&safe.path, PASSWORD).unwrap();
    assert_eq!(again.rules(), [rule]);
    assert_eq!(again.len(), 0);
}

#[test]
fn a_save_leaves_no_copy_and_a_leftover_does_not_block_it() {
    let dir = temp_dir("safe-leftover");
    let mut safe = new_safe(&dir);
    let folder = safe.path.parent().unwrap().to_owned();
    std::fs::write(folder.join(".azukari-0000000000000000.kdbx.new"), b"cut").unwrap();
    safe.put(&reference("svc", "key"), "v", None, false)
        .unwrap();
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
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
    let mut old = header_bytes();
    old[10] = 3;
    assert_eq!(header::check(&old).unwrap_err(), SafeError::OldFormat);
}

fn header_bytes() -> Vec<u8> {
    let key = DatabaseKey::new().with_password(PASSWORD);
    let mut bytes = Vec::new();
    Database::new().save(&mut bytes, key).unwrap();
    bytes
}
