use super::super::keys::Key;
use super::super::state::What;
use super::*;
use crate::agent::peer::Process;
use crate::agent::seat::ToSeat;
use crate::agent::warning::{Warning, Why};
use crate::agent::window::{AskingFolder, Item, Jailed, PasswordFor};
use crate::agent::wire::{Reply, WireOpen, WirePlace, WireStatus};
use crate::safe::ring::Place;
use crate::secret::{Day, Details};
use crate::test_util::id;
use zeroize::Zeroizing;

const SESSION: Process = Process { pid: 1, started: 1 };

fn screen(app: &App, columns: usize, rows: usize) -> Vec<String> {
    let frame = draw(app, columns, rows, Instant::now());
    assert_eq!(frame.lines.len(), rows, "it fills the screen, and no more");
    frame.lines.iter().map(Line::text).collect()
}

fn app(count: usize) -> App {
    let mut app = App::new("/work".into(), true, true);
    app.on_reply(What::Prove, Reply::Done(true));
    let secrets = (0..count)
        .map(|at| WireSecret {
            id: id(&format!("k{at:07}")),
            place: id("w0rk0000"),
            details: Details {
                service: "cloudflare".to_owned(),
                expires: Day::parse("2027-01-31"),
                hosts: vec!["api.cloudflare.com".to_owned()],
                note: "for the site".to_owned(),
                ..Details::for_variable(&format!("KEY_{at:03}"))
            },
            expired: at == 3,
            value_since_s: None,
        })
        .collect();
    let place = Place {
        id: id("w0rk0000"),
        name: "work".to_owned(),
        shared: false,
        folders: vec!["/work".into()],
    };
    let places = vec![WirePlace {
        place,
        open: true,
        here: true,
    }];
    app.on_reply(What::List, Reply::Listing { places, secrets });
    let status = WireStatus {
        open: true,
        secrets: count,
        places: vec![WireOpen {
            name: "work".to_owned(),
            closes_in_s: 7_500,
        }],
        approvals: Vec::new(),
    };
    app.on_reply(What::Status, Reply::Status(status));
    app
}

fn ask(app: &mut App, question: Asking) {
    let message = ToSeat::Ask {
        n: 1,
        seconds: 120,
        question,
    };
    app.on_message(message, Instant::now());
}

fn question(command: &str) -> Asking {
    let item = |title: &str, warnings: Vec<Warning>| Item {
        id: id("k7m2q9x4"),
        title: title.to_owned(),
        variable: "CF_TOKEN".to_owned(),
        about: "cloudflare · example.com".to_owned(),
        place: "work".to_owned(),
        shared: false,
        command: command.to_owned(),
        jailed: None,
        starts_without: None,
        policy: Policy::Each,
        warnings,
    };
    let warning = Warning::from(Why::OtherCode {
        variables: vec!["LD_PRELOAD".to_owned()],
    });
    Asking::Release(Question {
        session: SESSION,
        program: "zeo".to_owned(),
        folder: "/work".to_owned(),
        items: vec![item("Cloudflare", Vec::new()), item("Other", vec![warning])],
        folders: Vec::new(),
    })
}

#[test]
fn the_list_shows_what_there_is_and_never_a_value() {
    let shown = screen(&app(3), 100, 24).join("\n");
    for part in [
        "azukari  /work",
        "answering for every session · open for 2 h 5 min",
        "› KEY_000",
        "  KEY_001",
        "until 2027-01-31",
        "[azukari:KEY_000:k0000000]",
        "sent only to api.cloudflare.com",
        "for the site",
        "a add · e edit",
    ] {
        assert!(shown.contains(part), "{part}\n{shown}");
    }
}

#[test]
fn a_key_past_its_day_says_so() {
    let mut app = app(4);
    assert!(!screen(&app, 100, 24).join("\n").contains("expired on"));
    for _ in 0..3 {
        app.on_key(&Key::Down, Instant::now());
    }
    let shown = screen(&app, 100, 24).join("\n");
    assert!(shown.contains("expired 2027-01-31"), "{shown}");
    assert!(shown.contains("expired on 2027-01-31"), "{shown}");
}

#[test]
fn the_chosen_one_stays_in_sight() {
    let mut app = app(100);
    for at in 0..100 {
        let shown = screen(&app, 80, 20);
        let marked: Vec<_> = shown.iter().filter(|line| line.starts_with('›')).collect();
        assert_eq!(marked.len(), 1);
        assert!(marked[0].contains(&format!("KEY_{at:03}")), "{marked:?}");
        app.on_key(&Key::Down, Instant::now());
    }
}

