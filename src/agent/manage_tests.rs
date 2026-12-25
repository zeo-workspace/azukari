use super::super::broker::Request;
use super::super::test_broker::*;
use super::super::window::Scope;
use super::*;
use crate::reference::Reference;
use crate::secret::Policy;

fn new(home: Home, variable: &str, value: Option<&str>) -> New {
    New {
        home,
        details: Details::for_variable(variable),
        value: value.map(|text| Zeroizing::new(text.to_owned())),
    }
}

fn change(id: &Id, changes: Changes) -> Edit {
    Edit {
        id: id.clone(),
        changes,
        home: None,
        new_value: false,
    }
}

fn renamed(name: &str) -> Changes {
    Changes {
        name: Some(name.into()),
        ..Changes::default()
    }
}

fn read(peer: &Peer, ids: &[Id]) -> Request {
    Request {
        peer: peer.clone(),
        references: ids
            .iter()
            .map(|id| Reference::new(id.clone(), None))
            .collect(),
    }
}

/// Storing takes one password for every place, and no window when the values are given.
#[test]
fn what_a_process_brought_it_may_read_back() {
    let scene = scene("manage-add", &[]);
    scene.passwords(&[Some(PASSWORD), Some("typed")]);
    let me = here("import");
    let stored = scene
        .broker
        .add(
            &me,
            vec![
                new(project("/work"), "A", Some("one")),
                new(Home::Shared, "B", None),
                new(project("/work"), "A", Some("one")),
            ],
        )
        .unwrap()
        .unwrap();
    assert_eq!([stored[0].1, stored[1].1, stored[2].1], [true, true, false]);
    assert_eq!(stored[0].0, stored[2].0);
    let ids = [stored[0].0.clone(), stored[1].0.clone()];
    assert_eq!(scene.known(&read(&me, &ids)).unwrap(), ["one", "typed"]);
    // Another process of the same session is asked about.
    let mut other = me;
    other.process.pid += 1;
    assert!(scene.known(&read(&other, &ids)).is_none());
}

/// Otherwise a program could store rubbish, wait for the operator to put the real value in
/// its place, and read that.
#[test]
fn a_value_changed_later_is_not_the_one_a_process_brought() {
    let scene = scene("manage-later", &[]);
    scene.passwords(&[Some(PASSWORD), Some("the real one")]);
    let me = here("server");
    let brought = vec![new(project("/work"), "A", Some("rubbish"))];
    let stored = scene.broker.add(&me, brought).unwrap().unwrap();
    let id = stored[0].0.clone();
    let request = read(&me, std::slice::from_ref(&id));
    assert_eq!(scene.known(&request).unwrap(), ["rubbish"]);
    let edit = Edit {
        new_value: true,
        ..change(&id, Changes::default())
    };
    assert_eq!(scene.broker.edit(&here("azukari"), &edit), Ok(true));
    assert!(scene.known(&request).is_none());
}

#[test]
fn a_change_is_shown_before_it_is_made() {
    let scene = scene("manage-edit", &[("A", Policy::Each)]);
    scene
        .passwords(&[Some(PASSWORD)])
        .confirmations(&[false, true]);
    let me = here("zeo");
    let looser = Changes {
        policy: Some(Policy::Project),
        hosts: Some(vec!["example.net".into()]),
        ..Changes::default()
    };
    let edit = change(&scene.ids[0], looser);
    assert_eq!(scene.broker.edit(&me, &edit), Ok(false));
    let details = |scene: &Scene| {
        let listing = scene.broker.list(&here("azukari"), false).unwrap().unwrap();
        listing.secrets[0].details.clone()
    };
    assert_eq!(details(&scene).policy, Policy::Each);
    assert_eq!(scene.broker.edit(&me, &edit), Ok(true));
    assert_eq!(details(&scene).policy, Policy::Project);
    let changes = scene.changes();
    assert_eq!(changes[0].title, "Change A?");
    assert_eq!(
        changes[0].lines,
        ["Asked for: each → project", "Hosts: — → example.net"]
    );
    // Nothing to change is nothing to ask.
    assert_eq!(scene.broker.edit(&me, &edit), Ok(true));
    assert_eq!(scene.changes().len(), 2);
}

