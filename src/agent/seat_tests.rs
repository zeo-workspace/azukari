use super::super::test_broker::here;
use super::*;
use crate::agent::window::{AskingFolder, Item};
use crate::secret::Policy;
use crate::test_util::id;

const PATIENCE: Duration = Duration::from_millis(400);
const WINDOW: &str = "a window";

/// What asks when no seat does.
struct Windows;

impl Prompter for Windows {
    fn password(&self, _: Process, _: &PasswordFor) -> Result<Option<Zeroizing<String>>, String> {
        Err(WINDOW.to_owned())
    }

    fn approve(&self, _: &Question) -> Result<Option<Decision>, String> {
        Err(WINDOW.to_owned())
    }

    fn confirm(&self, _: &Change) -> Result<bool, String> {
        Err(WINDOW.to_owned())
    }
}

/// Runs `test` with the other end of a seat. The password was given already: an interface
/// answers for all sessions if `all`, and an application for its own.
fn seated(kind: SeatKind, all: bool, test: impl FnOnce(&Seats<Windows>, &mut Client)) {
    let seats = Seats::new(Windows, PATIENCE);
    let (agent, stream) = UnixStream::pair().unwrap();
    for end in [&agent, &stream] {
        rustix::net::sockopt::set_socket_passcred(end, true).unwrap();
    }
    std::thread::scope(|scope| {
        let seats = &seats;
        scope.spawn(move || {
            let _ = seats.sit(
                Lines::new(&agent),
                &here("azukari"),
                kind,
                |seat, call| match call {
                    Call::Prove { all, .. } => {
                        seat.proved(all);
                        Reply::Done(true)
                    }
                    // As a call that has to ask this very seat.
                    Call::Remove { .. } => {
                        Reply::Done(seats.confirm(&change(seat.session)) == Ok(true))
                    }
                    _ => Reply::Done(false),
                },
            );
        });
        let mut client = Client(Lines::new(stream));
        if kind == SeatKind::Interface {
            // Whoever has not given the password hears nothing.
            assert_eq!(seats.confirm(&change(own())), Err(WINDOW.to_owned()));
            let password = Zeroizing::new("x".to_owned());
            client.say(&FromSeat::Call {
                n: 1,
                call: Call::Prove { password, all },
            });
            assert!(matches!(client.hear(), ToSeat::Reply { n: 1, .. }));
        } else {
            while hold(&seats.taken).is_empty() {
                std::thread::yield_now();
            }
            assert_eq!(seats.confirm(&change(own())), Err(WINDOW.to_owned()));
            assert_eq!(seats.waiting(another()), None);
            assert_eq!(seats.waiting(own()), Some(here("x").session_name));
            seats.admit(another());
            assert!(seats.waiting(own()).is_some(), "not by another session");
            seats.admit(own());
            assert_eq!(seats.waiting(own()), None);
        }
        test(seats, &mut client);
        let _ = client.0.stream.shutdown(std::net::Shutdown::Both);
    });
}

struct Client(Lines<UnixStream>);

impl Client {
    fn say(&mut self, message: &FromSeat) {
        wire::send_json(&self.0.stream, message).unwrap();
    }

    fn hear(&mut self) -> ToSeat {
        serde_json::from_slice(&self.0.receive().unwrap().0).unwrap()
    }

    /// Waits for a question and answers it.
    fn answer(&mut self, answer: SeatAnswer) -> Asking {
        let ToSeat::Ask { n, question, .. } = self.hear() else {
            panic!("not a question");
        };
        self.say(&FromSeat::Answer { n, answer });
        question
    }
}

fn own() -> Process {
    here("x").session
}

fn another() -> Process {
    Process { pid: 1, started: 1 }
}

fn change(session: Process) -> Change {
    Change {
        session,
        program: "zsh".to_owned(),
        title: "Remove Cloudflare token?".to_owned(),
        lines: Vec::new(),
        action: "Remove".to_owned(),
        removes: None,
        edits: None,
    }
}

