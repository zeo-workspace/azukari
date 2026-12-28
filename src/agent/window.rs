//! What the operator is asked, whoever shows it: a window, a terminal or a program that
//! stands in for them.

use super::jail;
use super::language::Language;
use super::peer::{Peer, Process};
use super::unpinned::unpinned;
use super::warning::{Warning, Why};
use super::words::{self, Texts};
use crate::reference::Id;
use crate::safe::ring::Place;
use crate::secret::{Details, Difference, Policy};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use zeroize::Zeroizing;

/// One row: a secret, and the command that wants it.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Item {
    pub id: Id,
    /// What the operator called it.
    pub title: String,
    pub variable: String,
    /// `cloudflare · example.com`.
    pub about: String,
    /// The compartment it is kept in.
    pub place: String,
    /// It is the one for every project, whatever its name says.
    pub shared: bool,
    /// Whole, as it runs.
    pub command: String,
    /// The same for a jail, whose options are many and hide what matters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jailed: Option<Jailed>,
    /// Whether the command starts when this one is left out and it gets another. `None` when
    /// that is not for azukari to say: the value is printed, to a program that runs already.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts_without: Option<bool>,
    pub policy: Policy,
    /// Reasons to look twice. A row with one starts unticked.
    pub warnings: Vec<Warning>,
}

impl Item {
    pub fn new(peer: &Peer, id: &Id, details: &Details, place: &Place, policy: Policy) -> Self {
        let purpose = &peer.purpose;
        // The files that run, not the word that was typed.
        let mut command: Vec<String> = purpose
            .interpreter
            .iter()
            .chain([&purpose.program])
            .map(|file| file.display().to_string())
            .collect();
        command.extend(peer.command.iter().skip(1).cloned());

        let mut warnings = Vec::new();
        if !place.covers(&purpose.folder) {
            warnings.push(Why::OtherFolder {
                place: place.name.clone(),
            });
        }
        let hosts = peer.unexpected_hosts(id, &details.hosts);
        if !hosts.is_empty() {
            warnings.push(Why::OtherHosts {
                hosts,
                own: details.hosts.clone(),
            });
        }
        let inside = jail::read(&peer.command).map(|line| line.inside);
        if let Some(package) = unpinned(inside.unwrap_or(&peer.command)) {
            warnings.push(Why::NoVersion { package });
        }
        if !purpose.loaders.is_empty() {
            warnings.push(Why::OtherCode {
                variables: purpose.loaders.clone(),
            });
        }
        Self {
            id: id.clone(),
            title: details.title().to_owned(),
            variable: details.variable.clone(),
            about: details.about(),
            place: place.name.clone(),
            shared: place.shared,
            command: command.join(" "),
            jailed: Jailed::new(peer, id),
            starts_without: purpose.handed.then(|| peer.optional.contains(id)),
            policy,
            warnings: warnings.into_iter().map(Warning::from).collect(),
        }
    }

    /// What runs in the end.
    pub fn runs(&self) -> &str {
        self.jailed
            .as_ref()
            .map_or(&self.command, |jailed| &jailed.runs)
    }
}

/// A jail's command line in the order a person needs it.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Jailed {
    /// The program inside, with its arguments.
    pub runs: String,
    /// The file the jail runs from.
    pub jail: String,
    /// Where the jail sends the value, which it keeps from the program inside. None: the
    /// program gets the value.
    pub hosts: Vec<String>,
    /// The jail's own options, each with its value.
    pub options: Vec<String>,
}

impl Jailed {
    /// `None` for what is shown whole: another command, a line azukari does not understand,
    /// and a jail that is not the file it is called by.
    fn new(peer: &Peer, id: &Id) -> Option<Self> {
        let purpose = &peer.purpose;
        let jail = purpose.program.display().to_string();
        if !purpose.handed || purpose.interpreter.is_some() || !jail::is_jail(&jail) {
            return None;
        }
        let line = jail::read(&peer.command)?;
        if line.inside.is_empty() {
            return None;
        }
        let sent = || peer.sends.iter().filter(|sent| sent.id == *id);
        let hosts = if sent().any(|sent| sent.leaks) {
            Vec::new()
        } else {
            sent().flat_map(|sent| sent.hosts.clone()).collect()
        };
        Some(Self {
            runs: line.inside.join(" "),
            jail,
            hosts,
            options: line
                .options
                .iter()
                .map(|option| peer.command[option.words.clone()].join(" "))
                .collect(),
        })
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Question {
    pub session: Process,
    pub program: String,
    /// Where the commands run; the first one, when they are several.
    pub folder: String,
    pub items: Vec<Item>,
    /// Every folder, when there is more than one: each has a tick of its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<AskingFolder>,
}

/// One of the folders a question is about.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct AskingFolder {
    pub folder: String,
    /// The positions in `Question::items` of what is asked for in it.
    pub items: Vec<usize>,
}

impl Question {
    /// The folders that ask for an item, when they are not all of them.
    pub fn only_in(&self, item: usize) -> Vec<&str> {
        let mut asking: Vec<&str> = self
            .folders
            .iter()
            .filter(|one| one.items.contains(&item))
            .map(|one| one.folder.as_str())
            .collect();
        if asking.len() == self.folders.len() {
            asking.clear();
        }
        asking
    }

