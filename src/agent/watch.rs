//! Closes the safe when the screen locks or the machine is about to sleep.
//!
//! Best effort: without a session or system bus, the safe still closes by its own time
//! and with `azukari lock`. Anybody on the bus can send these signals, which is fine:
//! they can only close it.
//!
//! D-Bus's own `dbus-monitor` listens and this reads what it prints. A D-Bus client inside
//! would be the largest part of azukari's dependencies, for three signals.

use crate::log::{Level, Logger};
use serde_json::json;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;

const MONITOR: &str = "/usr/bin/dbus-monitor";

type Close = Arc<dyn Fn(&'static str) + Send + Sync>;

struct Bus {
    option: &'static str,
    /// The interface and the signal, and what it means when its argument is true.
    signals: &'static [(&'static str, &'static str, &'static str)],
}

const BUSES: [Bus; 2] = [
    Bus {
        option: "--session",
        signals: &[
            ("org.freedesktop.ScreenSaver", "ActiveChanged", LOCKED),
            ("org.gnome.ScreenSaver", "ActiveChanged", LOCKED),
        ],
    },
    Bus {
        option: "--system",
        signals: &[("org.freedesktop.login1.Manager", "PrepareForSleep", "sleep")],
    },
];
const LOCKED: &str = "screen_locked";

/// Starts watching, each bus on a thread of its own, and returns.
pub fn start(level: Level, close: Box<dyn Fn(&'static str) + Send + Sync>) {
    let close: Close = Arc::from(close);
    for bus in &BUSES {
        let close = Arc::clone(&close);
        std::thread::spawn(move || {
            let detail = follow(bus, &close).err().map(|error| error.to_string());
            Logger::stderr(level).log(
                Level::Warn,
                "not_watching",
                json!({"bus": bus.option, "detail": detail}),
            );
        });
    }
}

/// Returns only when the bus, or the monitor, is gone.
#[expect(
    clippy::disallowed_methods,
    reason = "a helper of the agent; no MCP pipe here"
)]
fn follow(bus: &Bus, close: &Close) -> std::io::Result<()> {
    let rules = bus.signals.iter().map(|(interface, member, _)| {
        format!("type='signal',interface='{interface}',member='{member}'")
    });
    let monitor = Path::new(MONITOR);
    if !monitor.is_file() {
        return Err(std::io::Error::other(format!("{MONITOR} is not installed")));
    }
    let mut command = super::helper::command(monitor);
    command
        .env_clear()
        .envs(super::screen::screen_environment())
        .arg(bus.option)
        .args(rules)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut monitor = command.spawn()?;
    if let Some(output) = monitor.stdout.take() {
        let mut heard = None;
        for line in BufReader::new(output).lines() {
            if let Some(why) = read(bus, &line?, &mut heard) {
                close(why);
            }
        }
    }
    let _ = monitor.kill();
    monitor.wait().map(drop)
}

/// One line of the monitor. A signal takes two: its name, then its argument.
fn read(bus: &Bus, line: &str, heard: &mut Option<&'static str>) -> Option<&'static str> {
    if line.starts_with("signal ") {
        *heard = bus
            .signals
            .iter()
            .find(|(interface, member, _)| {
                line.contains(&format!("interface={interface};"))
                    && line.ends_with(&format!("member={member}"))
            })
            .map(|(.., why)| *why);
        return None;
    }
    // `true`: it is locking, or about to sleep.
    heard.take().filter(|_| line.trim() == "boolean true")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(bus: &Bus, lines: &str) -> Vec<&'static str> {
        let mut state = None;
        lines
            .lines()
            .filter_map(|line| read(bus, line, &mut state))
            .collect()
    }

    #[test]
    fn only_the_beginning_of_a_lock_or_a_sleep_counts() {
        // As dbus-monitor 1.16 prints them.
        let session = "\
signal time=1766600000.1 sender=org.freedesktop.DBus -> destination=:1.9 serial=2 \
path=/org/freedesktop/DBus; interface=org.freedesktop.DBus; member=NameAcquired
   string \":1.9\"
signal time=1766600001.1 sender=:1.5 -> destination=(null destination) serial=7 \
path=/ScreenSaver; interface=org.freedesktop.ScreenSaver; member=ActiveChanged
   boolean true
signal time=1766600002.1 sender=:1.5 -> destination=(null destination) serial=8 \
path=/ScreenSaver; interface=org.freedesktop.ScreenSaver; member=ActiveChanged
   boolean false
";
        assert_eq!(heard(&BUSES[0], session), ["screen_locked"]);
        let system = "\
signal time=1.1 sender=:1.2 -> destination=(null destination) serial=7 \
path=/org/freedesktop/login1; interface=org.freedesktop.login1.Manager; member=PrepareForSleep
   boolean true
   boolean true
";
        assert_eq!(heard(&BUSES[1], system), ["sleep"]);
        assert_eq!(heard(&BUSES[0], system), Vec::<&str>::new());
    }
}