fn question(session: Process) -> Question {
    let item = Item {
        id: id("k7m2q9x4"),
        title: "Cloudflare".to_owned(),
        variable: "CF_TOKEN".to_owned(),
        about: String::new(),
        place: "work".to_owned(),
        shared: false,
        command: "npx server".to_owned(),
        jailed: None,
        starts_without: None,
        policy: Policy::Session,
        warnings: Vec::new(),
    };
    Question {
        session,
        program: "zsh".to_owned(),
        folder: "/work".to_owned(),
        items: vec![item],
        folders: Vec::new(),
    }
}

const RELEASE: SeatAnswer = SeatAnswer::Release {
    items: Vec::new(),
    folders: None,
    lasts: Scope::Session,
};

#[test]
fn an_interface_answers_for_its_own_session() {
    seated(SeatKind::Interface, false, |seats, client| {
        std::thread::scope(|scope| {
            let asking = scope.spawn(|| seats.approve(&question(own())));
            let shown = client.answer(SeatAnswer::Release {
                items: vec![0],
                folders: None,
                lasts: Scope::Hour,
            });
            assert_eq!(shown, Asking::Release(question(own())));
            let expected = Decision {
                released: vec![0],
                folders: None,
                scope: Scope::Hour,
            };
            assert_eq!(asking.join().unwrap(), Ok(Some(expected)));

            // No item is a no.
            let asking = scope.spawn(|| seats.approve(&question(own())));
            client.answer(RELEASE);
            assert_eq!(asking.join().unwrap(), Ok(None));

            let asking = scope.spawn(|| seats.password(own(), &PasswordFor::Create));
            let typed = Some(Zeroizing::new("typed".to_owned()));
            client.answer(SeatAnswer::Password(typed.clone()));
            assert_eq!(asking.join().unwrap(), Ok(typed));
        });
        // Another session's go to a window.
        let window = Err(WINDOW.to_owned());
        assert_eq!(seats.approve(&question(another())), window);
    });
}

#[test]
fn an_interface_that_answers_all_hears_every_session() {
    seated(SeatKind::Interface, true, |seats, client| {
        std::thread::scope(|scope| {
            let asking = scope.spawn(|| seats.confirm(&change(another())));
            client.answer(SeatAnswer::Change(true));
            assert_eq!(asking.join().unwrap(), Ok(true));
        });
    });
}

/// Zeo 0.68.0 shows the first folder and all the rows: it gets each folder's question alone, and
/// one that was joined before it attached goes to a window.
#[test]
fn a_question_about_folders_goes_to_who_can_show_them() {
    let folders = ["/a", "/b"].map(|folder| AskingFolder {
        folder: folder.to_owned(),
        items: vec![0],
    });
    let question = Question {
        folders: folders.into(),
        ..question(own())
    };
    seated(
        SeatKind::Application { folders: false },
        false,
        |seats, _| {
            assert!(!seats.joins_folders(own()));
            assert!(seats.joins_folders(another()), "a window can");
            assert_eq!(seats.approve(&question), Err(WINDOW.to_owned()));
        },
    );
    seated(
        SeatKind::Application { folders: true },
        false,
        |seats, client| {
            assert!(seats.joins_folders(own()));
            std::thread::scope(|scope| {
                let asking = scope.spawn(|| seats.approve(&question));
                client.answer(SeatAnswer::Release {
                    items: vec![0],
                    folders: Some(vec![1]),
                    lasts: Scope::Once,
                });
                let decision = asking.join().unwrap().unwrap().unwrap();
                assert_eq!(decision.folders, Some(vec![1]));
            });
        },
    );
}

#[test]
fn an_application_never_gets_the_password() {
    seated(
        SeatKind::Application { folders: true },
        false,
        |seats, client| {
            let window = Err(WINDOW.to_owned());
            assert_eq!(seats.password(own(), &PasswordFor::Create), window);
            assert_eq!(
                seats.confirm(&change(another())),
                Err(WINDOW.to_owned()),
                "nor another session's questions"
            );
            std::thread::scope(|scope| {
                let asking = scope.spawn(|| seats.confirm(&change(own())));
                client.answer(SeatAnswer::Change(true));
                assert_eq!(asking.join().unwrap(), Ok(true));
            });
        },
    );
}

