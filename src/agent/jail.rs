//! What azukari understands of a jail's command line. kekkai (or ai-jail, its base) takes
//! `--secret KEY=host[,host][?param]`: the program inside gets a stand-in for the value,
//! and the real one goes out only to those hosts. So for a jail the command says where the
//! value goes, which no other command does.
//!
//! The line is read as the jail reads it, option by option. A guess would approve one
//! program for another: in `kekkai --mask --egress-log /bin/x -- claude`, `/bin/x` runs and
//! `claude` is its argument. A line with anything unknown in it is not understood, and is
//! then shown and remembered whole.

use crate::reference::{self, Id};
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;

const JAILS: [&str; 2] = ["kekkai", "ai-jail"];
/// The options that take the next word, whatever it is. From kekkai 3.10.1 `--help`, as are
/// the others below, and `secret-if-set` from 3.10.2; one that is missing here only makes a line be shown whole.
const WITH_VALUE: &str = "allow-host allow-private-host allow-tcp-port claude-dir cpu-quota \
    cpus deny-path deny-path-except egress-log env env-from-file forward-host forward-port \
    harness hide-dotdir hostname kernel-release map mask mask-except max-tasks memory \
    overlay-map profile publish-port request request-file rlimit ro-map run-summary rw-map \
    secret secret-if-set state-root";
/// The ones that do not, and may have `no-` before them.
const ALONE: &str = "agent-state allow-loopback-connect allow-loopback-listen allow-pty audio \
    audit-log aws bootstrap browser clean display docker docker-config dry-run exec gcloud \
    github gpu hide-config host-shm inherit-env init json kube kvm landlock lockdown \
    macos-chromium macos-host-ipc macos-pasteboard macos-trustd mask-host minimal-etc mise \
    network overlay-system pictures private-home prompt-hosts protect-git-metadata rlimits \
    save-config seccomp ssh status-bar syscall-view systemd-user tailscale teardown-report \
    terminal-appearance terminal-passthrough toolchains update-check verbose worktree x11";
/// What is new in each run: which processors were free, and the names of the files the jail
/// writes about itself. It changes nothing about what runs or where the value goes, and is no
/// part of what is approved.
const PER_RUN: [&str; 3] = ["cpus", "egress-log", "run-summary"];
/// The second one lets the jail start without the value; where it goes is the same.
const SECRETS: [&str; 2] = ["secret", "secret-if-set"];

/// A jail's command line that azukari understands, all of it.
#[derive(Debug, PartialEq, Eq)]
pub struct Line<'a> {
    pub options: Vec<JailOption<'a>>,
    /// The program inside and its arguments. Empty when the line does not say.
    pub inside: &'a [String],
}

#[derive(Debug, PartialEq, Eq)]
pub struct JailOption<'a> {
    name: &'a str,
    value: Option<&'a str>,
    /// The words of the command that are this option: one, or two with the value apart.
    pub words: std::ops::Range<usize>,
}

pub fn is_jail(program: &str) -> bool {
    program
        .rsplit('/')
        .next()
        .is_some_and(|name| JAILS.contains(&name))
}

/// `None`: not a jail, or not understood.
pub fn read(command: &[String]) -> Option<Line<'_>> {
    if !is_jail(command.first()?) {
        return None;
    }
    // The jail looks for this word before it looks at any other.
    let end = separator(command);
    let mut options = Vec::new();
    let mut at = 1;
    while at < end {
        let word = command[at].as_str();
        let Some(option) = word.strip_prefix("--") else {
            // A word that is no option is the program, and everything after it is its own.
            let inside = (!word.starts_with('-')).then(|| &command[at..])?;
            return Some(Line { options, inside });
        };
        let (name, attached) = match option.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (option, None),
        };
        let is_in = |names: &str, name: &str| names.split_whitespace().any(|one| one == name);
        let (value, words) = if is_in(WITH_VALUE, name) && attached.is_none() {
            let value = command[..end].get(at + 1)?;
            (Some(value.as_str()), at..at + 2)
        } else if is_in(WITH_VALUE, name) || is_in(ALONE, name.strip_prefix("no-").unwrap_or(name))
        {
            (attached, at..at + 1)
        } else {
            return None;
        };
        at = words.end;
        options.push(JailOption { name, value, words });
    }
    Some(Line {
        options,
        inside: command.get(end + 1..).unwrap_or_default(),
    })
}

