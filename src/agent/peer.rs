//! Who is asking, read from the kernel and never from the request.
//!
//! Only azukari itself is served. It is the one program known to hand a value to the
//! command on its own command line and nowhere else, so the command, the folder and the
//! environment can be read from `/proc/<pid>` and believed. Anything else would only be
//! telling a story: another process of the user can claim any command.
//!
//! What this cannot stop: code already running as the user that alters the approved
//! program's own files, or reads the environment of a server that is running. That wall
//! is the jail (kekkai), not azukari.

use super::around::{self, digest, find_program, interpreter, lookup, split_nul};
use super::jail;
use crate::cli::Mode;
use crate::reference::Id;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// A process that cannot be confused with a later one under the same number.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct Process {
    pub pid: i32,
    /// Clock ticks since boot, from `/proc/<pid>/stat`.
    pub started: u64,
}

/// What an approval is tied to, besides the secret.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Purpose {
    pub folder: PathBuf,
    /// Whether azukari itself becomes the command. If not (`get`, `--headers`), the value
    /// goes to the process that started azukari, and what that one says it is running is
    /// its own word: no approval of it is kept for good.
    pub handed: bool,
    /// The file the command's name leads to on the asker's `PATH`; for a value that is
    /// printed, the file the receiver runs from.
    pub program: PathBuf,
    /// What runs `program`, when it is a script.
    pub interpreter: Option<PathBuf>,
    /// The command line that gets the value, without what changes from one run to the next.
    pub identity: Vec<String>,
    /// Digest of the variables that can change which code runs.
    pub environment: String,
    /// The ones among them that do nothing else, by name.
    pub loaders: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Peer {
    pub process: Process,
    /// The terminal's shell, or the application the asker descends from.
    pub session: Process,
    pub session_name: String,
    pub purpose: Purpose,
    /// The whole command line, to show.
    pub command: Vec<String>,
    /// For a jail: which secrets it sends, and where.
    pub sends: Vec<jail::Sent>,
    /// The secrets the command can start without.
    pub optional: Vec<Id>,
    pub seat: Option<SeatKind>,
}

/// An azukari that stays to answer questions. Its command line says so, and with it azukari
/// never becomes another program.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SeatKind {
    /// `azukari tui`.
    Interface,
    /// `azukari attach`, which speaks for the application that started it. `folders`: it can
    /// show one question about several folders.
    Application { folders: bool },
}

