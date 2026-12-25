use super::*;
use crate::test_util::{id, temp_dir};

const KEY: &str = "fixture-key";

fn new_one(name: &str) -> Compartment {
    let path = temp_dir(name).join("one.kdbx");
    Compartment::create(&path, id("00000001"), KEY, "work").unwrap()
}

fn again(one: &Compartment) -> Compartment {
    Compartment::open(one.file.path(), one.id.clone(), KEY).unwrap()
}

fn full() -> Details {
    Details {
        name: "Pages deploy · ção".into(),
        service: "cloudflare".into(),
        site: "example.com".into(),
        note: "Only this zone.\nMade by hand.".into(),
        hosts: vec!["api.cloudflare.com".into()],
        expires: Day::parse("2027-01-31"),
        policy: Policy::Each,
        was: Some("secret://cloudflare/pages".into()),
        ..Details::for_variable("CLOUDFLARE_API_TOKEN")
    }
}

#[test]
fn everything_comes_back_after_reopening() {
    let mut one = new_one("compartment-values");
    let bare = Details::for_variable("KEY");
    let values = [
        "plain",
        "ção·日本·🔑",
        "<a>&\"']]>",
        "  spaces  ",
        "l1\nl2\r\n\t",
    ];
    for (index, value) in values.iter().enumerate() {
        one.add(&id(&format!("0000000{index}")), &bare, value)
            .unwrap();
    }
    one.add(&id("k7m2q9x4"), &full(), "v").unwrap();
    let again = again(&one);
    for (index, value) in values.iter().enumerate() {
        let id = id(&format!("0000000{index}"));
        assert_eq!(&*again.value(&id).unwrap(), value.as_bytes());
        assert_eq!(again.details(&id), Some(bare.clone()));
    }
    assert_eq!(again.details(&id("k7m2q9x4")), Some(full()));
    assert_eq!(again.secrets().len(), values.len() + 1);
}

/// Where `KeePassXC` shows each field; changing this breaks the files already written.
#[test]
fn fields_are_where_keepassxc_shows_them() {
    let mut one = new_one("compartment-fields");
    one.add(&id("k7m2q9x4"), &full(), "v").unwrap();
    let entry = one.only(&id("k7m2q9x4")).unwrap();
    assert_eq!(entry.get_title(), Some("Pages deploy · ção"));
    assert_eq!(entry.get_username(), Some("CLOUDFLARE_API_TOKEN"));
    assert_eq!(entry.get_password(), Some("v"));
    assert_eq!(entry.get_url(), Some("example.com"));
    assert_eq!(entry.parent().name, "cloudflare");
    assert_eq!(entry.times.expires, Some(true));
    assert_eq!(entry.get("azukari.policy"), Some("each"));
    assert_eq!(entry.get("azukari.id"), Some("k7m2q9x4"));
}

#[test]
fn an_edit_changes_what_differs_and_keeps_the_old_one_in_the_history() {
    let mut one = new_one("compartment-edit");
    let which = id("k7m2q9x4");
    one.add(&which, &full(), "one").unwrap();
    let mut new = full();
    new.service = "github".into();
    new.expires = None;
    new.policy = Policy::Session;
    one.edit(&which, &new, Some("two")).unwrap();
    let again = again(&one);
    assert_eq!(again.details(&which), Some(new));
    assert_eq!(&*again.value(&which).unwrap(), b"two");
    let entry = again.only(&which).unwrap();
    let before = entry.historical(0).unwrap();
    assert_eq!(before.get_password(), Some("one"));
    assert_eq!(
        one.edit(&id("00000009"), &full(), None),
        Err(SafeError::Gone)
    );
}

#[test]
fn a_removed_secret_waits_in_the_bin_without_its_approvals() {
    let mut one = new_one("compartment-remove");
    let which = id("k7m2q9x4");
    one.add(&which, &full(), "v").unwrap();
    one.add(&id("00000002"), &full(), "w").unwrap();
    let rule = |secret: &str| Rule {
        folder: "/work".into(),
        program: "/usr/bin/npx".into(),
        command: vec!["npx".into(), "server@1".into()],
        interpreter: None,
        environment: String::new(),
        secret: id(secret),
    };
    one.remember(&[rule("k7m2q9x4"), rule("00000002")]).unwrap();
    one.retire(&which).unwrap();
    let again = again(&one);
    assert_eq!(again.count(&which), 0);
    assert!(again.value(&which).is_none());
    assert_eq!(again.rules(), [rule("00000002")]);
    let database = again.file.database();
    let bin = database.recycle_bin().unwrap();
    assert_eq!(bin.entries().count(), 1);

    // Moved to another compartment: nothing of it stays, not even in the bin.
    one.take_out(&id("00000002")).unwrap();
    assert!(one.secrets().is_empty() && one.rules().is_empty());
}