fn separator(command: &[String]) -> usize {
    command
        .iter()
        .position(|word| word == "--")
        .unwrap_or(command.len())
}

/// The command as an approval knows it: without what this run picked for itself.
pub fn identity(command: &[String]) -> Vec<String> {
    let mut identity = command.to_vec();
    let options = read(command).map(|line| line.options).unwrap_or_default();
    for option in options {
        if !PER_RUN.contains(&option.name) {
            continue;
        }
        let last = option.words.end - 1;
        identity[last] = if option.words.len() == 2 {
            "…".to_owned()
        } else {
            format!("--{}=…", option.name)
        };
    }
    identity
}

/// Where a jail sends one secret.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Sent {
    pub id: Id,
    pub hosts: Vec<String>,
    /// The program inside gets the value too: another variable has it, which the jail was
    /// not told to keep.
    pub leaks: bool,
}

/// Each secret the jail is told to send, and the hosts it may go to. `environ` has the
/// references, as azukari got them.
pub fn sends(command: &[String], environ: &[OsString]) -> Vec<Sent> {
    let held = references(environ);
    let bindings: Vec<(&str, &str)> = bindings(command)
        .into_iter()
        .filter_map(|text| text.split_once('='))
        .collect();
    let is_kept = |variable: &[u8]| bindings.iter().any(|(one, _)| one.as_bytes() == variable);
    bindings
        .iter()
        .filter_map(|(variable, hosts)| {
            let (_, id) = held.iter().find(|(one, _)| *one == variable.as_bytes())?;
            Some(Sent {
                id: id.clone(),
                hosts: crate::secret::hosts(hosts.split('?').next().unwrap_or_default()),
                leaks: held.iter().any(|(one, other)| other == id && !is_kept(one)),
            })
        })
        .collect()
}

/// Each variable that holds a reference.
fn references(environ: &[OsString]) -> Vec<(&[u8], Id)> {
    environ
        .iter()
        .filter_map(|entry| {
            let entry = entry.as_bytes();
            let end = entry.iter().position(|byte| *byte == b'=')?;
            let id = reference::parse_bytes(&entry[end + 1..]).ok()?.id().clone();
            Some((&entry[..end], id))
        })
        .collect()
}

/// The secrets the command can start without: `optional` variables hold them, and no
/// `needed` one does.
pub fn held(environ: &[OsString], optional: &[OsString], needed: &[OsString]) -> Vec<Id> {
    let all = references(environ);
    let held_by = |names: &[OsString], id: &Id| {
        all.iter().any(|(variable, other)| {
            other == id && names.iter().any(|name| name.as_bytes() == *variable)
        })
    };
    let mut found: Vec<Id> = Vec::new();
    for (_, id) in &all {
        if !found.contains(id) && held_by(optional, id) && !held_by(needed, id) {
            found.push(id.clone());
        }
    }
    found
}

/// What each `--secret` says.
fn bindings(command: &[String]) -> Vec<&str> {
    if let Some(line) = read(command) {
        let secrets = line
            .options
            .iter()
            .filter(|option| SECRETS.contains(&option.name));
        return secrets.filter_map(|option| option.value).collect();
    }
    if !command.first().is_some_and(|program| is_jail(program)) {
        return Vec::new();
    }
    // A jail's, and not understood: whatever looks like one. A warning too many is better
    // than one missed.
    let words = &command[..separator(command)];
    let after = |at: usize| words.get(at + 1).map(String::as_str);
    words
        .iter()
        .enumerate()
        .filter_map(|(at, word)| {
            let option = word.strip_prefix("--")?;
            let (name, attached) = match option.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (option, None),
            };
            SECRETS
                .contains(&name)
                .then(|| attached.or_else(|| after(at)))?
        })
        .collect()
}

#[cfg(test)]
#[path = "jail_tests.rs"]
mod tests;
