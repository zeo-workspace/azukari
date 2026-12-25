use super::*;
use crate::test_util::{id, temp_dir};
use std::path::PathBuf;

const KEY: &str = "fixture-key";

fn place(which: &str, folder: &str) -> Place {
    Place {
        id: id(which),
        name: folder.to_owned(),
        shared: false,
        folders: vec![PathBuf::from(folder)],
    }
}

fn named(name: &str) -> Details {
    Details {
        name: name.to_owned(),
        ..Details::for_variable("KEY")
    }
}

#[test]
fn the_index_follows_the_compartments() {
    let path = temp_dir("index").join("index.kdbx");
    let mut index = Index::create(&path, KEY).unwrap();
    index
        .set_places(vec![place("0000000a", "/w"), place("0000000b", "/w/in")])
        .unwrap();
    let mut set = |place: &str, secrets: &[(&str, &str)]| {
        let secrets = secrets.iter().map(|(which, name)| Listed {
            id: id(which),
            place: id(place),
            details: named(name),
            value_since: None,
        });
        index
            .set_secrets(&id(place), "print".into(), secrets)
            .unwrap();
    };
    set("0000000a", &[("00000001", "b")]);
    set("0000000b", &[("00000002", "A"), ("00000001", "c")]);

    let mut index = Index::open(&path, KEY).unwrap();
    let titles: Vec<_> = index.secrets().iter().map(|s| s.details.title()).collect();
    assert_eq!(titles, ["A", "b", "c"]);
    assert_eq!(index.at(&id("00000001")).count(), 2);
    assert!(index.is_current(&id("0000000a"), "print"));
    assert!(!index.is_current(&id("0000000a"), "other"));

    // The closest project wins.
    let of = |folder: &str| index.project_of(Path::new(folder)).map(|p| p.id.clone());
    assert_eq!(of("/w/in/deep"), Some(id("0000000b")));
    assert_eq!(of("/w/other"), Some(id("0000000a")));
    assert_eq!(of("/elsewhere"), None);

    index.set_places(vec![place("0000000b", "/w/in")]).unwrap();
    assert_eq!(index.secrets().len(), 2);
    assert!(!index.is_current(&id("0000000a"), "print"));
}

#[test]
fn nothing_new_saves_nothing_and_a_broken_one_is_told() {
    let path = temp_dir("index-same").join("index.kdbx");
    let mut index = Index::create(&path, KEY).unwrap();
    index.set_places(vec![place("0000000a", "/w")]).unwrap();
    let saved = std::fs::read(&path).unwrap();
    index.set_places(vec![place("0000000a", "/w")]).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), saved);

    let mut file = SafeFile::open(&path, KEY).unwrap();
    file.change(|database| {
        let entry = database.iter_all_entries().next()?.id();
        database
            .entry_mut(entry)?
            .set_protected(fields::PASSWORD, "{}");
        Some(())
    })
    .unwrap();
    assert!(Index::open(&path, KEY).is_err());
}