impl Peer {
    /// The hosts this command would send the secret to, beyond the ones it is kept for. None
    /// for a secret without hosts, and for a command that does not say.
    pub fn unexpected_hosts(&self, id: &Id, expected: &[String]) -> Vec<String> {
        if expected.is_empty() {
            return Vec::new();
        }
        self.sends
            .iter()
            .filter(|sent| sent.id == *id)
            .flat_map(|sent| &sent.hosts)
            .filter(|host| !expected.contains(host))
            .cloned()
            .collect()
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum PeerError {
    /// Another program than azukari, or an azukari this agent does not know.
    NotAzukari,
    /// Being debugged: whoever traces it would read the value.
    Traced,
    Gone(String),
}

/// Desktop shells and service managers: what they start is a session of its own, and
/// climbing past it would make the whole desktop one session.
const STARTERS: [&str; 9] = [
    "systemd",
    "init",
    "plasmashell",
    "krunner",
    "kwin_wayland",
    "gnome-shell",
    "sshd",
    "sshd-session",
    "openrc-run",
];

/// The binary the agent was started from. Kept from the start: an upgrade replaces the
/// file, and `/proc/self/exe` then names a deleted one.
#[derive(Clone, Debug)]
pub struct OwnBinary {
    path: PathBuf,
    device: u64,
    inode: u64,
}

impl OwnBinary {
    pub fn read() -> std::io::Result<Self> {
        let link = Path::new("/proc/self/exe");
        let meta = link.metadata()?;
        Ok(Self {
            path: std::fs::read_link(link)?,
            device: meta.dev(),
            inode: meta.ino(),
        })
    }

    /// The same file, or the one that took its place in a folder only root writes to.
    fn is_also(&self, pid: i32) -> bool {
        let link = PathBuf::from(format!("/proc/{pid}/exe"));
        let Ok(meta) = link.metadata() else {
            return false;
        };
        if (meta.dev(), meta.ino()) == (self.device, self.inode) {
            return true;
        }
        std::fs::read_link(&link).is_ok_and(|path| path == self.path)
            && meta.uid() == 0
            && meta.permissions().mode() & 0o022 == 0
    }
}

/// Whether `pid` has the files this process has: anyone can start a program with others in
/// their place (`unshare --mount`).
fn sees_our_files(pid: i32) -> bool {
    let of = |who: &str| std::fs::read_link(format!("/proc/{who}/ns/mnt")).ok();
    of("self").is_some_and(|own| of(&pid.to_string()) == Some(own))
}

/// Reads everything about `pid`, which has just sent a message and waits for the answer.
/// It must still be readable, which azukari arranges before it asks (`client.rs`).
pub fn identify(pid: i32, own: &OwnBinary) -> Result<Peer, PeerError> {
    let stat = stat(pid)?;
    if !own.is_also(pid) {
        return Err(PeerError::NotAzukari);
    }
    if is_traced(pid)? {
        return Err(PeerError::Traced);
    }
    let environ = environ(pid)?;
    let folder = std::fs::read_link(format!("/proc/{pid}/cwd")).map_err(|e| gone(&e))?;
    let line = arguments(pid)?;
    let path = lookup(&environ, "PATH");
    let Role {
        command: own_command,
        optional,
        needed,
        stays,
    } = role(&line);
    let (handed, command, program) = if let Some(command) = own_command {
        let program = command
            .first()
            .map_or_else(PathBuf::new, |name| find_program(name, &folder, path));
        (true, command, program)
    } else {
        // `get` and `--headers` print the value: it goes to whoever started azukari. A
        // process chooses its command line; the file it runs from is the kernel's word.
        let program = std::fs::read_link(format!("/proc/{}/exe", stat.parent))
            .unwrap_or_else(|_| PathBuf::from("(unknown program)"));
        (false, arguments(stat.parent)?, program)
    };
    let interpreter = if handed {
        interpreter(&program, &folder, path)
    } else {
        None
    };
    let text: Vec<String> = command
        .iter()
        .map(|part| part.to_string_lossy().into_owned())
        .collect();
    let session = session_of(pid, &stat)?;
    // Last: the process read above must be the one that asked.
    let process = Process {
        pid,
        started: stat.started,
    };
    if !is_alive(process) {
        return Err(PeerError::Gone("the asker ended".to_owned()));
    }
    Ok(Peer {
        process,
        session,
        session_name: name_of(session.pid),
        purpose: Purpose {
            folder,
            handed,
            program,
            interpreter,
            identity: jail::identity(&text),
            environment: digest(&environ),
            loaders: around::loaders(&environ, sees_our_files(pid)),
        },
        // Only a jail azukari itself starts gets the value the way its options say.
        sends: if handed {
            jail::sends(&text, &environ)
        } else {
            Vec::new()
        },
        command: text,
        optional: jail::held(&environ, &optional, &needed),
        seat: stays,
    })
}

/// What this azukari is there for.
#[derive(Default, PartialEq, Eq, Debug)]
struct Role {
    /// The command it becomes, if any.
    command: Option<Vec<OsString>>,
    /// The variables that command can start without.
    optional: Vec<OsString>,
    /// The other ones it gets.
    needed: Vec<OsString>,
    /// Whether it stays to answer questions.
    stays: Option<SeatKind>,
}

fn role(line: &[OsString]) -> Role {
    let stays = |kind| Role {
        stays: Some(kind),
        ..Role::default()
    };
    match crate::cli::parse(line.iter().skip(1).cloned()) {
        Ok(Mode::Exec {
            names,
            optional,
            fds,
            command,
        }) => Role {
            command: Some(command),
            needed: names
                .into_iter()
                .filter(|name| !optional.contains(name))
                .chain(fds)
                .collect(),
            optional,
            stays: None,
        },
        Ok(Mode::Tui { .. }) => stays(SeatKind::Interface),
        Ok(Mode::Attach { folders }) => stays(SeatKind::Application { folders }),
        _ => Role::default(),
    }
}

/// Whether it is the same process and keeps its memory from others, as azukari does before
/// it says it is ready and the command it becomes does not.
pub fn is_hidden(process: Process) -> bool {
    let exe = std::fs::read_link(format!("/proc/{}/exe", process.pid));
    exe.is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied)
        && is_alive(process)
}

/// Whether the application a request comes from started azukari itself. What it runs could
/// ask in its name, but cannot make itself its child.
pub fn is_started_by_its_session(peer: &Peer) -> bool {
    stat(peer.process.pid).is_ok_and(|stat| stat.parent == peer.session.pid)
        && is_alive(peer.session)
}

pub fn is_alive(process: Process) -> bool {
    stat(process.pid).is_ok_and(|now| now.started == process.started)
}

#[cfg(test)]
pub fn started_for_tests(pid: i32) -> u64 {
    stat(pid).map_or(0, |stat| stat.started)
}

struct Stat {
    parent: i32,
    session: i32,
    terminal: i32,
    started: u64,
}

fn stat(pid: i32) -> Result<Stat, PeerError> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).map_err(|e| gone(&e))?;
    parse_stat(&text).ok_or_else(|| PeerError::Gone("unreadable /proc stat".to_owned()))
}

