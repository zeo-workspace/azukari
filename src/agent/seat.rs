//! Who may answer instead of a window: azukari's own terminal interface, and an application
//! for the commands it starts itself.
//!
//! A seat is a connection kept open: the agent writes one question per line and reads one
//! answer per line. When it ends, windows are used again.
//!
//! - `azukari tui` is a seat once the operator typed the safe's password into it. It also
//!   sends its own calls (list, add…) over the connection: it holds what is typed, so it
//!   cannot become readable again to introduce itself for each.
//! - `azukari attach` speaks for the application that started it, which gets the questions of
//!   its own session and never a password. It waits, unheard, until there is one: the
//!   password, in a window, lets it (`Broker::introduce`).

use super::peer::{Peer, Process, SeatKind};
use super::window::{Change, Decision, PasswordFor, Prompter, Question, Scope};
use super::wire::{self, Call, Lines, Reply};
use serde::{Deserialize, Serialize};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// Agent → seat.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToSeat {
    Ask {
        n: u64,
        /// How long an answer counts.
        seconds: u64,
        question: Asking,
    },
    /// Nobody waits for that answer any more.
    Over { n: u64 },
    /// The last thing an application hears when the operator did not let it ask. Without
    /// it the end means only that the agent ended, and another may be tried.
    Dismissed(bool),
    /// To a `Call` of the seat's own.
    Reply { n: u64, reply: Reply },
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Asking {
    Release(Question),
    Change(Change),
    Password(PasswordFor),
}

/// Seat → agent.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FromSeat {
    Answer {
        n: u64,
        answer: SeatAnswer,
    },
    /// Only from azukari's own interface, numbered by it.
    Call {
        n: u64,
        call: Call,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeatAnswer {
    /// The positions of the items released. None of them is a no.
    Release {
        items: Vec<usize>,
        /// Of a question about several folders, the positions of the ones released to. Without
        /// them the answer to such a question is a no.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folders: Option<Vec<usize>>,
        lasts: Scope,
    },
    Change(bool),
    /// `None`: cancelled.
    Password(Option<Zeroizing<String>>),
}

impl std::fmt::Debug for SeatAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Release {
                items,
                folders,
                lasts,
            } => write!(f, "Release({items:?}, {folders:?}, {lasts:?})"),
            Self::Change(yes) => write!(f, "Change({yes})"),
            Self::Password(text) => write!(f, "Password(given: {})", text.is_some()),
        }
    }
}

/// Whose questions a seat gets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hears {
    /// Not yet anybody's: the password was not given.
    Nobody,
    Own,
    All,
}

pub struct Seat {
    process: Process,
    session: Process,
    /// Its name, for the operator.
    program: String,
    kind: SeatKind,
    hears: Mutex<Hears>,
    stream: Mutex<UnixStream>,
    /// One question at a time, and its answers.
    answers: Mutex<Receiver<(u64, SeatAnswer)>>,
}

/// Why a seat did not answer.
enum Silence {
    /// It is gone: somebody else must be asked.
    Gone,
    /// Nobody answered in time: a no.
    Late,
}

/// The seats taken, and the windows for when none fits.
pub struct Seats<P> {
    windows: P,
    /// How long an answer is waited for.
    patience: Duration,
    taken: Mutex<Vec<Arc<Seat>>>,
    asked: AtomicU64,
}

impl<P> std::fmt::Debug for Seats<P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Seats").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Seat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Seat")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl<P> Seats<P> {
    pub fn new(windows: P, patience: Duration) -> Self {
        Self {
            windows,
            patience,
            taken: Mutex::default(),
            asked: AtomicU64::new(1),
        }
    }

