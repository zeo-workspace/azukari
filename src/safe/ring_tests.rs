use super::*;
use crate::test_util::temp_dir;

const PASSWORD: &str = "fixture password";

fn new_ring(name: &str) -> (Ring, PathBuf) {
    let path = temp_dir(name).join("azukari/agents.kdbx");
    (Ring::create(&path, PASSWORD).unwrap(), path)
}

#[test]
fn a_new_ring_has_the_shared_compartment_and_opens_with_the_password_alone() {
    let (ring, path) = new_ring("ring-new");
    let places = ring.places();
    assert_eq!(places.len(), 1);
    assert!(places[0].shared && places[0].covers(Path::new("/anywhere")));
    ring.open_place(&places[0].id).unwrap();
    assert_eq!(
        Ring::open(&path, "other").unwrap_err(),
        SafeError::WrongPassword
    );
    // Opening again makes nothing new.
    assert_eq!(Ring::open(&path, PASSWORD).unwrap().places(), places);
}

/// What `KeePassXC` needs to open the compartments by itself (its user guide, Automatic
/// Database Opening).
#[test]
fn the_entries_are_what_keepassxc_opens_by_itself() {
    let (mut ring, path) = new_ring("ring-autoopen");
    ring.add_project(Path::new("/home/me/site")).unwrap();
    let database = ring.file.database();
    let root = database.root();
    let group = root.group_by_name("AutoOpen").unwrap();
    let entries: Vec<_> = group.entries().collect();
    assert_eq!(entries.len(), 2);
    for entry in entries {
        let url = entry.get_url().unwrap();
        let file = url.replace("{DB_DIR}", &path.parent().unwrap().display().to_string());
        assert_ne!(file, url);
        // The password alone, no key file.
        assert_eq!(entry.get_username(), Some(""));
        SafeFile::open(Path::new(&file), entry.get_password().unwrap()).unwrap();
    }
}

#[test]
fn each_compartment_has_a_key_of_its_own() {
    let (mut ring, _) = new_ring("ring-keys");
    ring.add_project(Path::new("/home/me/a")).unwrap();
    ring.add_project(Path::new("/home/me/b")).unwrap();
    let held = ring.held();
    assert_eq!(held.len(), 3);
    for one in &held {
        for other in &held {
            let path = ring.path_of(&one.place.id).unwrap();
            let opens = SafeFile::open(&path, &other.key).is_ok();
            assert_eq!(opens, one.place.id == other.place.id);
        }
    }
}

#[test]
fn a_project_covers_its_folders_and_what_is_inside() {
    let (mut ring, path) = new_ring("ring-folders");
    let made = ring.add_project(Path::new("/home/me/site")).unwrap();
    let places = Ring::open(&path, PASSWORD).unwrap().places();
    let place = places.iter().find(|p| p.id == *made.id()).unwrap();
    assert_eq!((place.name.as_str(), place.shared), ("site", false));
    for (folder, covered) in [
        ("/home/me/site", true),
        ("/home/me/site/api", true),
        ("/home/me/site-2", false),
        ("/home/me", false),
        ("/", false),
    ] {
        assert_eq!(place.covers(Path::new(folder)), covered, "{folder}");
    }
}

#[test]
fn a_root_folder_written_by_hand_covers_nothing() {
    let (mut ring, _) = new_ring("ring-root");
    ring.add_project(Path::new("/home/me/site")).unwrap();
    ring.file
        .change(|database| {
            let key = database
                .iter_all_entries()
                .find(|entry| entry.get(FOLDERS).is_some())?
                .id();
            database
                .entry_mut(key)?
                .set_unprotected(FOLDERS, "/\nrelative\n /srv/site ");
            Some(())
        })
        .unwrap();
    let places = ring.places();
    let place = places.iter().find(|p| !p.shared).unwrap();
    assert_eq!(place.folders, [PathBuf::from("/srv/site")]);
}

#[test]
fn a_lost_file_is_named_and_a_lost_index_is_made_again() {
    let (mut ring, _) = new_ring("ring-lost");
    let made = ring.add_project(Path::new("/home/me/site")).unwrap();
    let (index, new) = ring.index().unwrap();
    assert!(new && index.places().is_empty());
    assert!(!ring.index().unwrap().1);
    let of_index = ring
        .file
        .database()
        .iter_all_entries()
        .find(|entry| entry.get_title() == Some(INDEX_TITLE))
        .and_then(|entry| Id::parse(entry.get(COMPARTMENT)?))
        .unwrap();
    for (gone, new) in [(&of_index, true), (made.id(), false)] {
        std::fs::remove_file(ring.path_of(gone).unwrap()).unwrap();
        assert_eq!(ring.index().unwrap().1, new);
    }
    let said = ring.open_place(made.id()).unwrap_err().to_string();
    assert!(said.contains("site") && said.contains("missing"), "{said}");
}
