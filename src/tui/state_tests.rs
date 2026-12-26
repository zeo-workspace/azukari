use super::*;
use crate::agent::peer::Process;
use crate::agent::seat::Asking;
use crate::agent::window::Change;
use crate::safe::ring::Place;
use crate::secret::Details;
use crate::test_util::id;
use std::time::Duration;

fn now() -> Instant {
    Instant::now()
}

fn place(own: &str, name: &str, here: bool) -> WirePlace {
    let shared = name == "shared";
    WirePlace {
        place: Place {
            id: id(own),
            name: name.to_owned(),
            shared,
            folders: if shared {
                Vec::new()
            } else {
                vec![format!("/{name}").into()]
            },
        },
        open: here || shared,
        here,
    }
}

fn secret(own: &str, place: &str, variable: &str, service: &str) -> WireSecret {
    WireSecret {
        id: id(own),
        place: id(place),
        details: Details {
            service: service.to_owned(),
            ..Details::for_variable(variable)
        },
        expired: false,
        value_since_s: None,
    }
}

fn listing() -> Reply {
    Reply::Listing {
        places: vec![
            place("w0rk0000", "work", true),
            place("sh4red00", "shared", false),
            place("0ther000", "other", false),
        ],
        secrets: vec![
            secret("k0000002", "w0rk0000", "ZETA_KEY", "zeta"),
            secret("k0000001", "w0rk0000", "CF_TOKEN", "cloudflare"),
            secret("k0000003", "sh4red00", "GH_TOKEN", "github"),
            secret("k0000004", "0ther000", "CF_OTHER", "cloudflare"),
        ],
    }
}

/// Past the password, with that listing.
fn app() -> App {
    let mut app = App::new("/work".into(), false, true);
    let effects = typing(&mut app, "pw");
    assert_eq!(calls(&effects), [What::Prove]);
    let effects = app.on_reply(What::Prove, Reply::Done(true));
    assert_eq!(calls(&effects), [What::List, What::Status]);
    app.on_reply(What::List, listing());
    app
}

fn typing(app: &mut App, text: &str) -> Vec<Effect> {
    for c in text.chars() {
        app.on_key(&Key::Char(c), now());
    }
    app.on_key(&Key::Enter, now())
}

fn press(app: &mut App, keys: &[Key]) -> Vec<Effect> {
    let mut effects = Vec::new();
    for key in keys {
        effects = app.on_key(key, now());
    }
    effects
}

fn calls(effects: &[Effect]) -> Vec<What> {
    effects
        .iter()
        .map(|effect| match effect {
            Effect::Call(_, what) => what.clone(),
            other => panic!("{other:?}"),
        })
        .collect()
}

fn refused(detail: &str) -> Reply {
    Reply::Refused {
        code: "failed".to_owned(),
        detail: detail.to_owned(),
    }
}

fn shown(app: &App) -> Vec<&str> {
    app.shown().map(|one| one.id.as_str()).collect()
}

fn said(app: &App) -> &str {
    app.notice.as_ref().map_or("", |notice| &notice.text)
}

#[test]
fn a_wrong_password_is_asked_again() {
    let mut app = App::new("/work".into(), false, true);
    assert!(app.on_key(&Key::Enter, now()).is_empty());
    typing(&mut app, "nope");
    // Until the answer comes another Enter sends nothing.
    assert!(typing(&mut app, "again").is_empty());
    app.on_reply(What::Prove, Reply::Done(false));
    assert!(!app.is_in());
    assert_eq!(said(&app), "Wrong password.");
    let Screen::Password(entry) = &app.screen else {
        panic!("not the password");
    };
    assert!(!entry.creates && entry.input.text().is_empty());
}