#[test]
fn a_secret_moves_to_another_project_and_keeps_its_id() {
    let scene = scene("manage-move", &[("A", Policy::Session)]);
    scene
        .passwords(&[Some(PASSWORD)])
        .confirmations(&[true])
        .decisions(vec![yes(&[0], Scope::Once)]);
    let edit = Edit {
        home: Some(Home::Shared),
        ..change(&scene.ids[0], renamed("mine"))
    };
    assert_eq!(scene.broker.edit(&here("zeo"), &edit), Ok(true));
    assert_eq!(
        scene.changes()[0].lines,
        ["Name: — → mine", "Safe: work → shared"]
    );
    assert_eq!(scene.decide(&scene.asks("server", &[0])), ["value of A"]);
    assert_eq!(scene.questions()[0].items[0].place, "shared");
    assert!(scene.questions()[0].items[0].shared);
}

#[test]
fn removing_is_asked_about_and_then_nothing_finds_it() {
    let scene = scene("manage-remove", &[("A", Policy::Session)]);
    scene
        .passwords(&[Some(PASSWORD)])
        .confirmations(&[false, true]);
    let id = &scene.ids[0];
    let me = here("zeo");
    assert_eq!(scene.broker.remove(&me, id), Ok(false));
    assert_eq!(scene.broker.remove(&me, id), Ok(true));
    let change = &scene.changes()[0];
    assert_eq!(change.title, "Remove A?");
    assert!(
        change.lines[0].contains(&format!("[azukari:A:{id}]")),
        "{change:?}"
    );
    let removed = change.removes.as_ref().unwrap();
    assert_eq!(
        (removed.name.as_str(), removed.place.as_str()),
        ("A", "work")
    );
    assert!(scene.broker.remove(&me, id).is_err());
    assert_eq!(scene.decide(&scene.asks("server", &[0])), ["absent"]);
}

#[test]
fn what_cannot_be_kept_is_refused_before_any_password() {
    let scene = scene("manage-bad", &[]);
    let me = here("import");
    for variable in ["", "1A", "A-B"] {
        let bad = vec![new(Home::Shared, variable, Some("v"))];
        assert!(scene.broker.add(&me, bad).is_err(), "{variable}");
    }
    assert_eq!(scene.asked_passwords(), []);
    scene.passwords(&[Some(PASSWORD)]);
    let empty = vec![new(Home::Shared, "A", Some(""))];
    assert!(scene.broker.add(&me, empty).is_err());
}

#[test]
fn the_list_names_every_secret_and_says_what_is_open() {
    let scene = scene_with(
        "manage-list",
        &[
            (project("/work"), Details::for_variable("A")),
            (project("/other"), Details::for_variable("B")),
        ],
    );
    scene.passwords(&[Some(PASSWORD)]);
    let mut inside = here("azukari");
    inside.purpose.folder = "/work/src".into();
    let listing = scene.broker.list(&inside, false).unwrap().unwrap();
    let mut places: Vec<_> = listing
        .places
        .iter()
        .map(|one| (one.place.name.as_str(), one.open, one.here))
        .collect();
    places.sort_unstable();
    assert_eq!(
        places,
        [
            ("other", false, false),
            ("shared", true, false),
            ("work", true, true)
        ]
    );
    assert_eq!(listing.secrets.len(), 2);
}

#[test]
fn an_old_reference_finds_its_secret_with_one_password_for_the_rest() {
    let old = "secret://figma/api-key".to_owned();
    let details = Details {
        was: Some(old.clone()),
        ..Details::for_variable("FIGMA_API_KEY")
    };
    let scene = scene_with("manage-was", &[(project("/other"), details)]);
    scene.passwords(&[Some(PASSWORD)]);
    let home = project("/new");
    let known = scene
        .broker
        .once_was(
            &here("import"),
            &[old, "secret://figma/none".into()],
            vec![home.clone()],
        )
        .unwrap();
    let found = Some((scene.ids[0].clone(), "FIGMA_API_KEY".to_owned()));
    assert_eq!(known, [found, None]);
    let more = vec![new(home, "B", Some("v"))];
    assert!(scene.broker.add(&here("import"), more).unwrap().is_some());
}

/// A program that watches the safe may ask as often as it likes: nobody sees a window for it.
#[test]
fn a_list_of_what_is_open_never_asks() {
    let scene = scene("manage-if-open", &[("A", Policy::Session)]);
    let me = here("zeo");
    assert!(scene.broker.list(&me, true).unwrap().is_none());
    scene.passwords(&[Some(PASSWORD)]);
    let asked = scene.broker.list(&me, false).unwrap().unwrap();
    let open = scene.broker.list(&me, true).unwrap().unwrap();
    assert_eq!(open.secrets, asked.secrets);
    assert!(open.secrets[0].value_since_s.is_some());
}