#[test]
fn an_application_said_no_to_is_told_by_the_end() {
    let seats = Seats::new(Windows, PATIENCE);
    let (agent, stream) = UnixStream::pair().unwrap();
    std::thread::scope(|scope| {
        let seats = &seats;
        let kind = SeatKind::Application { folders: true };
        let peer = here("azukari attach");
        let ended = scope
            .spawn(move || seats.sit(Lines::new(&agent), &peer, kind, |_, _| Reply::Done(false)));
        while seats.waiting(own()).is_none() {
            std::thread::yield_now();
        }
        seats.dismiss(another());
        assert!(seats.waiting(own()).is_some());
        seats.dismiss(own());
        assert_eq!(seats.waiting(own()), None);
        let mut rest = Vec::new();
        std::io::Read::read_to_end(&mut &stream, &mut rest).unwrap();
        assert_eq!(rest, b"{\"dismissed\":true}\n");
        assert!(ended.join().unwrap().is_ok());
    });
}

#[test]
fn an_application_that_calls_loses_its_seat() {
    seated(
        SeatKind::Application { folders: true },
        false,
        |seats, client| {
            let call = Call::List { if_open: false };
            client.say(&FromSeat::Call { n: 1, call });
            assert!(client.0.receive().is_err());
            assert_eq!(seats.confirm(&change(own())), Err(WINDOW.to_owned()));
        },
    );
}

#[test]
fn a_call_can_ask_the_seat_it_came_from() {
    seated(SeatKind::Interface, false, |_, client| {
        let call = Call::Remove { id: id("k7m2q9x4") };
        client.say(&FromSeat::Call { n: 2, call });
        client.answer(SeatAnswer::Change(true));
        let reply = client.hear();
        assert!(
            matches!(
                reply,
                ToSeat::Reply {
                    n: 2,
                    reply: Reply::Done(true)
                }
            ),
            "{reply:?}"
        );
    });
}

#[test]
fn no_answer_in_time_is_a_no_and_a_late_one_is_for_nobody() {
    seated(SeatKind::Interface, false, |seats, client| {
        assert_eq!(seats.confirm(&change(own())), Ok(false));
        let ToSeat::Ask { n: old, .. } = client.hear() else {
            panic!("not a question");
        };
        assert!(matches!(client.hear(), ToSeat::Over { n } if n == old));
        let answer = SeatAnswer::Change(true);
        client.say(&FromSeat::Answer { n: old, answer });
        std::thread::scope(|scope| {
            let asking = scope.spawn(|| seats.confirm(&change(own())));
            client.answer(SeatAnswer::Change(false));
            assert_eq!(asking.join().unwrap(), Ok(false));
        });
    });
}

#[test]
fn when_the_seat_goes_a_window_takes_over() {
    seated(SeatKind::Interface, false, |seats, client| {
        std::thread::scope(|scope| {
            let asking = scope.spawn(|| seats.confirm(&change(own())));
            client.hear();
            client.0.stream.shutdown(std::net::Shutdown::Both).unwrap();
            assert_eq!(asking.join().unwrap(), Err(WINDOW.to_owned()));
        });
    });
}

#[test]
fn an_answer_to_another_kind_of_question_is_no_answer() {
    seated(SeatKind::Interface, false, |seats, client| {
        std::thread::scope(|scope| {
            let asking = scope.spawn(|| seats.approve(&question(own())));
            client.answer(SeatAnswer::Change(true));
            assert_eq!(asking.join().unwrap(), Err(OTHER.to_owned()));
        });
    });
}

#[test]
fn nothing_typed_shows_in_a_debug_line() {
    let answer = SeatAnswer::Password(Some(Zeroizing::new("typed-0001".to_owned())));
    let message = format!("{:?}", FromSeat::Answer { n: 1, answer });
    assert!(!message.contains("typed-0001"), "{message}");
    let password = Zeroizing::new("typed-0001".to_owned());
    let call = Call::Prove {
        password,
        all: false,
    };
    let message = format!("{:?}", FromSeat::Call { n: 1, call });
    assert!(!message.contains("typed-0001"), "{message}");
}
