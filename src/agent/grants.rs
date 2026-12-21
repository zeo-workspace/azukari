//! What the operator already said yes to, and for how long.
//!
//! A grant is for one secret, one session and one purpose (folder, program, command line,
//! code-loading variables). Anything different asks again. Time is boot time, which keeps
//! counting while the machine sleeps.

use super::peer::{Peer, Process, Purpose};
use crate::reference::Reference;
use std::time::Duration;

/// The longest a session's approval lasts, however long the session does.
pub const SESSION: Duration = Duration::from_hours(8);
pub const HOUR: Duration = Duration::from_hours(1);
/// After a "no", the same question is not asked again for this long: a client that keeps
/// retrying must not turn into a stream of windows until one is approved by tiredness.
pub const COOLDOWN: Duration = Duration::from_secs(30);

/// Boot time, as the agent reads it. A parameter everywhere, so tests set it.
pub type Now = Duration;

#[derive(Clone, PartialEq, Eq, Debug)]
struct Key {
    session: Process,
    purpose: Purpose,
    reference: Reference,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Active {
    pub reference: Reference,
    pub session_name: String,
    pub folder: String,
    pub command: String,
    pub left: Duration,
}

#[derive(Debug, Default)]
pub struct Grants {
    given: Vec<(Key, String, Now)>,
    refused: Vec<(Key, Now)>,
}

impl Grants {
    pub fn give(&mut self, peer: &Peer, reference: &Reference, lasts: Duration, now: Now) {
        let key = key(peer, reference);
        self.refused.retain(|(known, _)| *known != key);
        self.given.retain(|(known, _, _)| *known != key);
        self.given
            .push((key, peer.session_name.clone(), now + lasts));
    }

    pub fn refuse(&mut self, peer: &Peer, reference: &Reference, now: Now) {
        let key = key(peer, reference);
        self.refused.retain(|(known, _)| *known != key);
        self.refused.push((key, now + COOLDOWN));
    }

    pub fn allows(&self, peer: &Peer, reference: &Reference, now: Now) -> bool {
        let key = key(peer, reference);
        self.given
            .iter()
            .any(|(known, _, until)| *known == key && now < *until)
    }

    pub fn just_refused(&self, peer: &Peer, reference: &Reference, now: Now) -> bool {
        let key = key(peer, reference);
        self.refused
            .iter()
            .any(|(known, until)| *known == key && now < *until)
    }

    /// Drops what expired and what belonged to a session that ended.
    pub fn prune(&mut self, now: Now, alive: impl Fn(Process) -> bool) {
        self.given
            .retain(|(key, _, until)| now < *until && alive(key.session));
        self.refused.retain(|(_, until)| now < *until);
    }

    pub fn active(&self, now: Now) -> Vec<Active> {
        self.given
            .iter()
            .filter(|(_, _, until)| now < *until)
            .map(|(key, name, until)| Active {
                reference: key.reference.clone(),
                session_name: name.clone(),
                folder: key.purpose.folder.display().to_string(),
                command: key.purpose.command.join(" "),
                left: until.saturating_sub(now),
            })
            .collect()
    }
}

fn key(peer: &Peer, reference: &Reference) -> Key {
    Key {
        session: peer.session,
        purpose: peer.purpose.clone(),
        reference: reference.clone(),
    }
}

#[cfg(test)]
#[path = "grants_tests.rs"]
mod tests;