    /// How many items these ticks release: an item ticked for no ticked folder is not one.
    pub fn chosen(&self, items: &[bool], folders: &[bool]) -> usize {
        let is_for_one = |item: usize| {
            let mut asking = self.folders.iter().zip(folders);
            self.folders.is_empty() || asking.any(|(one, on)| *on && one.items.contains(&item))
        };
        let ticked = items.iter().enumerate();
        ticked.filter(|(at, on)| **on && is_for_one(*at)).count()
    }

    /// Whether how long it lasts is a choice: what is asked about every time does not last.
    pub fn can_last(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item.policy, Policy::Session | Policy::Project))
    }
}

/// A change to what is stored, before it is made.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Change {
    pub session: Process,
    /// The program that wants it.
    pub program: String,
    /// `Remove Cloudflare token?`
    pub title: String,
    pub lines: Vec<String>,
    /// The word on the button.
    pub action: String,
    /// The secret, when removing it is the change: for an application that says the above in
    /// its operator's language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removes: Option<Box<Removed>>,
    /// The same when it is another change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edits: Option<Edits>,
}

impl Change {
    pub fn removing(peer: &Peer, removed: Removed) -> Self {
        let texts = words::removal(&removed, Language::English);
        Self {
            removes: Some(Box::new(removed)),
            ..Self::saying(peer, texts)
        }
    }

    pub fn editing(peer: &Peer, edits: Edits) -> Self {
        let texts = words::edit(&edits, Language::English);
        Self {
            edits: Some(edits),
            ..Self::saying(peer, texts)
        }
    }

    fn saying(peer: &Peer, texts: Texts) -> Self {
        Self {
            session: peer.session,
            program: peer.session_name.clone(),
            title: texts.title,
            lines: texts.lines,
            action: texts.action,
            removes: None,
            edits: None,
        }
    }

    pub fn texts(&self, language: Language) -> Texts {
        match (&self.removes, &self.edits) {
            (Some(removed), _) => words::removal(removed, language),
            (None, Some(edits)) => words::edit(edits, language),
            (None, None) => Texts {
                title: self.title.clone(),
                lines: self.lines.clone(),
                action: self.action.clone(),
            },
        }
    }
}

/// New contents for some fields of a secret.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Edits {
    pub name: String,
    pub fields: Vec<Difference>,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Removed {
    pub name: String,
    pub about: String,
    pub reference: String,
    pub place: String,
    pub shared: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Once,
    Session,
    Hour,
}

impl Scope {
    /// Anything but the two that last is the one that does not.
    pub fn of(word: &str) -> Self {
        match word {
            "session" => Self::Session,
            "hour" => Self::Hour,
            _ => Self::Once,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Decision {
    /// Positions in `Question::items`.
    pub released: Vec<usize>,
    /// Positions in `Question::folders`. `None` when the question has none.
    pub folders: Option<Vec<usize>>,
    pub scope: Scope,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PasswordFor {
    Create,
    Open {
        wrong: Option<u8>,
        folders: Vec<PathBuf>,
        /// What it is for, as far as that is known before the safe is open.
        names: Vec<String>,
        /// The projects that get a safe of their own.
        new_projects: Vec<PathBuf>,
        /// The application that the password also lets show its own questions, as `Attach`.
        attaches: Option<String>,
    },
    /// Again, although the safe is open, for secrets that are asked about that way.
    Release {
        names: Vec<String>,
    },
    NewValue {
        name: String,
    },
    /// To let this program answer, from then on, what its own commands ask for.
    Attach {
        program: String,
        wrong: Option<u8>,
    },
}

/// Asks the operator. `Ok(None)` is a no: cancelled, closed or not answered in time.
/// `Err` means nobody could be asked.
pub trait Prompter: Send + Sync {
    /// `session` is of whoever made the password necessary.
    fn password(
        &self,
        session: Process,
        what: &PasswordFor,
    ) -> Result<Option<Zeroizing<String>>, String>;
    fn approve(&self, question: &Question) -> Result<Option<Decision>, String>;
    fn confirm(&self, change: &Change) -> Result<bool, String>;

    /// Whether whoever shows the questions of this session can show one about several folders.
    fn joins_folders(&self, _: Process) -> bool {
        true
    }
    /// The application that waits to show the questions of this session, until the password
    /// lets it. `None`: nobody waits, or somebody shows them already.
    fn waiting(&self, _: Process) -> Option<String> {
        None
    }
    /// The operator gave the password for that.
    fn admit(&self, _: Process) {}
    /// The operator did not.
    fn dismiss(&self, _: Process) {}
}