    /// Keeps the connection until it ends or says something it should not. Each call of the
    /// seat's goes to `serve`, on a thread of its own: it may have to ask this very seat.
    pub fn sit(
        &self,
        lines: Lines<&UnixStream>,
        peer: &Peer,
        kind: SeatKind,
        serve: impl Fn(&Arc<Seat>, Call) -> Reply + Sync,
    ) -> std::io::Result<()> {
        let stream = lines.stream;
        stream.set_read_timeout(None)?;
        let (send, receive) = channel();
        let seat = Arc::new(Seat {
            process: peer.process,
            session: peer.session,
            program: peer.session_name.clone(),
            kind,
            hears: Mutex::new(Hears::Nobody),
            stream: Mutex::new(stream.try_clone()?),
            answers: Mutex::new(receive),
        });
        hold(&self.taken).push(Arc::clone(&seat));
        std::thread::scope(|scope| {
            let ended = seat.listen(lines, &send, |n, call| {
                let (seat, serve) = (&seat, &serve);
                scope.spawn(move || {
                    let reply = serve(seat, call);
                    let _ = seat.tell(&ToSeat::Reply { n, reply });
                });
            });
            // A question may be waiting for this seat's answer, and a call for that question.
            drop(send);
            hold(&self.taken).retain(|one| !Arc::ptr_eq(one, &seat));
            let _ = stream.shutdown(std::net::Shutdown::Both);
            ended
        })
    }

    /// The seat for this session: its own first, and the last one taken.
    fn seat_for(&self, session: Process, password: bool) -> Option<Arc<Seat>> {
        let taken = hold(&self.taken);
        let find = |fits: &dyn Fn(&Seat, Hears) -> bool| {
            taken
                .iter()
                .rev()
                // An application is never given a password to pass on.
                .filter(|seat| seat.kind == SeatKind::Interface || !password)
                .find(|seat| fits(seat, *hold(&seat.hears)))
                .cloned()
        };
        find(&|seat, hears| hears != Hears::Nobody && seat.session == session)
            .or_else(|| find(&|_, hears| hears == Hears::All))
    }

    /// `None`: no seat for it, so a window has to ask.
    fn try_seats(
        &self,
        session: Process,
        question: &Asking,
    ) -> Option<Result<SeatAnswer, Silence>> {
        let password = matches!(question, Asking::Password(_));
        while let Some(seat) = self.seat_for(session, password) {
            let n = self.asked.fetch_add(1, Ordering::Relaxed);
            match seat.ask(n, question, self.patience) {
                // Out of the list even if its own thread has not noticed yet.
                Err(Silence::Gone) => {
                    hold(&self.taken).retain(|one| !Arc::ptr_eq(one, &seat));
                }
                answer => return Some(answer),
            }
        }
        None
    }
}

impl Seat {
    /// An application the password was not given for yet.
    fn waits_for(&self, session: Process) -> bool {
        matches!(self.kind, SeatKind::Application { .. })
            && self.session == session
            && *hold(&self.hears) == Hears::Nobody
    }

    /// The operator typed the password into it, or for it.
    pub fn proved(&self, all: bool) {
        *hold(&self.hears) = if all { Hears::All } else { Hears::Own };
    }

    /// Takes each message until the connection ends. Only the process that took the seat is
    /// heard: a child may hold the same socket.
    fn listen(
        &self,
        mut lines: Lines<&UnixStream>,
        answers: &Sender<(u64, SeatAnswer)>,
        mut call: impl FnMut(u64, Call),
    ) -> std::io::Result<()> {
        loop {
            let (line, from) = match lines.receive() {
                Ok(received) => received,
                Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
                Err(error) => return Err(error),
            };
            let message = serde_json::from_slice(&line)
                .ok()
                .filter(|_| from == self.process.pid);
            match message {
                Some(FromSeat::Answer { n, answer }) => {
                    let _ = answers.send((n, answer));
                }
                Some(FromSeat::Call { n, call: one }) if self.kind == SeatKind::Interface => {
                    call(n, one);
                }
                _ => return Err(std::io::Error::other("the seat said something else")),
            }
        }
    }

