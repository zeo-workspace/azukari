//! What the operator changes: storing, editing, moving and removing.
//!
//! Any program of the user can ask for these, so none is taken at its word. Adding harms
//! nothing already stored and is not asked about. Changing what exists is: a window says
//! what would change, because a looser policy or another host is a way to a value.

use super::broker::{Broker, Created, said};
use super::peer::Peer;
use super::unlock::around;
use super::vault::{Found, Wanted};
use super::weigh::hash;
use super::window::{Change, PasswordFor, Prompter, Removed};
use super::wire::{WirePlace, WireSecret};
use crate::reference::Id;
use crate::safe::ring::Place;
use crate::secret::{Changes, Details, Home, differences};
use keepass::db::Times;
use zeroize::Zeroizing;

/// A secret to store. `value: None` asks the operator for it.
pub struct New {
    pub home: Home,
    pub details: Details,
    pub value: Option<Zeroizing<String>>,
}

impl std::fmt::Debug for New {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The value would be printed: `Zeroizing` shows what it holds.
        write!(f, "New({} in {:?})", self.details.variable, self.home)
    }
}

/// What to change about a secret.
#[derive(Debug)]
pub struct Edit {
    pub id: Id,
    pub changes: Changes,
    /// Move it to another safe.
    pub home: Option<Home>,
    /// Ask the operator for a new value.
    pub new_value: bool,
}

impl<P: Prompter> Broker<P> {
    /// Stores values, with one password for all of them. The ID of each, and whether it is
    /// new: the same value for the same variable in the same place is the secret already
    /// there. `None`: the operator cancelled.
    pub fn add(&self, peer: &Peer, new: Vec<New>) -> Result<Option<Vec<(Id, bool)>>, String> {
        for one in &new {
            one.details.check()?;
        }
        let _asking = self.ask_alone();
        let wanted = Wanted {
            homes: new.iter().map(|one| one.home.clone()).collect(),
            ..around(peer)
        };
        if !self.ensure_open(peer.session, &wanted)? {
            return Ok(None);
        }
        let mut stored = Vec::with_capacity(new.len());
        for one in new {
            let value = match one.value {
                Some(value) => value,
                None => match self.ask_value(peer, one.details.title())? {
                    Some(value) => value,
                    None => return Ok(None),
                },
            };
            if value.is_empty() {
                return Err("an empty value is not stored".to_owned());
            }
            let mut state = self.state();
            let (id, is_new) = state
                .vault
                .add(&one.home, &one.details, &value)
                .map_err(|e| said(&e))?;
            state.created.push(Created {
                process: peer.process,
                id: id.clone(),
                hash: hash(value.as_bytes()),
            });
            stored.push((id, is_new));
        }
        Ok(Some(stored))
    }

    /// `Ok(false)`: the operator said no.
    pub fn edit(&self, peer: &Peer, edit: &Edit) -> Result<bool, String> {
        let _asking = self.ask_alone();
        let Some((old, place)) = self.for_change(peer, &edit.id, edit.home.clone())? else {
            return Ok(false);
        };
        let mut new = old.clone();
        edit.changes.apply(&mut new);
        new.check()?;
        let mut lines = differences(&old, &new);
        if let Some(home) = &edit.home {
            let to = self.state().vault.place(home).map_err(|e| said(&e))?;
            if to.id != place.id {
                lines.push(format!("Safe: {} → {}", place.name, to.name));
            }
        }
        if lines.is_empty() && !edit.new_value {
            return Ok(true);
        }
        self.introduce(peer.session)?;
        // Typing the new value is an answer in itself; the other changes still need one.
        if !lines.is_empty()
            && !self.prompter.confirm(&Change {
                session: peer.session,
                program: peer.session_name.clone(),
                title: format!("Change {}?", old.title()),
                lines,
                action: "Change".to_owned(),
                removes: None,
            })?
        {
            return Ok(false);
        }
        let value = if edit.new_value {
            match self.ask_value(peer, new.title())? {
                Some(value) => Some(value),
                None => return Ok(false),
            }
        } else {
            None
        };
        let mut state = self.state();
        let text = value.as_ref().map(|value| value.as_str());
        if new != old || text.is_some() {
            state
                .vault
                .edit(&edit.id, &new, text)
                .map_err(|e| said(&e))?;
        }
        if let Some(home) = &edit.home {
            state.vault.relocate(&edit.id, home).map_err(|e| said(&e))?;
        }
        Ok(true)
    }

