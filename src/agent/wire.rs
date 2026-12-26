//! What crosses the socket: one JSON line at a time, each side in turn.
//!
//! ```text
//! azukari → agent   {"v":2}
//! agent → azukari   seen WORD      it has read who is asking from /proc
//! azukari → agent   go WORD        it is no longer readable by other processes
//! azukari → agent   {"op":"release","refs":["[azukari:…]"]}
//! agent → azukari   {"answers":[…]}
//! ```
//!
//! The first three are there because azukari must be readable to be identified and must not
//! be once a value or a password is in its memory. The word is new each time: a process
//! could otherwise send everything beforehand, become azukari, and leave the answer to a
//! child. `azukari tui` and `azukari attach` keep the connection (`seat.rs`).
//!
//! Every message is read with its sender's credentials, which the kernel fills in. Those
//! of the connection are not enough: they name who connected, and a connected socket can
//! be handed to another process.

use crate::agent::broker::Answer;
use crate::reference::Id;
use crate::safe::ring::Place;
use crate::secret::{Changes, Details, Home};
use crate::store::SecretValue;
use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, recvmsg};
use serde::{Deserialize, Serialize};
use std::io::{Error, ErrorKind, IoSliceMut, Result, Write};
use std::mem::MaybeUninit;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use zeroize::Zeroizing;

pub const VERSION: u32 = 2;
const SEEN: &[u8] = b"seen ";
const GO: &[u8] = b"go ";
/// Of a request or a reply. A value larger than this fits no environment either.
const MAX_LINE: usize = 1024 * 1024;
const CHUNK: usize = 4096;

/// The first line. Azukari 0.3 put the whole request here.
#[derive(Debug, Serialize, Deserialize)]
pub struct Hello {
    pub v: u32,
    /// `lock` needs nothing else, whatever the version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op: Option<String>,
}

impl Hello {
    pub fn new(lock: bool) -> Self {
        Self {
            v: VERSION,
            op: lock.then(|| "lock".to_owned()),
        }
    }

