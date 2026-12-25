//! `azukari tui`: the safe in a terminal. It lists, stores and changes secrets, and answers
//! what azukari asks, so that no desktop is needed.
//!
//! Written by hand on the terminal's own codes: a list, a form and three questions do not
//! need a toolkit, and what holds passwords is better without one.

mod asked;
mod draw;
mod form;
mod frame;
mod keys;
mod state;
mod terminal;
mod text;

use crate::agent::client::{self, CallError, Connection, Paths};
use crate::agent::seat::{FromSeat, SeatAnswer, ToSeat};
use crate::agent::wire::{self, Call, Reply};
use crate::log::{Level, Logger};
use keys::Decoder;
use serde_json::json;
use state::{App, Effect, What};
use std::io::{Error, IsTerminal, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use terminal::Terminal;
use zeroize::{Zeroize, Zeroizing};

/// The rest of a key follows at once; a lone ESC does not.
const KEY_GAP: Duration = Duration::from_millis(50);
/// The countdown of a question, and the size of the window.
const TICK: Duration = Duration::from_millis(500);
const STATUS_EVERY: Duration = Duration::from_secs(30);

enum Event {
    Typed(Zeroizing<Vec<u8>>),
    /// The terminal is gone.
    Hangup,
    Said(Box<ToSeat>),
    /// This connection ended.
    Ended(u32),
}

/// The exit code.
pub fn run(paths: Option<&Paths>, all: bool, out: impl Write, logger: &Logger) -> u8 {
    match interface(paths, all, out) {
        Ok(()) => 0,
        Err(error) => {
            let detail = error.to_string();
            logger.log(Level::Error, "interface_failed", json!({"detail": detail}));
            2
        }
    }
}

fn interface(paths: Option<&Paths>, all: bool, out: impl Write) -> Result<(), Error> {
    let paths = paths.ok_or_else(|| Error::other("HOME and XDG_RUNTIME_DIR must be set"))?;
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err(Error::other("azukari tui needs a terminal"));
    }
    let folder = std::env::current_dir()?;
    // Without a screen no window can ask anything: then everything is asked here.
    let all = all || !has_screen();
    let (send, events) = channel();
    // Before anything is typed: until the agent has seen who asks, others can read this
    // process.
    let mut agent = Agent::connect(paths, 0, &send)?;
    let mut terminal = Terminal::new(out)?;
    listen_to_keys(send.clone());
    let mut app = App::new(folder, all, has_safe(paths));
    talk(&mut app, &mut agent, &mut terminal, paths, &send, &events)
}