/// The name, in parentheses, may itself hold spaces and parentheses: count from the last.
fn parse_stat(text: &str) -> Option<Stat> {
    let (_, rest) = text.rsplit_once(')')?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    Some(Stat {
        parent: fields.get(1)?.parse().ok()?,
        session: fields.get(3)?.parse().ok()?,
        terminal: fields.get(4)?.parse().ok()?,
        started: fields.get(19)?.parse().ok()?,
    })
}

fn is_traced(pid: i32) -> Result<bool, PeerError> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).map_err(|e| gone(&e))?;
    let tracer = status
        .lines()
        .find_map(|line| line.strip_prefix("TracerPid:"))
        .map(str::trim);
    Ok(tracer != Some("0"))
}

fn session_of(pid: i32, own: &Stat) -> Result<Process, PeerError> {
    if own.terminal != 0
        && let Ok(leader) = stat(own.session)
    {
        return Ok(Process {
            pid: own.session,
            started: leader.started,
        });
    }
    let mut current = Process {
        pid,
        started: own.started,
    };
    let mut parent = own.parent;
    // A process tree is not deep; the bound only ends a loop caused by reused numbers.
    for _ in 0..64 {
        if parent <= 1 || STARTERS.contains(&name_of(parent).as_str()) {
            break;
        }
        let next = stat(parent)?;
        current = Process {
            pid: parent,
            started: next.started,
        };
        parent = next.parent;
    }
    Ok(current)
}

fn name_of(pid: i32) -> String {
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .map(|name| name.trim_end().to_owned())
        .unwrap_or_default()
}

fn arguments(pid: i32) -> Result<Vec<OsString>, PeerError> {
    let bytes = std::fs::read(format!("/proc/{pid}/cmdline")).map_err(|e| gone(&e))?;
    Ok(split_nul(&bytes))
}

fn environ(pid: i32) -> Result<Vec<OsString>, PeerError> {
    let bytes = std::fs::read(format!("/proc/{pid}/environ")).map_err(|e| gone(&e))?;
    Ok(split_nul(&bytes))
}

fn gone(error: &std::io::Error) -> PeerError {
    PeerError::Gone(error.to_string())
}

#[cfg(test)]
#[path = "peer_tests.rs"]
mod tests;
