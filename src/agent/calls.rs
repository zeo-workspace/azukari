//! What each call asks for, turned into the broker's words and back.

use super::broker::{Broker, Request};
use super::manage::{Edit, New};
use super::peer::{Peer, SeatKind};
use super::seat::{Seat, Seats};
use super::server::{Agent, Waiting};
use super::window::Prompter;
use super::wire::{Call, Reply, WireAnswer, WireApproval, WireOpen, WireStatus};
use crate::reference::{self, Reference};
use std::sync::PoisonError;
use std::sync::mpsc::channel;

impl<P: Prompter> Agent<P> {
    /// A call that came over a seat: everything but handing out values.
    pub(super) fn serve_seat(&self, seat: &Seat, call: Call, peer: &Peer) -> Reply {
        let started = super::server::boot_time();
        let op = call.name();
        let reply = match call {
            Call::Prove { password, all } => {
                let proved = self.broker.prove(peer, &password);
                if proved == Ok(true) {
                    seat.proved(all);
                }
                done(proved)
            }
            Call::Release { .. } | Call::Attach => not_understood(),
            other => self.call(other, peer),
        };
        self.log_request(op, &reply, started);
        reply
    }

    pub(super) fn call(&self, call: Call, peer: &Peer) -> Reply {
        match call {
            Call::Release { refs } => match parse_all(&refs) {
                Some(references) => self.release(Request {
                    peer: peer.clone(),
                    references,
                }),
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
            Call::Add { secrets } => {
                let new = secrets
                    .into_iter()
                    .map(|one| New {
                        home: one.home,
                        details: one.details,
                        value: one.value,
                    })
                    .collect();
                match self.broker.add(peer, new) {
                    Ok(Some(stored)) => Reply::Stored(stored),
                    Ok(None) => Reply::Done(false),
                    Err(detail) => refused("failed", &detail),
                }
            }
            Call::Edit {
                id,
                changes,
                home,
                new_value,
            } => done(self.broker.edit(
                peer,
                &Edit {
                    id,
                    changes,
                    home,
                    new_value,
                },
            )),
            Call::Remove { id } => done(self.broker.remove(peer, &id)),
            Call::List { if_open } => match self.broker.list(peer, if_open) {
                Ok(Some(listing)) => Reply::Listing {
                    places: listing.places,
                    secrets: listing.secrets,
                },
                Ok(None) if if_open => refused("safe_closed", "the safe is closed"),
                Ok(None) => Reply::Done(false),
                Err(detail) => refused("failed", &detail),
            },
            Call::Was { old, homes } => match self.broker.once_was(peer, &old, homes) {
                Ok(known) => Reply::Was(known),
                Err(detail) => refused("failed", &detail),
            },
            Call::Create { password, homes } => done(self.broker.create(peer, password, homes)),
            Call::Open => done(self.broker.open(peer)),
            Call::Attach => match peer.seat {
                // It proves itself with its first call.
                Some(SeatKind::Interface) => Reply::Done(true),
                Some(SeatKind::Application { .. }) => done(Broker::<Seats<P>>::attach(peer)),
                None => not_understood(),
            },
            Call::Prove { .. } => not_understood(),
            Call::Status => Reply::Status(self.status()),
        }
    }

    fn status(&self) -> WireStatus {
        let status = self.broker.status();
        WireStatus {
            open: status.open,
            secrets: status.secrets,
            places: status
                .places
                .into_iter()
                .map(|(name, left)| WireOpen {
                    name,
                    closes_in_s: left.as_secs(),
                })
                .collect(),
            approvals: status
                .active
                .into_iter()
                .map(|(one, name)| WireApproval {
                    id: one.id,
                    name,
                    session: one.session_name,
                    folder: one.folder,
                    command: one.command,
                    left_s: one.left.as_secs(),
                })
                .collect(),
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

pub(super) fn refused(code: &str, detail: &str) -> Reply {
    Reply::Refused {
        code: code.to_owned(),
        detail: detail.to_owned(),
    }
}

pub(super) fn not_understood() -> Reply {
    refused("bad_request", "not understood")
}