    pub fn is_lock(&self) -> bool {
        self.op.as_deref() == Some("lock")
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Call {
    /// The values, asking the operator when needed.
    Release {
        refs: Vec<String>,
    },
    /// Whether they exist; never asks.
    Present {
        refs: Vec<String>,
    },
    Add {
        secrets: Vec<WireNew>,
    },
    Edit {
        id: Id,
        changes: Changes,
        home: Option<Home>,
        new_value: bool,
    },
    Remove {
        id: Id,
    },
    List {
        /// Do not ask for the password: a closed safe is an answer too.
        if_open: bool,
    },
    /// Which secrets had these `secret://` references.
    Was {
        old: Vec<String>,
        /// Where the ones not found are about to be stored.
        homes: Vec<Home>,
    },
    /// `password: None` asks for it.
    Create {
        password: Option<Zeroizing<String>>,
        /// Whose compartment to make with it: later that takes the password again.
        homes: Vec<Home>,
    },
    Open,
    /// Keeps this connection, to answer questions instead of a window (`seat.rs`).
    Attach,
    /// From azukari's own interface: the password, after which it gets questions; with
    /// `all`, those of every session.
    Prove {
        password: Zeroizing<String>,
        all: bool,
    },
    Status,
}

impl std::fmt::Debug for Call {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl Call {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Release { .. } => "release",
            Self::Present { .. } => "present",
            Self::Add { .. } => "add",
            Self::Edit { .. } => "edit",
            Self::Remove { .. } => "remove",
            Self::List { .. } => "list",
            Self::Was { .. } => "was",
            Self::Create { .. } => "create",
            Self::Open => "open",
            Self::Attach => "attach",
            Self::Prove { .. } => "prove",
            Self::Status => "status",
        }
    }
}

/// A secret to store. `value: None` asks the operator for it.
#[derive(Serialize, Deserialize)]
pub struct WireNew {
    pub home: Home,
    pub details: Details,
    pub value: Option<Zeroizing<String>>,
}

impl std::fmt::Debug for WireNew {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WireNew({} in {:?})", self.details.variable, self.home)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Answers(Vec<WireAnswer>),
    /// `false`: the operator cancelled.
    Done(bool),
    /// The ID of each, and whether it is new.
    Stored(Vec<(Id, bool)>),
    Listing {
        places: Vec<WirePlace>,
        secrets: Vec<WireSecret>,
    },
    /// The ID and the variable of each.
    Was(Vec<Option<(Id, String)>>),
    Status(WireStatus),
    Refused {
        code: String,
        detail: String,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireAnswer {
    Value(String),
    Present,
    Absent,
    Many(usize),
    Denied,
    Closed,
    Failed(String),
}

/// A compartment, as the caller sees it.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct WirePlace {
    #[serde(flatten)]
    pub place: Place,
    pub open: bool,
    /// The project the caller is in.
    pub here: bool,
}

/// A secret without its value.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct WireSecret {
    pub id: Id,
    /// The compartment's ID.
    pub place: Id,
    #[serde(flatten)]
    pub details: Details,
    /// Its last day is over, by the clock that decides whether it is given out.
    pub expired: bool,
    /// When the value it has now was stored, in Unix time: whoever took it before that has
    /// another one.
    pub value_since_s: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct WireStatus {
    pub open: bool,
    pub secrets: usize,
    pub places: Vec<WireOpen>,
    pub approvals: Vec<WireApproval>,
}

/// A compartment that is open now.
#[derive(Debug, Serialize, Deserialize)]
pub struct WireOpen {
    pub name: String,
    pub closes_in_s: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct WireApproval {
    pub id: Id,
    pub name: String,
    pub session: String,
    pub folder: String,
    pub command: String,
    pub left_s: u64,
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Answers(answers) => f.debug_tuple("Answers").field(answers).finish(),
            Self::Done(done) => f.debug_tuple("Done").field(done).finish(),
            Self::Stored(stored) => f.debug_tuple("Stored").field(stored).finish(),
            Self::Listing { secrets, .. } => write!(f, "Listing({} secrets)", secrets.len()),
            Self::Was(known) => f.debug_tuple("Was").field(known).finish(),
            Self::Status(status) => f.debug_tuple("Status").field(status).finish(),
            Self::Refused { code, detail } => write!(f, "Refused({code}: {detail})"),
        }
    }
}

impl std::fmt::Debug for WireAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Value(_) => "Value(<redacted>)",
            Self::Present => "Present",
            Self::Absent => "Absent",
            Self::Many(_) => "Many",
            Self::Denied => "Denied",
            Self::Closed => "Closed",
            Self::Failed(_) => "Failed",
        })
    }
}

impl From<Answer> for WireAnswer {
    fn from(answer: Answer) -> Self {
        match answer {
            Answer::Value(value) => match std::str::from_utf8(&value) {
                Ok(text) => Self::Value(text.to_owned()),
                Err(_) => Self::Failed("the value is not text".to_owned()),
            },
            Answer::Absent => Self::Absent,
            Answer::Many(count) => Self::Many(count),
            Answer::Denied => Self::Denied,
            Answer::Closed => Self::Closed,
            Answer::Failed(detail) => Self::Failed(detail),
        }
    }
}

impl WireAnswer {
    /// The answer to a release. `Present` answers another question.
    pub fn into_answer(self) -> Answer {
        match self {
            Self::Value(text) => Answer::Value(SecretValue::new(text.into_bytes())),
            Self::Absent => Answer::Absent,
            Self::Many(count) => Answer::Many(count),
            Self::Denied => Answer::Denied,
            Self::Closed => Answer::Closed,
            Self::Failed(detail) => Answer::Failed(detail),
            Self::Present => Answer::Failed("the agent answered another question".to_owned()),
        }
    }
}

pub fn send(mut stream: &UnixStream, line: &[u8]) -> Result<()> {
    stream.write_all(&[line, b"\n"].concat())
}

pub fn send_json(mut stream: &UnixStream, message: &impl Serialize) -> Result<()> {
    // Sized first, so that a growing buffer leaves no copy of a value behind.
    let mut counter = Counter(0);
    serde_json::to_writer(&mut counter, message)?;
    let mut line = Zeroizing::new(Vec::with_capacity(counter.0 + 1));
    serde_json::to_writer(&mut *line, message)?;
    line.push(b'\n');
    stream.write_all(&line)
}

