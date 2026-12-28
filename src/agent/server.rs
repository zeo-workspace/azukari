//! The agent's process: the socket, a thread per request, and one thread that asks.

use super::broker::{Answer, Broker, Request};
use super::calls::{not_understood, refused};
use super::grants::Now;
use super::peer::{OwnBinary, Peer, PeerError, SeatKind, identify, is_hidden};
use super::screen::ANSWER_TIME;
use super::seat::Seats;
use super::window::Prompter;
use super::wire::{self, Call, Hello, Lines, Reply, WireAnswer};
use crate::log::{Level, Logger};
use serde_json::json;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long requests that arrive together are gathered before the window opens. A
/// project starts its servers within this.
const GATHER: Duration = Duration::from_secs(1);
/// And until nothing more came for this long: an application with several projects open starts
/// theirs one after the other.
const QUIET: Duration = Duration::from_millis(500);
/// But no longer than this, or something that never stops asking would never be asked about.
const GATHER_AT_MOST: Duration = Duration::from_secs(4);
/// The same once more when the safe was closed until now. Zeo lists the secrets before it starts
/// an agent in a jail, which waits for the password as well, and asks for them 0.02 s after it.
const GATHER_AFTER_PASSWORD: Duration = Duration::from_millis(500);
/// For the greeting to arrive whole; nobody types it.
const GREETING_TIME: Duration = Duration::from_secs(5);
/// For the request after it: `add --stdin` may wait for the program that writes the value.
const REQUEST_TIME: Duration = Duration::from_mins(2);
/// Two hundred servers starting at once is a loop, not a project.
const MAX_WAITING: usize = 200;

pub(super) struct Waiting {
    pub request: Request,
    pub reply: Sender<Vec<Answer>>,
}

pub(super) struct Agent<P> {
    pub broker: Broker<Seats<P>>,
    own: OwnBinary,
    level: Level,
    pub queue: Mutex<Sender<Waiting>>,
    socket: PathBuf,
}

/// What was asked, what is answered, and who stays afterwards.
struct Served {
    op: &'static str,
    reply: Reply,
    seat: Option<(Peer, SeatKind)>,
}

impl Served {
    fn of(op: &'static str, reply: Reply) -> Self {
        Self {
            op,
            reply,
            seat: None,
        }
    }
}

/// Boot time: unlike the monotonic clock, it counts while the machine sleeps.
pub fn boot_time() -> Now {
    let time = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
    Duration::new(
        u64::try_from(time.tv_sec).unwrap_or(0),
        u32::try_from(time.tv_nsec).unwrap_or(0),
    )
}

/// Runs until `lock` ends it. The exit code: 0 also when an agent is already running.
pub fn run<P: Prompter + 'static>(
    socket: &Path,
    safe: PathBuf,
    prompter: P,
    level: Level,
    watch: impl FnOnce(Box<dyn Fn(&'static str) + Send + Sync>),
) -> u8 {
    let logger = Logger::stderr(level);
    let fail = |event: &str, error: &std::io::Error| {
        logger.log(Level::Error, event, json!({"detail": error.to_string()}));
        2
    };
    let own = match OwnBinary::read() {
        Ok(own) => own,
        Err(error) => return fail("agent_not_started", &error),
    };
    let (listener, _lock) = match listen(socket) {
        Ok(Some(ready)) => ready,
        Ok(None) => {
            logger.log(Level::Info, "agent_already_running", json!({}));
            return 0;
        }
        Err(error) => return fail("agent_not_started", &error),
    };
    // No child of the agent outlives it holding a value: they are given none. Its own
    // memory is what counts.
    let _ = rustix::process::setrlimit(
        rustix::process::Resource::Core,
        rustix::process::Rlimit {
            current: Some(0),
            maximum: Some(0),
        },
    );
    let (sender, receiver) = channel();
    let agent = Arc::new(Agent {
        broker: Broker::new(safe, Seats::new(prompter, ANSWER_TIME), boot_time),
        own,
        level,
        queue: Mutex::new(sender),
        socket: socket.to_owned(),
    });
    let asker = Arc::clone(&agent);
    std::thread::spawn(move || asker.ask_in_turn(&receiver));
    let closer = Arc::clone(&agent);
    watch(Box::new(move |why| {
        closer.broker.close();
        Logger::stderr(level).log(Level::Info, "safe_closed", json!({"why": why}));
    }));
    logger.log(
        Level::Info,
        "agent_started",
        json!({"version": env!("CARGO_PKG_VERSION")}),
    );
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let agent = Arc::clone(&agent);
                std::thread::spawn(move || agent.serve(&stream));
            }
            Err(error) => {
                logger.log(
                    Level::Warn,
                    "accept_failed",
                    json!({"detail": error.to_string()}),
                );
                // Out of descriptors, most likely: do not spin on it.
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    0
}

/// The listening socket, or `None` when another agent holds the lock. The lock, not the
/// socket file, says who is alive: a killed agent leaves its socket behind.
fn listen(socket: &Path) -> std::io::Result<Option<(UnixListener, std::fs::File)>> {
    let folder = socket
        .parent()
        .ok_or_else(|| std::io::Error::other("no folder for the socket"))?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(folder.join("agent.lock"))?;
    // An agent that is ending removes its socket first: wait for its lock, a moment.
    let mut tries = 0;
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) if tries < 40 && !socket.exists() => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(error)) => return Err(error),
        }
    }
    let _ = std::fs::remove_file(socket);
    let listener = UnixListener::bind(socket)?;
    rustix::net::sockopt::set_socket_passcred(&listener, true)?;
    Ok(Some((listener, lock)))
}

