use super::*;
use crate::agent::window::Scope;
use crate::secret::Policy;
use crate::test_util::id;

fn item(title: &str) -> Item {
    Item {
        id: id("k7m2q9x4"),
        title: title.to_owned(),
        variable: "KEY".to_owned(),
        about: String::new(),
        place: "shared".to_owned(),
        shared: true,
        command: "server".to_owned(),
        jailed: None,
        starts_without: None,
        policy: Policy::Session,
        warnings: Vec::new(),
    }
}

fn table(asked: &[(&str, Item)]) -> Table {
    Table::new(
        asked
            .iter()
            .map(|(folder, item)| (Path::new(*folder), item)),
    )
}

fn yes(items: &[usize], folders: Option<&[usize]>) -> Decision {
    Decision {
        released: items.to_vec(),
        folders: folders.map(<[usize]>::to_vec),
        scope: Scope::Session,
    }
}

#[test]
fn the_same_in_many_folders_is_one_row() {
    let table = table(&[
        ("/b", item("one")),
        ("/a", item("one")),
        ("/a", item("two")),
        ("/b", item("three")),
    ]);
    let titles: Vec<&str> = table.items.iter().map(|one| one.title.as_str()).collect();
    assert_eq!(titles, ["one", "two", "three"]);
    let folders: Vec<_> = table
        .folders
        .iter()
        .map(|one| (one.folder.as_str(), one.items.as_slice()))
        .collect();
    assert_eq!(folders, [("/a", &[0, 1][..]), ("/b", &[0, 2])]);
}

#[test]
fn a_yes_is_for_the_ticked_rows_of_the_ticked_folders() {
    let table = table(&[
        ("/b", item("one")),
        ("/a", item("one")),
        ("/a", item("two")),
        ("/b", item("three")),
    ]);
    assert_eq!(
        table.released(&yes(&[0, 1, 2], Some(&[0, 1]))),
        [0, 1, 2, 3]
    );
    assert_eq!(table.released(&yes(&[0, 1, 2], Some(&[1]))), [0, 3]);
    assert_eq!(table.released(&yes(&[0, 1], Some(&[0]))), [1, 2]);
    // "three" is not asked for in the only folder that is ticked.
    assert_eq!(table.released(&yes(&[2], Some(&[0]))), [0usize; 0]);
    // What was not asked, and an answer that knows nothing of folders.
    assert_eq!(table.released(&yes(&[7], Some(&[0, 9]))), [0usize; 0]);
    assert_eq!(table.released(&yes(&[0, 1, 2], None)), [0usize; 0]);
}

#[test]
fn one_folder_needs_no_word_about_it() {
    let table = table(&[("/a", item("one")), ("/a", item("two"))]);
    assert_eq!(table.released(&yes(&[1], None)), [1]);
}

/// They differ in something the row does not show, so one tick must not stand for both.
#[test]
fn two_alike_in_one_folder_stay_two_rows() {
    let table = table(&[
        ("/a", item("one")),
        ("/a", item("one")),
        ("/b", item("one")),
    ]);
    assert_eq!(table.items.len(), 2);
    assert_eq!(table.released(&yes(&[0], Some(&[0, 1]))), [0, 2]);
}

/// A reason to look twice in one folder is not one in the other.
#[test]
fn what_is_said_about_one_folder_is_not_said_of_another() {
    let mut elsewhere = item("one");
    elsewhere.policy = Policy::Each;
    let table = table(&[("/a", item("one")), ("/b", elsewhere)]);
    assert_eq!(table.items.len(), 2);
    assert_eq!(table.folders[1].items, [1]);
}