#[test]
fn a_new_safe_takes_its_password_twice_and_opens() {
    let mut app = App::new("/work".into(), false, false);
    assert!(typing(&mut app, "one").is_empty());
    assert!(typing(&mut app, "two").is_empty());
    assert!(said(&app).starts_with("The two were not equal"));
    typing(&mut app, "one");
    assert_eq!(calls(&typing(&mut app, "one")), [What::Create]);
    let effects = app.on_reply(What::Create, Reply::Done(true));
    match &effects[..] {
        [Effect::Call(call, What::Prove)] => assert!(
            matches!(call.as_ref(), Call::Prove { password, .. } if password.as_str() == "one")
        ),
        other => panic!("{other:?}"),
    }
    // The safe exists by now: its password is not chosen again.
    app.on_reply(What::Prove, Reply::Done(false));
    assert!(matches!(&app.screen, Screen::Password(entry) if !entry.creates));
}

#[test]
fn a_safe_that_could_not_be_made_is_tried_again() {
    let mut app = App::new("/work".into(), false, false);
    typing(&mut app, "one");
    typing(&mut app, "one");
    assert!(
        app.on_reply(What::Create, refused("no space left"))
            .is_empty()
    );
    assert_eq!(said(&app), "no space left");
    assert!(matches!(&app.screen, Screen::Password(entry) if entry.creates));
}

#[test]
fn this_project_and_the_shared_ones_come_first_and_p_shows_the_rest() {
    let mut app = app();
    assert_eq!(shown(&app), ["k0000001", "k0000002", "k0000003"]);
    press(&mut app, &[Key::Down, Key::Down, Key::Down, Key::Down]);
    assert_eq!(app.chosen, 2);
    press(&mut app, &[Key::Char('p')]);
    assert_eq!(app.chosen, 0);
    assert_eq!(shown(&app).len(), 4);
    press(&mut app, &[Key::End, Key::Up]);
    assert_eq!(app.chosen_secret().unwrap().id, id("k0000003"));
}

#[test]
fn a_search_looks_in_every_project() {
    let mut app = app();
    press(&mut app, &[Key::Char('/')]);
    typing(&mut app, "Cloudflare");
    assert!(matches!(app.screen, Screen::List));
    assert_eq!(shown(&app), ["k0000001", "k0000004"]);
    press(&mut app, &[Key::Escape]);
    assert_eq!(shown(&app).len(), 3);
    press(&mut app, &[Key::Char('/')]);
    typing(&mut app, "cloudflare other");
    assert_eq!(shown(&app), ["k0000004"]);
    press(&mut app, &[Key::Char('/'), Key::Char('x')]);
    assert!(app.chosen_secret().is_none());
    // On nothing, no key does anything.
    press(&mut app, &[Key::Enter]);
    assert!(press(&mut app, &[Key::Char('d')]).is_empty());
}

#[test]
fn each_key_does_what_it_says_to_the_chosen_one() {
    let mut app = app();
    let effects = press(&mut app, &[Key::Down, Key::Char('d')]);
    match &effects[..] {
        [Effect::Call(call, What::Remove)] => assert!(
            matches!(call.as_ref(), Call::Remove { id: one } if *one == id("k0000002")),
            "{call:?}"
        ),
        other => panic!("{other:?}"),
    }
    let effects = press(&mut app, &[Key::Char('v')]);
    match &effects[..] {
        [Effect::Call(call, What::Edit)] => assert!(
            matches!(call.as_ref(), Call::Edit { new_value: true, changes, .. }
                if *changes == crate::secret::Changes::default()),
            "{call:?}"
        ),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        press(&mut app, &[Key::Char('l')])[..],
        [Effect::Lock]
    ));
    assert!(matches!(
        press(&mut app, &[Key::Char('q')])[..],
        [Effect::Quit]
    ));
}

