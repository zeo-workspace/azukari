use super::*;
use crate::test_util::{id, temp_dir};
use std::collections::BTreeSet;

const PASSWORD: &str = "fixture password";
const NOW: Now = Duration::from_secs(1_000);

fn wants(ids: &[&Id], folder: &str) -> Wanted {
    Wanted {
        ids: ids.iter().map(|id| (*id).clone()).collect(),
        folders: vec![folder.into()],
        homes: Vec::new(),
    }
}

fn storing(home: &Home) -> Wanted {
    Wanted {
        homes: vec![home.clone()],
        ..Wanted::default()
    }
}

/// One secret in each of `/w/a`, `/w/b` and the shared compartment, and the vault closed.
fn three(name: &str) -> (Vault, [Id; 3]) {
    let mut vault = Vault::new(temp_dir(name).join("azukari/agents.kdbx"));
    vault.create(PASSWORD, &Wanted::default(), NOW).unwrap();
    let homes = [
        Home::Project("/w/a".into()),
        Home::Project("/w/b".into()),
        Home::Shared,
    ];
    let ids = homes.map(|home| {
        vault.unlock(PASSWORD, &storing(&home), NOW).unwrap();
        let value = format!("value in {home:?}");
        let (id, new) = vault
            .add(&home, &Details::for_variable("KEY"), &value)
            .unwrap();
        assert!(new);
        id
    });
    vault.close();
    (vault, ids)
}

fn open_names(vault: &Vault) -> BTreeSet<String> {
    vault
        .open_places()
        .map(|(place, _)| place.name.clone())
        .collect()
}

/// The whole point: the password opens what was asked for, and not the rest.
#[test]
fn a_password_opens_one_project_and_the_shared_keys() {
    let (mut vault, [a, b, shared]) = three("vault-one");
    assert!(vault.lacks(&wants(&[&a], "/w/a")));
    vault.unlock(PASSWORD, &wants(&[&a], "/w/a"), NOW).unwrap();
    assert_eq!(
        open_names(&vault),
        ["a", "shared"].map(str::to_owned).into()
    );
    assert!(matches!(vault.find(&a), Found::One(..)));
    assert!(matches!(vault.find(&b), Found::Closed));
    assert!(vault.value(&a).is_some() && vault.value(&shared).is_some());
    assert!(vault.value(&b).is_none());
    // Its name is known all the same.
    assert_eq!(vault.index().unwrap().secrets().len(), 3);
    assert!(!vault.lacks(&wants(&[&a, &shared], "/w/a")));
    assert!(vault.lacks(&wants(&[&b], "/w/a")));
    // What does not exist needs no password to say so.
    assert!(!vault.lacks(&wants(&[&id("zzzzzzzz")], "/w/a")));
    assert!(matches!(vault.find(&id("zzzzzzzz")), Found::Nothing));
}

#[test]
fn what_is_open_closes_in_its_time() {
    let (mut vault, [a, b, _]) = three("vault-time");
    vault.unlock(PASSWORD, &wants(&[&a], "/w/a"), NOW).unwrap();
    let later = NOW + Duration::from_hours(5);
    vault
        .unlock(PASSWORD, &wants(&[&b], "/w/b"), later)
        .unwrap();
    assert!(!vault.tidy(later));
    assert!(vault.tidy(NOW + LASTS));
    assert_eq!(
        open_names(&vault),
        ["b", "shared"].map(str::to_owned).into()
    );
    assert!(vault.tidy(later + LASTS));
    assert!(!vault.is_open());
}

#[test]
fn the_wrong_password_opens_nothing() {
    let (mut vault, [a, ..]) = three("vault-wrong");
    assert_eq!(
        vault.unlock("other", &wants(&[&a], "/w/a"), NOW),
        Err(SafeError::WrongPassword)
    );
    assert!(!vault.is_open());
}