fn has_screen() -> bool {
    ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

fn has_safe(paths: &Paths) -> bool {
    paths.safe.symlink_metadata().is_ok()
}

fn talk<W: Write>(
    app: &mut App,
    agent: &mut Agent,
    terminal: &mut Terminal<W>,
    paths: &Paths,
    send: &Sender<Event>,
    events: &Receiver<Event>,
) -> Result<(), Error> {
    let mut decoder = Decoder::default();
    let mut drawn = String::new();
    let mut looked = Instant::now();
    loop {
        let (columns, rows) = Terminal::<W>::size();
        let now = Instant::now();
        let frame = draw::draw(app, columns, rows, now).paint(columns, rows);
        if frame != drawn {
            terminal.write(&frame)?;
            drawn = frame;
        }
        let wait = if decoder.is_waiting() { KEY_GAP } else { TICK };
        let event = events.recv_timeout(wait);
        let now = Instant::now();
        let mut effects = Vec::new();
        match event {
            Ok(Event::Typed(bytes)) => {
                for key in decoder.feed(&bytes) {
                    effects.extend(app.on_key(&key, now));
                }
            }
            Ok(Event::Hangup) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Ok(Event::Said(message)) => match *message {
                ToSeat::Reply { n, reply } => {
                    if let Some(what) = agent.answered(n) {
                        effects.extend(app.on_reply(what, reply));
                    }
                }
                ToSeat::Ask { .. } if app.asked.is_none() => {
                    // The bell: the terminal may be behind something else.
                    terminal.write("\x07")?;
                    app.on_message(*message, now);
                }
                other => app.on_message(other, now),
            },
            Ok(Event::Ended(which)) if which == agent.number => {
                // `azukari lock`, here or elsewhere. Nothing typed is left when the next
                // connection introduces itself.
                app.locked(has_safe(paths));
                decoder = Decoder::default();
                if agent.since.elapsed() < Duration::from_secs(1) {
                    return Err(Error::other("the agent ended at once; see its log"));
                }
                *agent = Agent::connect(paths, which + 1, send)?;
            }
            Ok(Event::Ended(_)) => {}
            Err(RecvTimeoutError::Timeout) => {
                if let Some(key) = decoder.settle() {
                    effects.extend(app.on_key(&key, now));
                }
                if app.is_in() && looked.elapsed() > STATUS_EVERY {
                    looked = now;
                    effects.push(state::call(Call::Status, What::Status));
                }
            }
        }
        for effect in effects {
            match effect {
                Effect::Quit => return Ok(()),
                Effect::Lock => {
                    client::lock(paths).map_err(plain)?;
                }
                // A broken connection is noticed by its reader, and reported once.
                Effect::Call(call, what) => {
                    let _ = agent.call(*call, what);
                }
                Effect::Answer(n, answer) => {
                    let _ = agent.answer(n, answer);
                }
            }
        }
    }
}

/// The connection to the agent, and what was asked over it.
struct Agent {
    stream: UnixStream,
    /// Which connection this is: the end of an older one means nothing.
    number: u32,
    since: Instant,
    next: u64,
    waiting: Vec<(u64, What)>,
}

impl Agent {
    fn connect(paths: &Paths, number: u32, send: &Sender<Event>) -> Result<Self, Error> {
        let mut connection = Connection::new(paths, true).map_err(plain)?;
        match connection.ask(&Call::Attach).map_err(plain)? {
            Reply::Done(true) => {}
            Reply::Refused { detail, .. } => return Err(Error::other(detail)),
            _ => return Err(Error::other("the agent answered another question")),
        }
        let mut lines = connection.into_lines()?;
        let (stream, send) = (lines.stream.try_clone()?, send.clone());
        std::thread::spawn(move || {
            while let Ok((line, _)) = lines.receive() {
                let Ok(message) = serde_json::from_slice(&line) else {
                    break;
                };
                if send.send(Event::Said(Box::new(message))).is_err() {
                    return;
                }
            }
            let _ = send.send(Event::Ended(number));
        });
        Ok(Self {
            stream,
            number,
            since: Instant::now(),
            next: 1,
            waiting: Vec::new(),
        })
    }

    fn call(&mut self, call: Call, what: What) -> std::io::Result<()> {
        let n = self.next;
        self.next += 1;
        self.waiting.push((n, what));
        wire::send_json(&self.stream, &FromSeat::Call { n, call })
    }

    fn answer(&mut self, n: u64, answer: SeatAnswer) -> std::io::Result<()> {
        wire::send_json(&self.stream, &FromSeat::Answer { n, answer })
    }

    fn answered(&mut self, n: u64) -> Option<What> {
        let at = self.waiting.iter().position(|(one, _)| *one == n)?;
        Some(self.waiting.remove(at).1)
    }
}

fn plain(error: CallError) -> Error {
    match error {
        CallError::NotRunning => Error::other("the agent is not running"),
        CallError::Io(error) => error,
    }
}

fn listen_to_keys(send: Sender<Event>) {
    std::thread::spawn(move || {
        let mut buffer = Zeroizing::new([0u8; 4096]);
        loop {
            // Not `Stdin::read`: it keeps a copy of what was typed.
            match rustix::io::read(std::io::stdin(), &mut *buffer) {
                Err(rustix::io::Errno::INTR) => {}
                Ok(0) | Err(_) => {
                    let _ = send.send(Event::Hangup);
                    return;
                }
                Ok(count) => {
                    let typed = Zeroizing::new(buffer[..count].to_vec());
                    buffer.zeroize();
                    if send.send(Event::Typed(typed)).is_err() {
                        return;
                    }
                }
            }
        }
    });
}