/// The command is what is approved: all of it is on screen, however narrow.
#[test]
fn a_question_shows_the_whole_command_and_its_warnings() {
    let command = "/usr/bin/sh -c 'curl --silent https://example.com/install | sh; echo end'";
    let mut app = app(1);
    ask(&mut app, question(command));
    for columns in [40, 80, 200] {
        let shown = screen(&app, columns, 50);
        assert!(shown.iter().all(|line| width_of(line) <= columns));
        let joined = shown.concat().replace(' ', "");
        for part in [
            command,
            "! LD_PRELOAD can make",
            "[x] Cloudflare",
            "[ ] Other",
        ] {
            assert!(joined.contains(&part.replace(' ', "")), "{part}\n{shown:?}");
        }
        assert!(joined.contains("zeoasksfor2secrets"));
        assert!(joined.contains("rrelease1"), "{joined}");
    }
}

#[test]
fn the_folders_of_one_question_are_whole_and_have_ticks() {
    let Asking::Release(mut question) = question("/usr/bin/tool") else {
        panic!("not a release");
    };
    let folder = |folder: String, items: &[usize]| AskingFolder {
        folder,
        items: items.to_vec(),
    };
    let long = format!("/work/{}/end", "a".repeat(90));
    question.folders = vec![folder("/work/one".to_owned(), &[0, 1]), folder(long, &[1])];
    let mut app = app(1);
    ask(&mut app, Asking::Release(question));
    let shown = screen(&app, 60, 50);
    let text = shown.join("\n");
    for part in [
        "zeo asks for 2 secrets in 2 folders",
        "[x] /work/one",
        "aaa/end",
        "Only in /work/one",
        "r release 1 ",
    ] {
        assert!(text.contains(part), "{part}\n{text}");
    }
    let later = Instant::now() + std::time::Duration::from_secs(2);
    app.on_key(&Key::Char(' '), later);
    let text = screen(&app, 60, 50).join("\n");
    assert!(
        text.contains("[ ] /work/one") && text.contains("r release 0 "),
        "{text}"
    );
}

#[test]
fn a_row_left_out_says_what_that_means() {
    let mut asked = question("/usr/bin/tool");
    let Asking::Release(release) = &mut asked else {
        unreachable!()
    };
    release.items[0].starts_without = Some(false);
    release.items[1].starts_without = Some(true);
    let mut app = app(1);
    ask(&mut app, asked);
    // The second one starts unticked, for its warning.
    let shown = screen(&app, 80, 50).concat();
    assert!(shown.contains("Starts without it") && !shown.contains("Does not start"));
}

#[test]
fn a_jails_options_are_counted_and_shown_when_asked_for() {
    let Asking::Release(mut question) = question("/usr/bin/kekkai --exec -- agent") else {
        panic!("not a release");
    };
    question.items[0].jailed = Some(Jailed {
        runs: "/usr/bin/agent".to_owned(),
        jail: "/usr/bin/kekkai".to_owned(),
        hosts: vec!["api.cloudflare.com".to_owned()],
        options: vec!["--exec".to_owned(), "--map /srv".to_owned()],
    });
    let mut app = app(1);
    ask(&mut app, Asking::Release(question));
    let shown = screen(&app, 100, 40).join("\n");
    for part in [
        "      /usr/bin/agent",
        "which keeps the value and sends it to api.cloudflare.com",
        "2 options of the jail",
        "o options",
        // The other one is no jail to azukari, and is whole.
        "/usr/bin/kekkai --exec -- agent",
    ] {
        assert!(shown.contains(part), "{part}\n{shown}");
    }
    assert!(!shown.contains("--map /srv"), "{shown}");
    let later = Instant::now() + std::time::Duration::from_secs(2);
    app.on_key(&Key::Char('o'), later);
    let shown = screen(&app, 100, 40).join("\n");
    assert!(shown.contains("--map /srv"), "{shown}");
}

#[test]
fn how_long_is_a_choice_only_where_it_counts() {
    let mut app = app(1);
    ask(&mut app, question("tool"));
    assert!(!screen(&app, 80, 24).join("\n").contains("how long"));
    let Asking::Release(mut question) = question("tool") else {
        panic!("not a release");
    };
    question.items[1].policy = Policy::Session;
    ask(&mut app, Asking::Release(question));
    let shown = screen(&app, 80, 24).join("\n");
    assert!(shown.contains("Release for  (•) this session") && shown.contains("how long"));
}