    /// `Ok(false)`: the operator said no.
    pub fn remove(&self, peer: &Peer, id: &Id) -> Result<bool, String> {
        let _asking = self.ask_alone();
        let Some((details, place)) = self.for_change(peer, id, None)? else {
            return Ok(false);
        };
        let removed = Removed {
            name: details.title().to_owned(),
            about: details.about(),
            reference: format!("[azukari:{}:{id}]", details.variable),
            place: place.name.clone(),
            shared: place.shared,
        };
        let mut lines = vec![
            removed.reference.clone(),
            format!("Safe: {}", removed.place),
            "Whatever refers to it stops working. It stays in the safe's recycle bin until \
             you empty that in KeePassXC."
                .to_owned(),
        ];
        if !removed.about.is_empty() {
            lines.insert(0, removed.about.clone());
        }
        self.introduce(peer.session)?;
        let yes = self.prompter.confirm(&Change {
            session: peer.session,
            program: peer.session_name.clone(),
            title: format!("Remove {}?", removed.name),
            lines,
            action: "Remove".to_owned(),
            removes: Some(removed),
        })?;
        if yes {
            self.state().vault.remove(id).map_err(|e| said(&e))?;
        }
        Ok(yes)
    }

    /// Every secret, without values, and every place. Opens the index if it is closed.
    /// `None`: the operator cancelled, or it is closed and only `if_open` was asked for.
    pub fn list(&self, peer: &Peer, if_open: bool) -> Result<Option<Listing>, String> {
        // One that asks nothing does not wait for the question on the screen either.
        let _asking = (!if_open).then(|| self.ask_alone());
        let open = if if_open {
            self.has_open(&Wanted::default())?
        } else {
            self.ensure_open(peer.session, &around(peer))?
        };
        if !open {
            return Ok(None);
        }
        let state = self.state();
        let Some(index) = state.vault.index() else {
            return Err("the safe was closed meanwhile".to_owned());
        };
        let here = index
            .project_of(&peer.purpose.folder)
            .map(|place| place.id.clone());
        let now = Times::now();
        let has_place = |id: &Id| state.vault.open_places().any(|(place, _)| place.id == *id);
        Ok(Some(Listing {
            places: index
                .places()
                .iter()
                .map(|place| WirePlace {
                    place: place.clone(),
                    open: has_place(&place.id),
                    here: here.as_ref() == Some(&place.id),
                })
                .collect(),
            secrets: index
                .secrets()
                .iter()
                .map(|listed| WireSecret {
                    id: listed.id.clone(),
                    place: listed.place.clone(),
                    details: listed.details.clone(),
                    expired: listed.details.has_expired(now),
                    value_since_s: listed.value_since,
                })
                .collect(),
        }))
    }

    /// The secret that had each `secret://` reference. `homes` is where the others are about
    /// to be stored, so that one password is enough for both.
    pub fn once_was(
        &self,
        peer: &Peer,
        old: &[String],
        homes: Vec<Home>,
    ) -> Result<Vec<Option<(Id, String)>>, String> {
        let _asking = self.ask_alone();
        let wanted = Wanted {
            homes,
            ..around(peer)
        };
        if !self.ensure_open(peer.session, &wanted)? {
            return Err("the window was cancelled".to_owned());
        }
        let state = self.state();
        Ok(old
            .iter()
            .map(|old| {
                let listed = state.vault.once_was(old)?;
                Some((listed.id.clone(), listed.details.variable.clone()))
            })
            .collect())
    }

    /// What a change starts from, with its compartment open. `None`: cancelled.
    fn for_change(
        &self,
        peer: &Peer,
        id: &Id,
        home: Option<Home>,
    ) -> Result<Option<(Details, Place)>, String> {
        let wanted = Wanted {
            ids: vec![id.clone()],
            homes: home.into_iter().collect(),
            ..Wanted::default()
        };
        if !self.ensure_open(peer.session, &wanted)? {
            return Ok(None);
        }
        match self.state().vault.find(id) {
            Found::One(details, place) => Ok(Some((*details, place))),
            Found::Nothing => Err("there is no such secret".to_owned()),
            Found::Many(count) => Err(format!(
                "{count} entries have this ID; delete the copies in KeePassXC"
            )),
            Found::Closed => Err("the safe was closed meanwhile".to_owned()),
        }
    }

    fn ask_value(&self, peer: &Peer, name: &str) -> Result<Option<Zeroizing<String>>, String> {
        let what = PasswordFor::NewValue {
            name: name.to_owned(),
        };
        self.prompter.password(peer.session, &what)
    }
}

#[derive(Debug)]
pub struct Listing {
    pub places: Vec<WirePlace>,
    pub secrets: Vec<WireSecret>,
}

#[cfg(test)]
#[path = "manage_tests.rs"]
mod tests;
