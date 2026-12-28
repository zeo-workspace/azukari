//! The password: who gives it, and what it opens.

use super::broker::{Broker, said};
use super::peer::{Peer, Process, is_started_by_its_session};
use super::vault::Wanted;
use super::window::{PasswordFor, Prompter};
use crate::safe::SafeError;
use crate::secret::Home;
use zeroize::Zeroizing;

const PASSWORD_TRIES: u8 = 3;

impl<P: Prompter> Broker<P> {
    /// `password: None` asks for it. It makes the compartments of `homes` too.
    pub fn create(
        &self,
        peer: &Peer,
        password: Option<Zeroizing<String>>,
        homes: Vec<Home>,
    ) -> Result<bool, String> {
        let _asking = self.ask_alone();
        // Before asking for a password that would not be used.
        if self.state().vault.exists() {
            return Err(said(&SafeError::AlreadyExists));
        }
        let password = match password {
            Some(password) if password.is_empty() => {
                return Err("an empty password protects nothing".to_owned());
            }
            Some(password) => password,
            None => match self.prompter.password(peer.session, &PasswordFor::Create)? {
                Some(password) => password,
                None => return Ok(false),
            },
        };
        let now = (self.now)();
        let wanted = Wanted {
            homes,
            ..Wanted::default()
        };
        self.state()
            .vault
            .create(&password, &wanted, now)
            .map_err(|e| said(&e))?;
        Ok(true)
    }

    /// Opens the index, the shared keys and those of the project `folder` is in.
    pub fn open(&self, peer: &Peer) -> Result<bool, String> {
        let _asking = self.ask_alone();
        self.with_password(peer.session, &around(peer))
    }

    /// Whether the application that started `peer` may wait to show the questions of its own
    /// session. It must have started azukari itself, or a program it runs could ask in its
    /// name. The first question asks the operator for the password that lets it.
    pub fn attach(peer: &Peer) -> Result<bool, String> {
        if !is_started_by_its_session(peer) {
            return Err(format!(
                "only the application itself can attach, and {} did not start this",
                peer.session_name
            ));
        }
        Ok(true)
    }

    /// Before a question of `session`: if an application waits to show it, the password
    /// lets it, and without the password a window asks. An application cannot be trusted
    /// with the password, so a window always asks for that.
    pub(super) fn introduce(&self, session: Process) -> Result<(), String> {
        let Some(program) = self.prompter.waiting(session) else {
            return Ok(());
        };
        let mut wrong = None;
        for tried in 1..=PASSWORD_TRIES {
            let what = PasswordFor::Attach {
                program: program.clone(),
                wrong,
            };
            let Some(password) = self.prompter.password(session, &what)? else {
                break;
            };
            if self
                .state()
                .vault
                .accepts(&password)
                .map_err(|e| said(&e))?
            {
                self.prompter.admit(session);
                return Ok(());
            }
            wrong = Some(PASSWORD_TRIES - tried);
        }
        self.prompter.dismiss(session);
        Ok(())
    }

    /// Whether this is the password. If so, it also opens what `open` does.
    pub fn prove(&self, peer: &Peer, password: &str) -> Result<bool, String> {
        let now = (self.now)();
        match self.state().vault.unlock(password, &around(peer), now) {
            Ok(()) => Ok(true),
            Err(SafeError::WrongPassword) => Ok(false),
            Err(error) => Err(said(&error)),
        }
    }

    /// Asks for the password if something wanted is closed. `Ok(false)`: the operator
    /// cancelled.
    pub(super) fn ensure_open(&self, session: Process, wanted: &Wanted) -> Result<bool, String> {
        Ok(self.has_open(wanted)? || self.with_password(session, wanted)?)
    }

    /// Whether everything wanted is open now, with what `KeePassXC` changed in it.
    pub(super) fn has_open(&self, wanted: &Wanted) -> Result<bool, String> {
        let mut state = self.state();
        self.tidy(&mut state);
        state.vault.refresh().map_err(|e| said(&e))?;
        Ok(!state.vault.lacks(wanted))
    }

    fn with_password(&self, session: Process, wanted: &Wanted) -> Result<bool, String> {
        let (names, new_projects) = {
            let state = self.state();
            if !state.vault.exists() {
                return Err(said(&SafeError::NotFound));
            }
            let listed = wanted
                .ids
                .iter()
                .filter_map(|id| state.vault.index()?.at(id).next());
            let mut names: Vec<_> = listed.map(|one| one.details.title().to_owned()).collect();
            names.sort();
            names.dedup();
            (names, state.vault.new_projects(wanted))
        };
        // One password for both: the first question comes right after it.
        let attaches = self.prompter.waiting(session);
        let mut wrong = None;
        for tried in 1..=PASSWORD_TRIES {
            let what = PasswordFor::Open {
                wrong,
                folders: wanted.folders.clone(),
                names: names.clone(),
                new_projects: new_projects.clone(),
                attaches: attaches.clone(),
            };
            let Some(password) = self.prompter.password(session, &what)? else {
                return Ok(false);
            };
            let now = (self.now)();
            match self.state().vault.unlock(&password, wanted, now) {
                Ok(()) => {
                    if attaches.is_some() {
                        self.prompter.admit(session);
                    }
                    return Ok(true);
                }
                Err(SafeError::WrongPassword) => wrong = Some(PASSWORD_TRIES - tried),
                Err(error) => return Err(said(&error)),
            }
        }
        Ok(false)
    }

    /// Whether the operator typed the password again, to release the secrets of these names.
    pub(super) fn confirm_with_password(
        &self,
        session: Process,
        names: Vec<String>,
    ) -> Result<bool, String> {
        let asked = PasswordFor::Release { names };
        let Some(password) = self.prompter.password(session, &asked)? else {
            return Ok(false);
        };
        self.state().vault.accepts(&password).map_err(|e| said(&e))
    }
}

/// The project `peer` is in, and the shared secrets.
pub(super) fn around(peer: &Peer) -> Wanted {
    Wanted {
        folders: vec![peer.purpose.folder.clone()],
        ..Wanted::default()
    }
}

#[cfg(test)]
#[path = "unlock_tests.rs"]
mod tests;
