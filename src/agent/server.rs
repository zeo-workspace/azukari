//! The agent's process: the socket, a thread per request, and one thread that asks.

use super::broker::{Answer, Broker, Prompter, Request};
use super::grants::Now;
use super::peer::{OwnBinary, Peer, PeerError, identify, is_hidden};
use super::wire::{self, Call, Envelope, Reply, WireAnswer, WireApproval, WireStatus};
use crate::log::{Level, Logger};
use crate::reference::{self, Reference};
use crate::safe::Policy;
use serde_json::json;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use zeroize::Zeroizing;

/// How long requests that arrive together are gathered before the window opens. A
/// project starts its servers within this.
const GATHER: Duration = Duration::from_secs(1);
/// For a request to arrive whole; nobody types it.
const REQUEST_TIME: Duration = Duration::from_secs(5);
/// Two hundred servers starting at once is a loop, not a project.
const MAX_WAITING: usize = 200;

struct Waiting {
    request: Request,
    reply: Sender<Vec<Answer>>,
}

struct Agent<P> {
    broker: Broker<P>,
    own: OwnBinary,
    level: Level,
    queue: Mutex<Sender<Waiting>>,
    socket: PathBuf,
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
        broker: Broker::new(safe, prompter, boot_time),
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
                std::thread::spawn(move || agent.serve(stream));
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
    /// Takes requests in turn, those of one session and folder together.
    fn ask_in_turn(&self, incoming: &Receiver<Waiting>) {
        let mut waiting: Vec<Waiting> = Vec::new();
        loop {
            if waiting.is_empty() {
                match incoming.recv() {
                    Ok(first) => waiting.push(first),
                    Err(_) => return,
                }
            }
            std::thread::sleep(GATHER);
            waiting.extend(incoming.try_iter());
            let batch = take_batch(&mut waiting);
            let requests: Vec<Request> = batch.iter().map(|w| w.request.clone()).collect();
            let answers = self.broker.decide(&requests);
            for (one, answers) in batch.into_iter().zip(answers) {
                // A client that gave up is gone; the approval stays for its next try.
                let _ = one.reply.send(answers);
            }
        }
    }

