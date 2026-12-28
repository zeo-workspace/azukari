use super::*;
use crate::agent::peer::Process;
use crate::agent::warning::Why;
use crate::agent::window::{AskingFolder, Change, Item, Question};
use crate::secret::Policy;
use crate::test_util::id;

const SESSION: Process = Process { pid: 1, started: 1 };

fn item(title: &str, warnings: &[&str]) -> Item {
    Item {
        id: id("k7m2q9x4"),
        title: title.to_owned(),
        variable: "KEY".to_owned(),
        about: String::new(),
        place: "work".to_owned(),
        shared: false,
        command: "npx server".to_owned(),
        jailed: None,
        starts_without: None,
        policy: Policy::Session,
        warnings: warnings
            .iter()
            .map(|&package| {
                Why::NoVersion {
                    package: package.to_owned(),
                }
                .into()
            })
            .collect(),
    }
}

/// One question, asked long enough ago for keys to count, and the time that is.
fn asked(question: Asking) -> (Asked, Instant) {
    let start = Instant::now();
    (Asked::new(1, 120, question, start), start + CALM)
}

fn release(items: Vec<Item>) -> Asking {
    release_in(items, Vec::new())
}

fn release_in(items: Vec<Item>, folders: Vec<AskingFolder>) -> Asking {
    Asking::Release(Question {
        session: SESSION,
        program: "zsh".to_owned(),
        folder: "/work".to_owned(),
        items,
        folders,
    })
}

fn change() -> Asking {
    Asking::Change(Change {
        session: SESSION,
        program: "zsh".to_owned(),
        title: "Remove?".to_owned(),
        lines: Vec::new(),
        action: "Remove".to_owned(),
        removes: None,
        edits: None,
    })
}

fn items(answer: Option<SeatAnswer>) -> (Vec<usize>, Scope) {
    match answer {
        Some(SeatAnswer::Release { items, lasts, .. }) => (items, lasts),
        other => panic!("{other:?}"),
    }
}

/// Somebody typing in another program when the question comes up approves nothing.
#[test]
fn no_key_counts_until_none_came_for_a_moment() {
    let start = Instant::now();
    let mut asked = Asked::new(1, 120, change(), start);
    let mut now = start;
    for _ in 0..10 {
        now += CALM / 2;
        assert!(asked.on_key(&Key::Char('y'), now).is_none());
    }
    assert!(!asked.is_armed(now));
    now += CALM;
    let answer = asked.on_key(&Key::Char('y'), now);
    assert!(matches!(answer, Some(SeatAnswer::Change(true))));
}

#[test]
fn only_what_is_ticked_is_released() {
    let (mut asked, now) = asked(release(vec![
        item("one", &[]),
        item("two", &["look twice"]),
        item("three", &[]),
    ]));
    assert_eq!(asked.ticks, [true, false, true]);
    for key in [Key::Down, Key::Char(' '), Key::Up, Key::Char(' ')] {
        assert!(asked.on_key(&key, now).is_none());
    }
    let answer = asked.on_key(&Key::Char('r'), now);
    assert_eq!(items(answer), (vec![1, 2], Scope::Session));
}

#[test]
fn the_folders_come_before_the_secrets_and_are_ticked_too() {
    let folder = |folder: &str, items: &[usize]| AskingFolder {
        folder: folder.to_owned(),
        items: items.to_vec(),
    };
    let folders = vec![folder("/a", &[0]), folder("/b", &[0, 1])];
    let question = release_in(vec![item("one", &[]), item("two", &[])], folders);
    let (mut asked, now) = asked(question);
    assert_eq!(asked.chosen(), 2);
    // Without /b, nobody asks for the second secret.
    asked.on_key(&Key::Down, now);
    asked.on_key(&Key::Char(' '), now);
    assert_eq!(
        (asked.chosen(), asked.folders.clone()),
        (1, vec![true, false])
    );
    let answer = asked.on_key(&Key::Char('r'), now);
    let Some(SeatAnswer::Release { items, folders, .. }) = answer else {
        panic!("{answer:?}");
    };
    assert_eq!((items, folders), (vec![0, 1], Some(vec![0])));
    asked.on_key(&Key::Up, now);
    asked.on_key(&Key::Char(' '), now);
    assert!(asked.on_key(&Key::Char('r'), now).is_none(), "for nobody");
}

#[test]
fn how_long_it_lasts_goes_round() {
    let (mut asked, now) = asked(release(vec![item("one", &[])]));
    asked.on_key(&Key::Right, now);
    asked.on_key(&Key::Right, now);
    let (_, lasts) = items(asked.on_key(&Key::Char('r'), now));
    assert_eq!(lasts, Scope::Hour);
    asked.on_key(&Key::Right, now);
    asked.on_key(&Key::Left, now);
    asked.on_key(&Key::Left, now);
    let (_, lasts) = items(asked.on_key(&Key::Char('r'), now));
    assert_eq!(lasts, Scope::Once);
}

#[test]
fn enter_never_releases_and_escape_denies() {
    let (mut one, now) = asked(release(vec![item("one", &[])]));
    assert!(one.on_key(&Key::Enter, now).is_none());
    assert_eq!(items(one.on_key(&Key::Escape, now)).0, [0usize; 0]);
    // With nothing ticked there is nothing to release.
    let (mut none, now) = asked(release(vec![item("one", &["look twice"])]));
    assert!(none.on_key(&Key::Char('r'), now).is_none());
    let (mut change, now) = asked(change());
    assert!(change.on_key(&Key::Enter, now).is_none());
    let answer = change.on_key(&Key::Escape, now);
    assert!(matches!(answer, Some(SeatAnswer::Change(false))));
}

fn text(answer: Option<SeatAnswer>) -> Option<String> {
    match answer {
        Some(SeatAnswer::Password(text)) => text.map(|text| text.to_string()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_password_is_typed_once_and_a_new_one_twice() {
    let confirm = PasswordFor::Release {
        names: vec!["Cloudflare".to_owned()],
    };
    let (mut once, now) = asked(Asking::Password(confirm.clone()));
    assert!(once.on_key(&Key::Enter, now).is_none());
    once.on_key(&Key::Char('a'), now);
    assert_eq!(text(once.on_key(&Key::Enter, now)).as_deref(), Some("a"));
    let (mut cancelled, now) = asked(Asking::Password(confirm));
    assert_eq!(text(cancelled.on_key(&Key::Escape, now)), None);

    let (mut twice, now) = asked(Asking::Password(PasswordFor::Create));
    for typed in ["a", "b"] {
        twice.on_key(&Key::Char(typed.chars().next().unwrap()), now);
        assert!(twice.on_key(&Key::Enter, now).is_none());
    }
    assert!(twice.unequal && !twice.is_again());
    twice.on_key(&Key::Char('c'), now);
    assert!(twice.on_key(&Key::Enter, now).is_none() && twice.is_again());
    twice.on_key(&Key::Char('c'), now);
    assert_eq!(text(twice.on_key(&Key::Enter, now)).as_deref(), Some("c"));
}

#[test]
fn it_says_how_long_is_left() {
    let start = Instant::now();
    let asked = Asked::new(1, 120, change(), start);
    assert_eq!(asked.left(start + Duration::from_secs(20)), 100);
    assert_eq!(asked.left(start + Duration::from_secs(500)), 0);
}
