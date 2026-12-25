//! One secret for one asker: given, refused, or worth a question.

use super::broker::{Answer, State};
use super::grants::Now;
use super::peer::Peer;
use super::vault::Found;
use crate::reference::Id;
use crate::safe::compartment::Rule;
use crate::safe::ring::Place;
use crate::secret::{Details, Policy};
use keepass::db::Times;
use sha2::{Digest, Sha256};

pub enum Weighed {
    Answer(Answer),
    /// It exists, and its compartment is not open.
    Closed,
    Ask(Box<Details>, Place, Policy),
}

pub fn weigh(state: &State, peer: &Peer, id: &Id, now: Now) -> Weighed {
    let (details, place) = match state.vault.find(id) {
        Found::Nothing => return Weighed::Answer(Answer::Absent),
        Found::Many(count) => return Weighed::Answer(Answer::Many(count)),
        Found::Closed => return Weighed::Closed,
        Found::One(details, place) => (details, place),
    };
    let own = brought(state, peer, id);
    if !own
        && let Some(day) = details
            .expires
            .filter(|_| details.has_expired(Times::now()))
    {
        return Weighed::Answer(Answer::Failed(format!(
            "{} expired on {day}; store the new value with azukari edit --new-value",
            details.title()
        )));
    }
    let policy = policy_for(peer, id, &details, &place);
    let allowed = own
        || match policy {
            Policy::Each | Policy::EachPassword => false,
            Policy::Session => state.grants.allows(peer, id, now),
            Policy::Project => {
                state.grants.allows(peer, id, now) || state.vault.is_approved(&rule(peer, id))
            }
        };
    if allowed {
        let value = state.vault.value(id);
        return Weighed::Answer(value.map_or(Answer::Absent, Answer::Value));
    }
    if state.grants.just_refused(peer, id, now) {
        return Weighed::Answer(Answer::Denied);
    }
    Weighed::Ask(details, place, policy)
}

/// Whether this process gave azukari the value itself, a moment ago.
fn brought(state: &State, peer: &Peer, id: &Id) -> bool {
    state
        .created
        .iter()
        .filter(|one| one.process == peer.process && one.id == *id)
        .any(|one| {
            let value = state.vault.value(id);
            value.is_some_and(|value| hash(&value) == one.hash)
        })
}

pub fn hash(value: &[u8]) -> [u8; 32] {
    Sha256::digest(value).into()
}

/// The secret's own policy, or a stricter one when this request is not what it was kept for.
fn policy_for(peer: &Peer, id: &Id, details: &Details, place: &Place) -> Policy {
    let purpose = &peer.purpose;
    if !place.covers(&purpose.folder) || !peer.unexpected_hosts(id, &details.hosts).is_empty() {
        return details.policy.max(Policy::Each);
    }
    // Remembered for good only when azukari itself starts what was approved.
    if !purpose.handed {
        return details.policy.max(Policy::Session);
    }
    details.policy
}

pub fn rule(peer: &Peer, id: &Id) -> Rule {
    Rule {
        folder: peer.purpose.folder.display().to_string(),
        program: peer.purpose.program.display().to_string(),
        interpreter: peer
            .purpose
            .interpreter
            .as_ref()
            .map(|file| file.display().to_string()),
        command: peer.purpose.identity.clone(),
        environment: peer.purpose.environment.clone(),
        secret: id.clone(),
    }
}