impl<P: Prompter> Agent<P> {
    /// Takes requests in turn, those of one session together.
    fn ask_in_turn(&self, incoming: &Receiver<Waiting>) {
        let mut waiting: Vec<Waiting> = Vec::new();
        loop {
            if waiting.is_empty() {
                match incoming.recv() {
                    Ok(first) => waiting.push(first),
                    Err(_) => return,
                }
            }
            gather(&mut waiting, incoming);
            let Some(first) = waiting.first().map(|one| one.request.clone()) else {
                continue;
            };
            let joins = self.broker.prompter.joins_folders(first.peer.session);
            let mut batch = take_alike(&mut waiting, &first, joins);
            let answers = self.broker.decide(requests(&batch), |just_opened| {
                if just_opened {
                    std::thread::sleep(GATHER_AFTER_PASSWORD);
                }
                waiting.extend(incoming.try_iter());
                let late = take_alike(&mut waiting, &first, joins);
                let requests = requests(&late);
                batch.extend(late);
                requests
            });
            for (one, answers) in batch.into_iter().zip(answers) {
                // A client that gave up is gone; the approval stays for its next try.
                let _ = one.reply.send(answers);
            }
        }
    }

    fn serve(&self, stream: &UnixStream) {
        let logger = Logger::stderr(self.level);
        let started = boot_time();
        let mut lines = Lines::new(stream);
        let Served { op, reply, seat } = match self.answer(&mut lines) {
            Ok(done) => done,
            Err(error) => {
                logger.log(
                    Level::Warn,
                    "request_failed",
                    json!({"detail": error.to_string()}),
                );
                return;
            }
        };
        self.log_request(op, &reply, started);
        if op == "lock" {
            let _ = std::fs::remove_file(&self.socket);
        }
        let _ = wire::send_json(stream, &reply);
        if op == "lock" {
            // Every value, the key and every approval end with the process.
            std::process::exit(0);
        }
        if let Some((peer, kind)) = seat {
            let ended = self.broker.prompter.sit(lines, &peer, kind, |seat, call| {
                self.serve_seat(seat, call, &peer)
            });
            let detail = ended.err().map(|error| error.to_string());
            logger.log(Level::Info, "seat_left", json!({"detail": detail}));
        }
    }

    pub(super) fn log_request(&self, op: &str, reply: &Reply, started: Now) {
        let outcome = match reply {
            Reply::Refused { code, .. } => code.clone(),
            Reply::Done(false) => "cancelled".to_owned(),
            Reply::Answers(answers) => summary(answers),
            Reply::Done(true)
            | Reply::Status(_)
            | Reply::Stored(_)
            | Reply::Listing { .. }
            | Reply::Was(_) => "ok".to_owned(),
        };
        let ms = boot_time().saturating_sub(started).as_millis();
        Logger::stderr(self.level).log(
            Level::Info,
            "request",
            json!({
                "op": op,
                "outcome": outcome,
                "ms": u64::try_from(ms).unwrap_or(u64::MAX),
            }),
        );
    }

