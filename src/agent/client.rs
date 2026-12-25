//! azukari's side of the socket, and starting the agent when there is none.

use super::screen::screen_environment;
use super::wire::{self, Call, Hello, Lines, Reply};
use rustix::process::{DumpableBehavior, set_dumpable_behavior};
use std::io::{Error, ErrorKind};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The password, the window and a second password can each take two minutes, and other
/// requests may be ahead in the queue. The caller usually gives up earlier.
const REPLY_TIME: Duration = Duration::from_mins(15);
const START_TIME: Duration = Duration::from_secs(5);
const MAX_LOG: u64 = 1024 * 1024;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Paths {
    pub safe: PathBuf,
    pub socket: PathBuf,
    pub log: PathBuf,
}

impl Paths {
    /// From the XDG folders. `None` without a home or a runtime folder: there is no place
    /// for a safe or a socket that only this user can reach.
    pub fn from_env(get: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<Self> {
        let absolute = |name: &str| {
            get(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let home = absolute("HOME");
        let under = |name: &str, usual: &str| {
            absolute(name).or_else(|| home.as_ref().map(|home| home.join(usual)))
        };
        Some(Self {
            safe: under("XDG_DATA_HOME", ".local/share")?.join("azukari/agents.kdbx"),
            socket: absolute("XDG_RUNTIME_DIR")?.join("azukari/agent.sock"),
            log: under("XDG_STATE_HOME", ".local/state")?.join("azukari/agent.log"),
        })
    }
}

#[derive(Debug)]
pub enum CallError {
    /// No agent is running, and this call does not start one.
    NotRunning,
    Io(Error),
}

impl From<Error> for CallError {
    fn from(error: Error) -> Self {
        Self::Io(error)
    }
}

/// Asks the running agent; with `start`, starts one first if needed.
pub fn call(paths: &Paths, call: &Call, start: bool) -> Result<Reply, CallError> {
    Connection::new(paths, start)?.ask(call)
}

/// Ends the agent, of whatever version, and waits until it is gone, so that what comes next
/// finds none or a new one.
pub fn lock(paths: &Paths) -> Result<Reply, CallError> {
    let stream = connect_or_start(paths, false)?;
    wire::send_json(&stream, &Hello::new(true))?;
    let reply = parse(&wire::receive(&stream)?.0)?;
    let _ = wire::receive(&stream);
    Ok(reply)
}

/// A connection over which the agent has seen who asks. From here on, this process is hidden
/// from others, and may hold values and passwords.
#[derive(Debug)]
pub struct Connection {
    lines: Lines<UnixStream>,
}

impl Connection {
    pub fn new(paths: &Paths, start: bool) -> Result<Self, CallError> {
        match Self::introduce(paths, start) {
            // It was ending (`azukari lock`) as this one connected, and has done nothing yet.
            Err(CallError::Io(error)) if is_cut(&error) => Self::introduce(paths, start),
            other => other,
        }
    }

    fn introduce(paths: &Paths, start: bool) -> Result<Self, CallError> {
        let stream = connect_or_start(paths, start)?;
        // The agent reads who asks from /proc, which a process that is not dumpable hides
        // from everyone.
        let seen = {
            let _readable = Readable::new()?;
            wire::send_json(&stream, &Hello::new(false))?;
            wire::receive(&stream)?.0
        };
        let Some(go) = wire::go(&seen) else {
            return Err(CallError::Io(Error::other(match parse(&seen)? {
                // What azukari 0.3 says to a line it does not know.
                Reply::Refused { code, .. } if code == "bad_request" => {
                    "the agent is another version; run azukari lock, then try again".to_owned()
                }
                Reply::Refused { detail, .. } => detail,
                _ => "the agent answered another question".to_owned(),
            })));
        };
        wire::send(&stream, &go)?;
        let lines = Lines::new(stream);
        Ok(Self { lines })
    }

    pub fn ask(&mut self, call: &Call) -> Result<Reply, CallError> {
        wire::send_json(&self.lines.stream, call)?;
        parse(&self.lines.receive()?.0)
    }

    /// For a seat, which says and hears more than one thing. The first question may have
    /// come with the last reply.
    pub fn into_lines(self) -> std::io::Result<Lines<UnixStream>> {
        self.lines.stream.set_read_timeout(None)?;
        Ok(self.lines)
    }
}

fn connect_or_start(paths: &Paths, start: bool) -> Result<UnixStream, CallError> {
    match connect(&paths.socket) {
        Ok(stream) => Ok(stream),
        Err(error) if is_absent(&error) && start => {
            spawn(paths)?;
            Ok(wait_for(&paths.socket)?)
        }
        Err(error) if is_absent(&error) => Err(CallError::NotRunning),
        Err(error) => Err(error.into()),
    }
}

fn parse(line: &[u8]) -> Result<Reply, CallError> {
    serde_json::from_slice(line)
        .map_err(|_| CallError::Io(Error::new(ErrorKind::InvalidData, "the agent's reply")))
}

struct Readable;

impl Readable {
    fn new() -> Result<Self, Error> {
        set_dumpable_behavior(DumpableBehavior::Dumpable)?;
        Ok(Self)
    }
}

impl Drop for Readable {
    fn drop(&mut self) {
        // Cannot fail with this argument; if it did, the launch must not go on.
        if set_dumpable_behavior(DumpableBehavior::NotDumpable).is_err() {
            std::process::abort();
        }
    }
}

fn connect(socket: &Path) -> std::io::Result<UnixStream> {
    let stream = UnixStream::connect(socket)?;
    // Whoever listens must be this user. (The folder is only the user's already.)
    if rustix::net::sockopt::socket_peercred(&stream)?.uid != rustix::process::getuid() {
        return Err(ErrorKind::PermissionDenied.into());
    }
    rustix::net::sockopt::set_socket_passcred(&stream, true)?;
    stream.set_read_timeout(Some(REPLY_TIME))?;
    stream.set_write_timeout(Some(START_TIME))?;
    Ok(stream)
}

fn is_absent(error: &Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::NotFound | ErrorKind::ConnectionRefused
    )
}

fn is_cut(error: &Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::BrokenPipe | ErrorKind::ConnectionReset | ErrorKind::UnexpectedEof
    )
}

fn wait_for(socket: &Path) -> std::io::Result<UnixStream> {
    let started = Instant::now();
    loop {
        match connect(socket) {
            Err(error) if is_absent(&error) && started.elapsed() < START_TIME => {
                std::thread::sleep(Duration::from_millis(20));
            }
            other => return other,
        }
    }
}

/// Starts the agent as a process of its own, with none of the caller's environment beyond
/// what the windows need. In two steps: azukari is about to become an MCP server, which
/// must not find itself with a child it never started. The first step ends at once, and
/// init adopts the agent.
#[expect(
    clippy::disallowed_methods,
    reason = "ends before the exec, and holds none of the MCP pipe's descriptors"
)]
fn spawn(paths: &Paths) -> std::io::Result<()> {
    let folder = paths.log.parent().ok_or(ErrorKind::NotFound)?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let old = paths.log.metadata().is_ok_and(|meta| meta.len() > MAX_LOG);
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(!old)
        .write(true)
        .truncate(old)
        .mode(0o600)
        .open(&paths.log)?;
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args(["agent", "--background"])
        .env_clear()
        .envs(screen_environment())
        .env("AZUKARI_LOG", "info")
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log);
    // The scripted answers of the integration tests; a release does not have them.
    #[cfg(feature = "test-support")]
    if let Some(script) = std::env::var_os("AZUKARI_TEST_SCRIPT") {
        command.env("AZUKARI_TEST_SCRIPT", script);
    }
    if command.status()?.success() {
        Ok(())
    } else {
        Err(Error::other("the agent did not start; see its log"))
    }
}

