//! The variables a command line names, for the command azukari starts.

use super::UsageError;
use crate::reference::is_variable;
use std::ffi::OsString;

/// The names given with `--env`, `--optional` and `--fd`, each at most once across them.
#[derive(Default)]
pub(super) struct Names {
    /// The optional ones too.
    pub env: Vec<OsString>,
    pub optional: Vec<OsString>,
    pub fds: Vec<OsString>,
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Env,
    Optional,
    Fd,
}

impl Names {
    pub fn add(&mut self, kind: Kind, (arg, name): (usize, OsString)) -> Result<(), UsageError> {
        if !name.to_str().is_some_and(is_variable) {
            return Err(UsageError::BadName { arg });
        }
        if self.env.contains(&name) || self.fds.contains(&name) {
            return Err(UsageError::DuplicateName { arg });
        }
        match kind {
            Kind::Env => self.env.push(name),
            Kind::Optional => {
                self.optional.push(name.clone());
                self.env.push(name);
            }
            Kind::Fd => self.fds.push(name),
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "names_tests.rs"]
mod tests;