    fn answer(&self, lines: &mut Lines<&UnixStream>) -> std::io::Result<Served> {
        let stream = lines.stream;
        rustix::net::sockopt::set_socket_passcred(stream, true)?;
        stream.set_read_timeout(Some(GREETING_TIME))?;
        stream.set_write_timeout(Some(GREETING_TIME))?;
        let (line, pid) = lines.receive()?;
        // Not the parser's words, here and below: they may quote what was sent.
        let Ok(hello) = serde_json::from_slice::<Hello>(&line) else {
            return Ok(Served::of("unknown", not_understood()));
        };
        // From anybody and of any version: it only takes away, and after an upgrade it is
        // how the new azukari ends the old agent.
        if hello.is_lock() {
            self.broker.close();
            return Ok(Served::of("lock", Reply::Done(true)));
        }
        if hello.v != wire::VERSION {
            let detail = "run azukari lock, then try again";
            return Ok(Served::of("hello", refused("other_version", detail)));
        }
        let peer = match identify(pid, &self.own) {
            Ok(peer) => peer,
            Err(error) => return Ok(Served::of("hello", unknown_peer(&error))),
        };
        let (seen, expected) = wire::handshake()?;
        wire::send(stream, &seen)?;
        let (go, again) = lines.receive()?;
        if go.as_slice() != expected || again != pid {
            return Ok(Served::of("hello", not_understood()));
        }
        stream.set_read_timeout(Some(REQUEST_TIME))?;
        let (line, again) = lines.receive()?;
        // Hidden before it sent this, so before any value is on its way.
        if again != pid || !is_hidden(peer.process) {
            return Ok(Served::of("hello", not_understood()));
        }
        let Ok(call) = serde_json::from_slice::<Call>(&line) else {
            return Ok(Served::of("unknown", not_understood()));
        };
        let op = call.name();
        let seat = peer
            .seat
            .filter(|_| matches!(call, Call::Attach))
            .map(|kind| (peer.clone(), kind));
        let reply = self.call(call, &peer);
        Ok(Served {
            op,
            seat: seat.filter(|_| matches!(reply, Reply::Done(true))),
            reply,
        })
    }
}

/// Adds what arrives with the first request.
fn gather(waiting: &mut Vec<Waiting>, incoming: &Receiver<Waiting>) {
    let mut spent = Duration::ZERO;
    loop {
        let before = waiting.len();
        std::thread::sleep(QUIET);
        waiting.extend(incoming.try_iter());
        spent += QUIET;
        let quiet = waiting.len() == before;
        if spent >= GATHER_AT_MOST || (quiet && spent >= GATHER) {
            return;
        }
    }
}

/// The ones of the same session as `first`, in order; without `joins`, of the same folder too.
fn take_alike(waiting: &mut Vec<Waiting>, first: &Request, joins: bool) -> Vec<Waiting> {
    waiting.truncate(MAX_WAITING);
    let (session, folder) = (first.peer.session, &first.peer.purpose.folder);
    waiting
        .extract_if(.., |one| {
            let peer = &one.request.peer;
            peer.session == session && (joins || peer.purpose.folder == *folder)
        })
        .collect()
}

fn requests(batch: &[Waiting]) -> Vec<Request> {
    batch.iter().map(|one| one.request.clone()).collect()
}

fn unknown_peer(error: &PeerError) -> Reply {
    match error {
        PeerError::NotAzukari => refused(
            "not_azukari",
            "the agent serves only the azukari it was started from; after an upgrade, run \
             azukari lock",
        ),
        PeerError::Traced => refused("traced", "azukari is being debugged"),
        PeerError::Gone(detail) => refused("unknown_peer", detail),
    }
}

/// Counts only: `status` tells which, and the log is a file.
fn summary(answers: &[WireAnswer]) -> String {
    let count = |wanted: fn(&WireAnswer) -> bool| answers.iter().filter(|a| wanted(a)).count();
    format!(
        "{} released, {} denied, {} absent of {}",
        count(|a| matches!(a, WireAnswer::Value(_))),
        count(|a| matches!(a, WireAnswer::Denied)),
        count(|a| matches!(a, WireAnswer::Absent)),
        answers.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::peer;

    #[test]
    fn one_window_per_session_or_per_folder_of_it() {
        let one = |session: i32, folder: &str| {
            let mut peer = peer(session, "server");
            peer.purpose.folder = folder.into();
            Waiting {
                request: Request {
                    peer,
                    references: Vec::new(),
                },
                reply: channel().0,
            }
        };
        let all = || vec![one(1, "/a"), one(2, "/a"), one(1, "/a"), one(1, "/b")];
        let mut waiting = all();
        let first = waiting[0].request.clone();
        assert_eq!(take_alike(&mut waiting, &first, true).len(), 3);
        assert_eq!(waiting.len(), 1);

        // For an application that shows only questions about one folder.
        let mut waiting = all();
        assert_eq!(take_alike(&mut waiting, &first, false).len(), 2);
        assert_eq!(waiting.len(), 2);
    }
}
