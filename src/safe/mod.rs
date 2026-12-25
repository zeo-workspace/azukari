//! The safes: `KeePass` files (`.kdbx`), so that `KeePassXC` opens and edits them and
//! azukari owns no format of its own.
//!
//! ```text
//! ~/.local/share/azukari/
//!   agents.kdbx              the ring: the operator's password opens it (ring.rs)
//!   compartments/<id>.kdbx   one per project, one shared, one index
//! ```
//!
//! Each compartment has a random key of its own, kept in the ring. The password opens the
//! ring for a moment, azukari takes the keys of what was asked for, and forgets the ring:
//! one project open does not mean every key within reach. The index says what exists, with
//! no values, so listing opens nothing else.

mod compare;
pub mod compartment;
#[cfg(test)]
mod damaged_tests;
mod file;
mod header;
pub mod index;
pub mod ring;

use std::fmt;

/// The group azukari keeps its own entries under.
const OWN_GROUP: &str = "azukari";

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SafeError {
    NotFound,
    AlreadyExists,
    NotASafe,
    /// KDBX 3: readable, but the crate cannot write it back.
    OldFormat,
    Unsupported(&'static str),
    Damaged(&'static str),
    WrongPassword,
    /// Somebody else (`KeePassXC`) saved the file since it was opened.
    ChangedOnDisk,
    /// The copy did not read back as what was saved.
    NotVerified,
    /// The secret is not in this safe any more.
    Gone,
    Io(String),
    Other(String),
}

impl fmt::Display for SafeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("there is no safe yet; create one with azukari init"),
            Self::AlreadyExists => f.write_str("the safe already exists"),
            Self::NotASafe => f.write_str("the file is not a KeePass file"),
            Self::OldFormat => f.write_str(
                "the file is in the older KDBX 3 format; in KeePassXC, Database Security, \
                 choose KDBX 4 and save",
            ),
            Self::Unsupported(what) | Self::Damaged(what) => write!(f, "{what}"),
            Self::WrongPassword => f.write_str("wrong password"),
            Self::ChangedOnDisk => {
                f.write_str("the safe was changed by another program; try again")
            }
            Self::NotVerified => {
                f.write_str("the new copy did not read back equal; the safe was not changed")
            }
            Self::Gone => f.write_str("the secret is not there any more"),
            Self::Io(detail) | Self::Other(detail) => f.write_str(detail),
        }
    }
}

fn io(error: &std::io::Error) -> SafeError {
    SafeError::Io(error.to_string())
}