    fn ask(&self, n: u64, question: &Asking, patience: Duration) -> Result<SeatAnswer, Silence> {
        self.tell(&ToSeat::Ask {
            n,
            seconds: patience.as_secs(),
            question: question.clone(),
        })?;
        let until = Instant::now() + patience;
        let answers = hold(&self.answers);
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match answers.recv_timeout(left) {
                Ok((to, answer)) if to == n => return Ok(answer),
                // To a question that is over.
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => {
                    self.tell(&ToSeat::Over { n })?;
                    return Err(Silence::Late);
                }
                Err(RecvTimeoutError::Disconnected) => return Err(Silence::Gone),
            }
        }
    }

    fn tell(&self, message: &ToSeat) -> Result<(), Silence> {
        wire::send_json(&hold(&self.stream), message).map_err(|_| Silence::Gone)
    }
}

const OTHER: &str = "the program that answers for azukari answered another question";

impl<P: Prompter> Prompter for Seats<P> {
    fn password(
        &self,
        session: Process,
        what: &PasswordFor,
    ) -> Result<Option<Zeroizing<String>>, String> {
        match self.try_seats(session, &Asking::Password(what.clone())) {
            None => self.windows.password(session, what),
            Some(Ok(SeatAnswer::Password(text))) => Ok(text.filter(|text| !text.is_empty())),
            Some(Err(_)) => Ok(None),
            Some(Ok(_)) => Err(OTHER.to_owned()),
        }
    }

    fn approve(&self, question: &Question) -> Result<Option<Decision>, String> {
        let session = question.session;
        // Such an application can only have attached since the folders were joined.
        let fits = question.folders.is_empty() || self.joins_folders(session);
        let answer = fits
            .then(|| self.try_seats(session, &Asking::Release(question.clone())))
            .flatten();
        match answer {
            None => self.windows.approve(question),
            Some(Ok(SeatAnswer::Release {
                items,
                folders,
                lasts,
            })) => Ok((!items.is_empty()).then_some(Decision {
                released: items,
                folders,
                scope: lasts,
            })),
            Some(Err(_)) => Ok(None),
            Some(Ok(_)) => Err(OTHER.to_owned()),
        }
    }

    fn confirm(&self, change: &Change) -> Result<bool, String> {
        match self.try_seats(change.session, &Asking::Change(change.clone())) {
            None => self.windows.confirm(change),
            Some(Ok(SeatAnswer::Change(yes))) => Ok(yes),
            Some(Err(_)) => Ok(false),
            Some(Ok(_)) => Err(OTHER.to_owned()),
        }
    }

    fn joins_folders(&self, session: Process) -> bool {
        let seat = self.seat_for(session, false).or_else(|| {
            // The first question lets it ask, and then goes to it.
            let taken = hold(&self.taken);
            taken
                .iter()
                .rev()
                .find(|seat| seat.waits_for(session))
                .cloned()
        });
        match seat.map(|seat| seat.kind) {
            Some(SeatKind::Application { folders }) => folders,
            Some(SeatKind::Interface) => true,
            None => self.windows.joins_folders(session),
        }
    }

    fn waiting(&self, session: Process) -> Option<String> {
        if self.seat_for(session, false).is_some() {
            return None;
        }
        let taken = hold(&self.taken);
        let seat = taken.iter().rev().find(|seat| seat.waits_for(session))?;
        Some(seat.program.clone())
    }

    fn admit(&self, session: Process) {
        let taken = hold(&self.taken);
        if let Some(seat) = taken.iter().rev().find(|seat| seat.waits_for(session)) {
            seat.proved(false);
        }
    }

    fn dismiss(&self, session: Process) {
        hold(&self.taken).retain(|seat| {
            let waits = seat.waits_for(session);
            if waits {
                let _ = seat.tell(&ToSeat::Dismissed(true));
                // Its own thread ends with the connection.
                let _ = hold(&seat.stream).shutdown(std::net::Shutdown::Both);
            }
            !waits
        });
    }
}

fn hold<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
#[path = "seat_tests.rs"]
mod tests;
