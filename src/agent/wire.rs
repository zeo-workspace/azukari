//! What crosses the socket: one JSON line each way, with a short handshake in between.
//!
//! ```text
//! azukari → agent   {"v":1,"op":"release","refs":["secret://…"]}
//! agent → azukari   seen WORD      it has read who is asking from /proc
//! azukari → agent   go WORD        it is no longer readable by other processes
//! agent → azukari   {"answers":[…]}
//! ```
//!
//! The handshake is there because azukari must be readable to be identified and must not
//! be once a value reaches it. The word is new each time: a process could otherwise send
//! both messages, become azukari, and leave the answer to a child.
//!
//! Every message is read with its sender's credentials, which the kernel fills in. Those
//! of the connection are not enough: they name who connected, and a connected socket can
//! be handed to another process.

use crate::agent::broker::Answer;
use crate::store::SecretValue;
use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, recvmsg};
use serde::{Deserialize, Serialize};
use std::io::{Error, ErrorKind, IoSliceMut, Result, Write};
use std::mem::MaybeUninit;
use std::os::unix::net::UnixStream;
use zeroize::Zeroizing;

pub const VERSION: u32 = 1;
const SEEN: &[u8] = b"seen ";
const GO: &[u8] = b"go ";
/// Of a request or a reply. A value larger than this fits no environment either.
const MAX_LINE: usize = 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
pub struct Envelope {
    pub v: u32,
    #[serde(flatten)]
    pub call: Call,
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
    /// `value: None` asks the operator for it.
    Store {
        reference: String,
        value: Option<String>,
        policy: Option<String>,
        replace: bool,
    },
    Create,
    Open,
    Lock,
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
            Self::Store { .. } => "store",
            Self::Create => "create",
            Self::Open => "open",
            Self::Lock => "lock",
            Self::Status => "status",
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Answers(Vec<WireAnswer>),
    /// `false`: the operator cancelled.
    Done(bool),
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

#[derive(Debug, Serialize, Deserialize)]
pub struct WireStatus {
    pub open: bool,
    pub secrets: usize,
    pub closes_in_s: u64,
    pub approvals: Vec<WireApproval>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct WireApproval {
    pub reference: String,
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

pub fn send(stream: &mut UnixStream, line: &[u8]) -> Result<()> {
    stream.write_all(line)?;
    stream.write_all(b"\n")
}

pub fn send_json(stream: &mut UnixStream, message: &impl Serialize) -> Result<()> {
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

/// One line, and the process that wrote all of it. Needs `SO_PASSCRED` on the socket.
pub fn receive(stream: &UnixStream) -> Result<(Zeroizing<Vec<u8>>, i32)> {
    let mut line = Zeroizing::new(Vec::with_capacity(4096));
    let mut sender = None;
    let mut chunk = Zeroizing::new([0u8; 4096]);
    loop {
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmCredentials(1))];
        let mut control = RecvAncillaryBuffer::new(&mut space);
        let received = match recvmsg(
            stream,
            &mut [IoSliceMut::new(&mut *chunk)],
            &mut control,
            RecvFlags::CMSG_CLOEXEC,
        ) {
            Ok(received) => received,
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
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
        let pid = from.pid.as_raw_nonzero().get();
        if *sender.get_or_insert(pid) != pid {
            return Err(Error::new(ErrorKind::PermissionDenied, "two senders"));
        }
        let part = &chunk[..received.bytes];
        if line.len() + part.len() > MAX_LINE {
            return Err(Error::new(ErrorKind::InvalidData, "message too long"));
        }
        if let Some(end) = part.iter().position(|&b| b == b'\n') {
            line.extend_from_slice(&part[..end]);
            // Each side speaks in turns: more after the line is not this protocol.
            if end + 1 != part.len() {
                return Err(Error::new(ErrorKind::InvalidData, "more than one message"));
            }
            return Ok((line, pid));
        }
        line.extend_from_slice(part);
    }
}