#[test]
fn a_copy_made_in_keepassxc_is_not_guessed_about() {
    let mut one = new_one("compartment-copy");
    let which = id("k7m2q9x4");
    one.add(&which, &full(), "v").unwrap();
    one.add(&which, &full(), "w").unwrap();
    assert_eq!(one.count(&which), 2);
    assert!(one.value(&which).is_none() && one.details(&which).is_none());
}

#[test]
fn an_entry_written_by_hand_gets_an_id_and_what_it_lacks() {
    let one = new_one("compartment-adopt");
    let mut other = SafeFile::open(one.file.path(), KEY).unwrap();
    other
        .change(|database| {
            let mut root = database.root_mut();
            let mut entry = root.add_entry();
            entry.set_unprotected(fields::TITLE, "Stripe (live)\tkey");
            entry.set_unprotected(fields::USERNAME, "me@example.com");
            entry.set_unprotected(fields::NOTES, "a\r\nb\u{7}");
            entry.set_unprotected("azukari.policy", "sesion");
            entry.set_protected(fields::PASSWORD, "v");
            // No value: nothing to refer to.
            root.add_entry().set_unprotected(fields::TITLE, "a memo");
            Some(())
        })
        .unwrap();
    let mut one = one;
    assert_eq!(one.refresh(), Ok(true));
    let secrets = one.secrets();
    assert_eq!(secrets.len(), 1);
    let (which, details) = &secrets[0];
    assert_eq!(details.variable, "STRIPE__LIVE__KEY");
    assert_eq!(details.name, "Stripe (live) key");
    assert_eq!(details.note, "a\nb ");
    // Misspelt, so the strict one.
    assert_eq!(details.policy, Policy::Each);
    // It is in the file: a reference to it works from then on.
    assert_eq!(again(&one).secrets()[0].0, *which);
    // An edit writes only what it was asked to: the user name stays the operator's.
    let mut new = details.clone();
    new.policy = Policy::Session;
    let which = which.clone();
    one.edit(&which, &new, None).unwrap();
    let entry = one.only(&which).unwrap();
    assert_eq!(entry.get_username(), Some("me@example.com"));
}

#[test]
fn a_value_is_as_old_as_its_last_change_whatever_else_changed() {
    let mut one = new_one("compartment-since");
    let which = id("k7m2q9x4");
    one.add(&which, &full(), "v").unwrap();
    // As if it had been stored on `day` of a month long past.
    let on = |one: &mut Compartment, day: &str| {
        let day = Day::parse(day).unwrap().end();
        let key = one.only(&which).unwrap().id();
        let change = |database: &mut Database| {
            database.entry_mut(key)?.times.last_modification = Some(day);
            Some(())
        };
        one.file.change(change).unwrap();
        day.and_utc().timestamp()
    };
    let first = on(&mut one, "2020-01-01");
    assert_eq!(one.value_since(&which), Some(first));
    let mut new = full();
    for (day, note) in [("2020-01-02", "a"), ("2020-01-03", "b")] {
        new.note = note.into();
        one.edit(&which, &new, None).unwrap();
        on(&mut one, day);
    }
    assert_eq!(again(&one).value_since(&which), Some(first), "only notes");
    one.edit(&which, &new, Some("w")).unwrap();
    let second = on(&mut one, "2020-01-04");
    one.edit(&which, &full(), None).unwrap();
    on(&mut one, "2020-01-05");
    assert_eq!(one.value_since(&which), Some(second));
    // Back to the first value: it was away meanwhile.
    one.edit(&which, &full(), Some("v")).unwrap();
    let third = on(&mut one, "2020-01-06");
    assert_eq!(again(&one).value_since(&which), Some(third));
    assert_eq!(one.value_since(&id("00000009")), None);
}

#[test]
fn the_same_value_for_the_same_variable_is_the_same_secret() {
    let mut one = new_one("compartment-same");
    one.add(&id("k7m2q9x4"), &full(), "v").unwrap();
    assert_eq!(one.same("CLOUDFLARE_API_TOKEN", "v"), Some(id("k7m2q9x4")));
    assert_eq!(one.same("OTHER", "v"), None);
    assert_eq!(one.same("CLOUDFLARE_API_TOKEN", "w"), None);
}

#[test]
fn approvals_are_not_a_secret_and_the_known_ones_save_nothing() {
    let mut one = new_one("compartment-rules");
    let rule = Rule {
        folder: "/work".into(),
        program: "/usr/bin/npx".into(),
        command: vec!["npx".into()],
        interpreter: None,
        environment: String::new(),
        secret: id("k7m2q9x4"),
    };
    one.remember(std::slice::from_ref(&rule)).unwrap();
    let saved = std::fs::read(one.file.path()).unwrap();
    one.remember(std::slice::from_ref(&rule)).unwrap();
    assert_eq!(std::fs::read(one.file.path()).unwrap(), saved);
    assert_eq!(again(&one).rules(), [rule]);
    assert_eq!(one.secrets(), []);
}