/// The first step (`azukari agent --background`): leaves the caller's terminal and session,
/// then starts the agent and ends.
#[expect(
    clippy::disallowed_methods,
    reason = "the agent itself; this process ends right after"
)]
pub fn detach() -> std::io::Result<()> {
    rustix::process::setsid()?;
    Command::new(std::env::current_exe()?)
        .arg("agent")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn paths(set: &[(&str, &str)]) -> Option<Paths> {
        Paths::from_env(|name| {
            set.iter()
                .find(|(known, _)| *known == name)
                .map(|(_, value)| OsString::from(value))
        })
    }

    #[test]
    fn the_xdg_folders_win_and_a_relative_one_does_not_count() {
        let usual = paths(&[("HOME", "/h"), ("XDG_RUNTIME_DIR", "/r")]).unwrap();
        assert_eq!(usual.safe, Path::new("/h/.local/share/azukari/agents.kdbx"));
        assert_eq!(usual.socket, Path::new("/r/azukari/agent.sock"));
        let moved = paths(&[
            ("HOME", "/h"),
            ("XDG_RUNTIME_DIR", "/r"),
            ("XDG_DATA_HOME", "/d"),
            ("XDG_STATE_HOME", "state"),
        ])
        .unwrap();
        assert_eq!(moved.safe, Path::new("/d/azukari/agents.kdbx"));
        assert_eq!(moved.log, Path::new("/h/.local/state/azukari/agent.log"));
        assert_eq!(paths(&[("HOME", "/h")]), None);
        assert_eq!(paths(&[("XDG_RUNTIME_DIR", "/r")]), None);
    }
}