/// The two lines of a handshake: what the agent says, and the answer to it.
pub fn handshake() -> Result<(Vec<u8>, Vec<u8>)> {
    let mut word = [0u8; 16];
    rustix::rand::getrandom(&mut word, rustix::rand::GetRandomFlags::empty())?;
    let word = format!("{:032x}", u128::from_le_bytes(word));
    Ok((
        [SEEN, word.as_bytes()].concat(),
        [GO, word.as_bytes()].concat(),
    ))
}

/// The answer to `line`, if it is the agent's half of a handshake.
pub fn go(line: &[u8]) -> Option<Vec<u8>> {
    Some([GO, line.strip_prefix(SEEN)?].concat())
}

struct Counter(usize);

impl Write for Counter {
    fn write(&mut self, bytes: &[u8]) -> Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}

/// One line and nothing after it, and the process that wrote it. For azukari's side until a
/// seat is taken: the agent only answers.
pub fn receive(stream: &UnixStream) -> Result<(Zeroizing<Vec<u8>>, i32)> {
    let mut lines = Lines::new(stream);
    let line = lines.receive()?;
    if lines.rest.is_empty() {
        Ok(line)
    } else {
        Err(Error::new(ErrorKind::InvalidData, "more than one message"))
    }
}

/// The lines that come over a connection. It needs `SO_PASSCRED`.
pub struct Lines<S> {
    pub stream: S,
    /// What came after the last line, and the process that wrote it.
    rest: Zeroizing<Vec<u8>>,
    sender: i32,
}

impl<S> std::fmt::Debug for Lines<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lines").finish_non_exhaustive()
    }
}

impl<S: AsFd> Lines<S> {
    pub fn new(stream: S) -> Self {
        Self {
            stream,
            rest: Zeroizing::new(Vec::with_capacity(CHUNK)),
            sender: 0,
        }
    }

    /// The next line, and the process that wrote all of it.
    pub fn receive(&mut self) -> Result<(Zeroizing<Vec<u8>>, i32)> {
        let mut looked = 0;
        loop {
            if let Some(end) = self.rest[looked..].iter().position(|&b| b == b'\n') {
                let (line, rest) = self.rest.split_at(looked + end);
                let line = Zeroizing::new(line.to_vec());
                let mut kept = Vec::with_capacity(rest.len().max(CHUNK));
                kept.extend_from_slice(&rest[1..]);
                self.rest = Zeroizing::new(kept);
                return Ok((line, self.sender));
            }
            looked = self.rest.len();
            self.more()?;
        }
    }

    fn more(&mut self) -> Result<()> {
        let mut chunk = Zeroizing::new([0u8; CHUNK]);
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmCredentials(1))];
        let mut control = RecvAncillaryBuffer::new(&mut space);
        let received = loop {
            match recvmsg(
                &self.stream,
                &mut [IoSliceMut::new(&mut *chunk)],
                &mut control,
                RecvFlags::CMSG_CLOEXEC,
            ) {
                Ok(received) => break received,
                Err(rustix::io::Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        };
        if received.bytes == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        let from = control.drain().find_map(|message| match message {
            RecvAncillaryMessage::ScmCredentials(who) => Some(who),
            _ => None,
        });
        let Some(from) = from.filter(|who| who.uid == rustix::process::getuid()) else {
            return Err(Error::new(ErrorKind::PermissionDenied, "unknown sender"));
        };
        let sender = from.pid.as_raw_nonzero().get();
        if !self.rest.is_empty() && sender != self.sender {
            return Err(Error::new(ErrorKind::PermissionDenied, "two senders"));
        }
        self.sender = sender;
        let needed = self.rest.len() + received.bytes;
        if needed > MAX_LINE {
            return Err(Error::new(ErrorKind::InvalidData, "message too long"));
        }
        // A growing `Vec` leaves its old bytes behind: a new one takes over, and the old one
        // is wiped.
        if needed > self.rest.capacity() {
            let mut larger = Zeroizing::new(Vec::with_capacity(needed * 2));
            larger.extend_from_slice(&self.rest);
            self.rest = larger;
        }
        self.rest.extend_from_slice(&chunk[..received.bytes]);
        Ok(())
    }
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