    fn serve(&self, mut stream: UnixStream) {
        let logger = Logger::stderr(self.level);
        let started = boot_time();
        let (op, reply) = match self.answer(&mut stream) {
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
        let outcome = match &reply {
            Reply::Refused { code, .. } => code.clone(),
            Reply::Done(false) => "cancelled".to_owned(),
            Reply::Answers(answers) => summary(answers),
            Reply::Done(true) | Reply::Status(_) => "ok".to_owned(),
        };
        logger.log(
            Level::Info,
            "request",
            json!({
                "op": op,
                "outcome": outcome,
                "ms": u64::try_from(boot_time().saturating_sub(started).as_millis())
                    .unwrap_or(u64::MAX),
            }),
        );
        if op == "lock" {
            let _ = std::fs::remove_file(&self.socket);
        }
        let _ = wire::send_json(&mut stream, &reply);
        if op == "lock" {
            // Every value, the key and every approval end with the process.
            std::process::exit(0);
        }
    }

    fn answer(&self, stream: &mut UnixStream) -> std::io::Result<(&'static str, Reply)> {
        rustix::net::sockopt::set_socket_passcred(&*stream, true)?;
        stream.set_read_timeout(Some(REQUEST_TIME))?;
        stream.set_write_timeout(Some(REQUEST_TIME))?;
        let (line, pid) = wire::receive(stream)?;
        let envelope: Envelope = match serde_json::from_slice(&line) {
            Ok(envelope) => envelope,
            // Not the parser's words: they may quote what was sent.
            Err(_) => return Ok(("unknown", refused("bad_request", "not understood"))),
        };
        let op = envelope.call.name();
        // From anybody and of any version: it only takes away, and after an upgrade it is
        // how the new azukari ends the old agent.
        if matches!(envelope.call, Call::Lock) {
            self.broker.close();
            return Ok((op, Reply::Done(true)));
        }
        if envelope.v != wire::VERSION {
            return Ok((
                op,
                refused("other_version", "run azukari lock, then try again"),
            ));
        }
        let peer = match identify(pid, &self.own) {
            Ok(peer) => peer,
            Err(error) => return Ok((op, unknown_peer(&error))),
        };
        let (seen, expected) = wire::handshake()?;
        wire::send(stream, &seen)?;
        let (go, again) = wire::receive(stream)?;
        if go.as_slice() != expected || again != pid || !is_hidden(peer.process) {
            return Ok((op, refused("bad_request", "not understood")));
        }
        Ok((op, self.call(envelope.call, peer)))
    }

    fn call(&self, call: Call, peer: Peer) -> Reply {
        match call {
            Call::Release { refs } => match parse_all(&refs) {
                Some(references) => self.release(Request { peer, references }),
                None => refused("bad_request", "a reference is malformed"),
            },
            Call::Present { refs } => match parse_all(&refs) {
                Some(references) => Reply::Answers(
                    self.broker
                        .present(&references)
                        .into_iter()
                        .map(|found| match found {
                            Ok(true) => WireAnswer::Present,
                            Ok(false) => WireAnswer::Absent,
                            Err(answer) => answer.into(),
                        })
                        .collect(),
                ),
                None => refused("bad_request", "a reference is malformed"),
            },
            Call::Store {
                reference,
                value,
                policy,
                replace,
            } => {
                let value = value.map(Zeroizing::new);
                let known = reference::parse(&reference);
                let word = policy.as_deref().map(Policy::parse);
                let (Ok(reference), false) = (known, word == Some(None)) else {
                    return refused("bad_request", "a reference or a policy is malformed");
                };
                done(
                    self.broker
                        .store(&peer, &reference, value, word.flatten(), replace),
                )
            }
            Call::Create => done(self.broker.create()),
            Call::Open => done(self.broker.open()),
            // Answered before the caller is looked at.
            Call::Lock => refused("bad_request", "not understood"),
            Call::Status => {
                let status = self.broker.status();
                Reply::Status(WireStatus {
                    open: status.open,
                    secrets: status.secrets,
                    closes_in_s: status.closes_in.as_secs(),
                    approvals: status
                        .active
                        .into_iter()
                        .map(|one| WireApproval {
                            reference: one.reference.to_string(),
                            session: one.session_name,
                            folder: one.folder,
                            command: one.command,
                            left_s: one.left.as_secs(),
                        })
                        .collect(),
                })
            }
        }
    }

    fn release(&self, request: Request) -> Reply {
        let answers = if let Some(answers) = self.broker.known(&request) {
            answers
        } else {
            let (reply, receive) = channel();
            let sent = self
                .queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .send(Waiting { request, reply });
            match sent.ok().and_then(|()| receive.recv().ok()) {
                Some(answers) => answers,
                None => return refused("busy", "the agent is not asking"),
            }
        };
        Reply::Answers(answers.into_iter().map(Into::into).collect())
    }
}

/// The first request and every other of the same session and folder, in order.
fn take_batch(waiting: &mut Vec<Waiting>) -> Vec<Waiting> {
    waiting.truncate(MAX_WAITING);
    let Some(first) = waiting.first() else {
        return Vec::new();
    };
    let session = first.request.peer.session;
    let folder = first.request.peer.purpose.folder.clone();
    waiting
        .extract_if(.., |one| {
            one.request.peer.session == session && one.request.peer.purpose.folder == folder
        })
        .collect()
}

fn parse_all(refs: &[String]) -> Option<Vec<Reference>> {
    refs.iter()
        .map(|text| reference::parse(text).ok())
        .collect()
}

fn done(result: Result<bool, String>) -> Reply {
    match result {
        Ok(done) => Reply::Done(done),
        Err(detail) => refused("failed", &detail),
    }
}

fn refused(code: &str, detail: &str) -> Reply {
    Reply::Refused {
        code: code.to_owned(),
        detail: detail.to_owned(),
    }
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
    fn one_window_per_session_and_folder() {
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
        let mut waiting = vec![one(1, "/a"), one(2, "/a"), one(1, "/a"), one(1, "/b")];
        assert_eq!(take_batch(&mut waiting).len(), 2);
        assert_eq!(take_batch(&mut waiting).len(), 1);
        assert_eq!(waiting.len(), 1);
    }
}