#[test]
fn a_stored_secret_shows_its_reference() {
    let mut app = app();
    press(&mut app, &[Key::Char('a')]);
    let Screen::Form(form) = &mut app.screen else {
        panic!("not the form");
    };
    assert_eq!(form.places[0].0, "work");
    let keys = [Key::Char('K'), Key::Tab, Key::Char('v'), Key::Ctrl('s')];
    let effects = press(&mut app, &keys);
    assert_eq!(calls(&effects), [What::Add("K".to_owned())]);

    // What the agent refuses leaves the form as it was typed.
    app.on_reply(What::Add("K".to_owned()), refused("no such folder"));
    assert!(matches!(&app.screen, Screen::Form(form)
        if form.error.as_deref() == Some("no such folder")));
    let stored = Reply::Stored(vec![(id("n3w00000"), true)]);
    let effects = app.on_reply(What::Add("K".to_owned()), stored);
    assert_eq!(calls(&effects), [What::List, What::Status]);
    assert_eq!(said(&app), "Stored. Its reference: [azukari:K:n3w00000]");
    // The cursor goes to it.
    let Reply::Listing {
        places,
        mut secrets,
    } = listing()
    else {
        panic!("not a listing");
    };
    secrets.push(secret("n3w00000", "w0rk0000", "K", ""));
    app.on_reply(What::List, Reply::Listing { places, secrets });
    assert_eq!(app.chosen_secret().unwrap().id, id("n3w00000"));
}

/// The place it is in comes first, and is not offered twice.
#[test]
fn a_change_starts_where_the_secret_is() {
    let mut app = app();
    let names = |app: &App| match &app.screen {
        Screen::Form(form) => form
            .places
            .iter()
            .map(|(name, home)| (name.clone(), home.is_none()))
            .collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    let shared = "shared: every project".to_owned();
    press(&mut app, &[Key::Char('e')]);
    let expected = [("work".to_owned(), true), (shared, false)];
    assert_eq!(names(&app), expected);
    press(&mut app, &[Key::Escape, Key::End, Key::Enter]);
    let expected = [("shared".to_owned(), true), ("work".to_owned(), false)];
    assert_eq!(names(&app), expected);
}

fn ask(n: u64) -> ToSeat {
    ToSeat::Ask {
        n,
        seconds: 120,
        question: Asking::Change(Change {
            session: Process { pid: 1, started: 1 },
            program: "zsh".to_owned(),
            title: "Remove?".to_owned(),
            lines: Vec::new(),
            action: "Remove".to_owned(),
            removes: None,
            edits: None,
        }),
    }
}

#[test]
fn a_question_covers_the_form_and_gives_it_back() {
    let mut app = app();
    press(&mut app, &[Key::Char('a'), Key::Char('K')]);
    let start = Instant::now();
    app.on_message(ask(7), start);
    // The `y` goes to the question and not into the form.
    let later = start + Duration::from_secs(2);
    let effects = app.on_key(&Key::Char('y'), later);
    assert!(matches!(
        effects[..],
        [Effect::Answer(7, SeatAnswer::Change(true))]
    ));
    assert!(app.asked.is_none());
    let Screen::Form(form) = &app.screen else {
        panic!("the form is gone");
    };
    assert_eq!(form.inputs[0].1.text(), "K");
}

#[test]
fn a_question_nobody_answered_goes_away() {
    let mut app = app();
    app.on_message(ask(7), now());
    app.on_message(ToSeat::Over { n: 6 }, now());
    assert!(app.asked.is_some());
    app.on_message(ToSeat::Over { n: 7 }, now());
    assert!(app.asked.is_none());
    assert!(said(&app).starts_with("Nobody answered"));
}

#[test]
fn when_the_safe_closes_nothing_of_it_stays() {
    let mut app = app();
    press(&mut app, &[Key::Char('a'), Key::Tab, Key::Char('v')]);
    app.locked(true);
    assert!(!app.is_in());
    assert!(app.places.is_empty() && shown(&app).is_empty());
    assert_eq!(app.folder, std::path::Path::new("/work"));
}

#[test]
fn ctrl_c_leaves_from_everywhere() {
    let mut app = app();
    press(&mut app, &[Key::Char('a')]);
    app.on_message(ask(7), now());
    let effects = press(&mut app, &[Key::Ctrl('c')]);
    assert!(matches!(effects[..], [Effect::Quit]));
}