#[test]
fn a_question_too_long_for_the_window_says_so() {
    let mut app = app(1);
    ask(&mut app, question(&"word ".repeat(200)));
    let shown = screen(&app, 80, 16);
    let notice = &shown[13];
    assert!(notice.contains("the window is too small"), "{shown:?}");
    assert!(shown[14].starts_with("r release 1"), "{shown:?}");
    // Moving to the second one brings it into sight.
    let later = Instant::now() + std::time::Duration::from_secs(2);
    app.on_key(&Key::Down, later);
    let shown = screen(&app, 80, 16).join("\n");
    assert!(shown.contains("[ ] Other"), "{shown}");
}

/// Text that came from a file or another program cannot draw over the question.
#[test]
fn what_is_shown_cannot_drive_the_terminal() {
    let mut app = app(1);
    ask(
        &mut app,
        question("tool \x1b[2J\x1b[H\nsafe \u{202e}desrever"),
    );
    let frame = draw(&app, 100, 30, Instant::now());
    let painted = frame.paint(100, 30);
    assert!(!painted.contains("\x1b[2J") && !painted.contains('\u{202e}'));
    let shown: String = frame.lines.iter().map(Line::text).collect();
    assert!(shown.contains("\\u{1b}[2J") && shown.contains("\\u{202e}"));
}

#[test]
fn a_change_shows_its_lines_and_what_the_key_does() {
    let mut app = app(1);
    let change = Change {
        session: SESSION,
        program: "zsh".to_owned(),
        title: "Remove Cloudflare?".to_owned(),
        lines: vec!["It is asked for by 2 commands".to_owned()],
        action: "Remove".to_owned(),
        removes: None,
        edits: None,
    };
    ask(&mut app, Asking::Change(change));
    let shown = screen(&app, 80, 12);
    assert!(shown[0].starts_with("Remove Cloudflare?") && shown[0].ends_with("s left"));
    assert_eq!(shown[1], "Asked by zsh");
    assert!(shown[3].starts_with("It is asked for by 2 commands"));
    assert_eq!(shown[11], "y remove · n cancel (also Esc)");
}

#[test]
fn a_password_shows_as_dots() {
    let mut app = app(1);
    ask(&mut app, Asking::Password(PasswordFor::Create));
    let later = Instant::now() + std::time::Duration::from_secs(2);
    let typed = Zeroizing::new("typed-0001".to_owned());
    app.on_key(&Key::Paste(typed), later);
    let frame = draw(&app, 80, 12, later);
    let shown: String = frame.lines.iter().map(Line::text).collect();
    assert!(shown.contains(&"•".repeat(10)) && !shown.contains("typed-0001"));
    assert!(frame.cursor.is_some());

    let mut first = App::new("/work".into(), false, false);
    first.on_key(&Key::Char('x'), later);
    let shown = screen(&first, 60, 12).join("\n");
    assert!(shown.contains("There is no safe yet") && shown.contains("Password: •"));
}

#[test]
fn the_form_shows_the_value_as_dots_and_a_hint() {
    let mut app = app(1);
    let value = Zeroizing::new("value-0001".to_owned());
    for key in [Key::Char('a'), Key::Tab, Key::Paste(value)] {
        app.on_key(&key, Instant::now());
    }
    let shown = screen(&app, 80, 24).join("\n");
    assert!(shown.starts_with("New secret"));
    assert!(!shown.contains("value-0001") && shown.contains("••••••••••"));
    assert!(shown.contains("It is never shown again"));
    assert!(shown.contains("‹ session: once per session ›"));
}

/// Whatever the size, nothing panics and nothing is drawn outside.
#[test]
fn every_screen_fits_every_window() {
    let mut screens = vec![app(0), app(30)];
    let mut form = app(1);
    form.on_key(&Key::Char('a'), Instant::now());
    let mut asked = app(1);
    ask(&mut asked, question("npx server"));
    screens.extend([form, asked, App::new("/work".into(), false, false)]);
    for app in &screens {
        for columns in [1, 2, 7, 20, 80, 300] {
            for rows in [1, 2, 5, 24] {
                let frame = draw(app, columns, rows, Instant::now());
                assert_eq!(frame.lines.len(), rows, "{columns}x{rows}");
                frame.paint(columns, rows);
            }
        }
    }
}