#[test]
fn the_same_token_twice_is_one_secret() {
    let (mut vault, [a, ..]) = three("vault-same");
    let home = Home::Project("/w/a".into());
    vault.unlock(PASSWORD, &storing(&home), NOW).unwrap();
    let value = format!("value in {home:?}");
    let details = Details::for_variable("KEY");
    assert_eq!(vault.add(&home, &details, &value), Ok((a.clone(), false)));
    let (other, new) = vault.add(&home, &details, "another").unwrap();
    assert!(new && other != a);

    // What was not said of it is taken, and what was said stays.
    let hosts = |host: &str| Details {
        note: "for the deploy".to_owned(),
        hosts: vec![host.to_owned()],
        ..details.clone()
    };
    for host in ["api.example.com", "other.example.com"] {
        assert_eq!(
            vault.add(&home, &hosts(host), &value),
            Ok((a.clone(), false))
        );
    }
    match vault.find(&a) {
        Found::One(kept, _) => assert_eq!(*kept, hosts("api.example.com")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_moved_secret_keeps_its_id() {
    let (mut vault, [a, ..]) = three("vault-move");
    let to = Home::Project("/w/b".into());
    let mut wanted = wants(&[&a], "/w/a");
    wanted.homes = vec![to.clone()];
    vault.unlock(PASSWORD, &wanted, NOW).unwrap();
    vault.relocate(&a, &to).unwrap();
    match vault.find(&a) {
        Found::One(_, place) => assert_eq!(place.name, "b"),
        other => panic!("{other:?}"),
    }
    vault.close();
    vault.unlock(PASSWORD, &wants(&[], "/w/a"), NOW).unwrap();
    assert!(matches!(vault.find(&a), Found::Closed));
}

/// `KeePassXC` opens every compartment: what it saves in one that is closed here shows
/// after the next password.
#[test]
fn a_change_made_elsewhere_is_seen_in_a_closed_compartment() {
    let (mut vault, [a, b, _]) = three("vault-elsewhere");
    let mut other = Vault::new(vault.path.clone());
    other.unlock(PASSWORD, &wants(&[&b], "/w/b"), NOW).unwrap();
    let Found::One(mut details, _) = other.find(&b) else {
        panic!("closed");
    };
    details.name = "renamed".into();
    let place = other.home_of(&b).unwrap();
    let compartment = other.compartment_mut(&place).unwrap();
    compartment.edit(&b, &details, None).unwrap();

    vault.unlock(PASSWORD, &wants(&[&a], "/w/a"), NOW).unwrap();
    assert!(matches!(vault.find(&b), Found::Closed));
    let index = vault.index().unwrap();
    assert_eq!(index.at(&b).next().unwrap().details.name, "renamed");
    assert_eq!(
        open_names(&vault),
        ["a", "shared"].map(str::to_owned).into()
    );
}

/// One lost file must not take the others with it.
#[test]
fn a_missing_file_is_an_error_only_for_what_is_in_it() {
    let (mut vault, [a, b, _]) = three("vault-missing");
    vault.unlock(PASSWORD, &wants(&[&a], "/w/a"), NOW).unwrap();
    let place = vault.home_of(&a).unwrap();
    let folder = vault.path.parent().unwrap().join("compartments");
    std::fs::remove_file(folder.join(format!("{place}.kdbx"))).unwrap();
    assert!(vault.refresh().is_err());
    assert!(matches!(vault.find(&a), Found::Closed));
    vault.unlock(PASSWORD, &wants(&[&b], "/w/a"), NOW).unwrap();
    let error = vault
        .unlock(PASSWORD, &wants(&[&a], "/w/a"), NOW)
        .unwrap_err();
    assert!(error.to_string().contains("missing"), "{error}");
}

#[test]
fn where_a_folder_stores() {
    let (mut vault, _) = three("vault-homes");
    vault.unlock(PASSWORD, &Wanted::default(), NOW).unwrap();
    let root = temp_dir("vault-project");
    std::fs::create_dir_all(root.join("web/src")).unwrap();
    std::fs::create_dir(root.join(".git")).unwrap();
    let index = vault.index().unwrap();
    let new = |home: Home| match target(index, &home) {
        Target::New(folder) => Some(folder),
        _ => None,
    };
    assert_eq!(new(Home::Around(root.join("web/src"))), Some(root.clone()));
    assert_eq!(new(Home::Project(root.join("web"))), Some(root.join("web")));
    // Inside a project that has a compartment, unless another is named.
    assert_eq!(new(Home::Around("/w/a/inside".into())), None);
    assert!(new(Home::Project("/w/a/inside".into())).is_some());
    assert!(matches!(
        target(index, &Home::Around("/".into())),
        Target::Nowhere
    ));
}

#[test]
fn a_home_folder_is_no_project() {
    let home = temp_dir("vault-home");
    std::fs::create_dir(home.join(".git")).unwrap();
    std::fs::create_dir_all(home.join("notes")).unwrap();
    assert_eq!(project_root(&home, Some(&home)), None);
    let notes = home.join("notes");
    assert_eq!(project_root(&notes, Some(&home)), Some(notes));
    assert_eq!(project_root(Path::new("/"), None), None);
}

/// An import may store in several projects: one password for all of them.
#[test]
fn one_password_opens_every_place_something_is_stored_in() {
    let mut vault = Vault::new(temp_dir("vault-several").join("agents.kdbx"));
    vault.create(PASSWORD, &Wanted::default(), NOW).unwrap();
    let homes = vec![
        Home::Project("/w/a".into()),
        Home::Shared,
        Home::Project("/w/b".into()),
        Home::Project("/w/a".into()),
    ];
    let wanted = Wanted {
        homes: homes.clone(),
        ..Wanted::default()
    };
    vault.unlock(PASSWORD, &wanted, NOW).unwrap();
    assert!(!vault.lacks(&wanted));
    assert_eq!(vault.index().unwrap().places().len(), 3);
    for home in &homes {
        vault
            .add(home, &Details::for_variable("KEY"), "value")
            .unwrap();
    }
}
