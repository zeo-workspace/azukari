//! What the agent holds open: the index, and the compartments the operator's password was
//! typed for. Nothing here asks anybody anything; that is the broker's.
//!
//! The password opens the ring and is forgotten with it. So a second project needs the
//! password again, and what an attacker could take from this process is what is in use, not
//! everything the operator keeps.

use super::grants::Now;
use crate::reference::Id;
use crate::safe::SafeError;
use crate::safe::compartment::{Compartment, Rule};
use crate::safe::index::{Index, Listed};
use crate::safe::ring::{Place, Ring};
use crate::secret::{Details, Home};
use crate::store::SecretValue;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What is open closes by itself after this long.
pub const LASTS: Duration = Duration::from_hours(8);

/// What the password is being typed for.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Wanted {
    pub ids: Vec<Id>,
    /// Whose projects' compartments to open too.
    pub folders: Vec<PathBuf>,
    /// Where something is about to be stored. A project without a compartment gets one.
    pub homes: Vec<Home>,
}

/// What a `Home` means with the compartments there are.
enum Target {
    Place(Id),
    /// The project in this folder has none yet.
    New(PathBuf),
    /// Not in any project.
    Nowhere,
}

/// What the vault knows about one secret.
#[derive(Debug)]
pub enum Found {
    Nothing,
    Many(usize),
    /// It exists, in a compartment that is not open.
    Closed,
    One(Box<Details>, Place),
}

#[derive(Debug)]
struct Open {
    compartment: Compartment,
    until: Now,
}

#[derive(Debug)]
pub struct Vault {
    path: PathBuf,
    index: Option<(Index, Now)>,
    open: Vec<Open>,
}

impl Vault {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            index: None,
            open: Vec::new(),
        }
    }

    pub fn exists(&self) -> bool {
        self.path.symlink_metadata().is_ok()
    }

    pub fn is_open(&self) -> bool {
        self.index.is_some()
    }

    pub fn create(&mut self, password: &str, wanted: &Wanted, now: Now) -> Result<(), SafeError> {
        let ring = Ring::create(&self.path, password)?;
        self.take_from(ring, wanted, now)
    }

    pub fn accepts(&self, password: &str) -> Result<bool, SafeError> {
        Ring::accepts(&self.path, password)
    }

    pub fn close(&mut self) {
        self.index = None;
        self.open.clear();
    }

    /// Closes what ran out of time; whether anything did.
    pub fn tidy(&mut self, now: Now) -> bool {
        let before = self.open.len();
        self.open.retain(|open| now < open.until);
        if self.index.as_ref().is_some_and(|(_, until)| now >= *until) {
            self.close();
            return true;
        }
        self.open.len() != before
    }

    /// Whether the password is needed to say something about these, or to hand them out.
    pub fn lacks(&self, wanted: &Wanted) -> bool {
        let Some(index) = self.index() else {
            return true;
        };
        wanted
            .ids
            .iter()
            .flat_map(|id| index.at(id))
            .any(|listed| self.compartment(&listed.place).is_none())
            || wanted.homes.iter().any(|home| match target(index, home) {
                Target::Place(id) => self.compartment(&id).is_none(),
                Target::New(_) => true,
                Target::Nowhere => false,
            })
    }

    /// The projects that get a compartment with this, as far as is known before it is open.
    pub fn new_projects(&self, wanted: &Wanted) -> Vec<PathBuf> {
        let Some(index) = self.index() else {
            return Vec::new();
        };
        let targets = wanted.homes.iter().map(|home| target(index, home));
        let mut folders: Vec<PathBuf> = targets
            .filter_map(|target| match target {
                Target::New(folder) => Some(folder),
                _ => None,
            })
            .collect();
        folders.sort();
        folders.dedup();
        folders
    }

    pub fn unlock(&mut self, password: &str, wanted: &Wanted, now: Now) -> Result<(), SafeError> {
        let ring = Ring::open(&self.path, password)?;
        self.take_from(ring, wanted, now)
    }

    /// Takes from the ring the keys of what is wanted, and lets the ring go.
    fn take_from(&mut self, mut ring: Ring, wanted: &Wanted, now: Now) -> Result<(), SafeError> {
        let (mut index, _) = ring.index()?;
        index.set_places(ring.places())?;
        // What KeePassXC changed meanwhile, in any compartment: the names are read again,
        // and the compartment is closed unless it is wanted.
        let changed: Vec<Id> = index
            .places()
            .iter()
            .filter(|place| {
                ring.fingerprint(&place.id)
                    .is_ok_and(|print| !index.is_current(&place.id, &print))
            })
            .map(|place| place.id.clone())
            .collect();
        for id in &changed {
            // One that does not open is told about when something in it is asked for.
            if let Ok(compartment) = ring.open_place(id) {
                index.take_in(&compartment)?;
            }
        }
        let mut store_in = Vec::new();
        for home in &wanted.homes {
            match target(&index, home) {
                Target::Place(id) => store_in.push(id),
                Target::New(folder) => {
                    let made = ring.add_project(&folder)?;
                    index.set_places(ring.places())?;
                    index.take_in(&made)?;
                    store_in.push(made.id().clone());
                }
                Target::Nowhere => {}
            }
        }

        let mut needed: Vec<Id> = wanted
            .ids
            .iter()
            .flat_map(|id| index.at(id))
            .map(|listed| listed.place.clone())
            .collect();
        needed.extend(store_in);
        // So that the shared keys, and the next one of the same project, need no password.
        let own = wanted.folders.iter().map(|f| index.project_of(f));
        let handy = std::iter::once(index.shared()).chain(own);
        let handy: Vec<Id> = handy.flatten().map(|p| p.id.clone()).collect();
        let handy = handy.into_iter().map(|id| (id, false));
        for (id, must) in needed.into_iter().map(|id| (id, true)).chain(handy) {
            let until = now + LASTS;
            if let Some(known) = self.open.iter_mut().find(|o| *o.compartment.id() == id) {
                known.until = until;
                continue;
            }
            match ring.open_place(&id) {
                Ok(compartment) => {
                    index.take_in(&compartment)?;
                    self.open.push(Open { compartment, until });
                }
                Err(error) if must => return Err(error),
                Err(_) => {}
            }
        }
        self.index = Some((index, now + LASTS));
        Ok(())
    }

    /// Takes in what `KeePassXC` saved in the open compartments. One that no longer opens is
    /// closed, and the next password says why.
    pub fn refresh(&mut self) -> Result<(), SafeError> {
        let Some((index, _)) = &mut self.index else {
            return Ok(());
        };
        let mut result = Ok(());
        self.open.retain_mut(|open| {
            let taken = open.compartment.refresh().and_then(|changed| {
                if changed {
                    index.take_in(&open.compartment)
                } else {
                    Ok(())
                }
            });
            match taken {
                Ok(()) => true,
                Err(error) => {
                    result = Err(error);
                    false
                }
            }
        });
        result
    }

    pub fn index(&self) -> Option<&Index> {
        self.index.as_ref().map(|(index, _)| index)
    }

    /// Each compartment that is open, and until when.
    pub fn open_places(&self) -> impl Iterator<Item = (&Place, Now)> {
        self.open.iter().filter_map(|open| {
            let place = self.index()?.place(open.compartment.id())?;
            Some((place, open.until))
        })
    }

    pub fn find(&self, id: &Id) -> Found {
        let Some(index) = self.index() else {
            return Found::Closed;
        };
        let listed: Vec<&Listed> = index.at(id).collect();
        let one = match listed.as_slice() {
            [] => return Found::Nothing,
            [one] => *one,
            several => return Found::Many(several.len()),
        };
        let Some(place) = index.place(&one.place) else {
            return Found::Nothing;
        };
        if self.compartment(&place.id).is_none() {
            return Found::Closed;
        }
        Found::One(Box::new(one.details.clone()), place.clone())
    }

    /// The secret that had this `secret://` reference.
    pub fn once_was(&self, old: &str) -> Option<&Listed> {
        self.index()?
            .secrets()
            .iter()
            .find(|listed| listed.details.was.as_deref() == Some(old))
    }

    pub fn value(&self, id: &Id) -> Option<SecretValue> {
        self.holding(id)?.value(id)
    }

    /// Stores a value, or finds the secret that has it already. The compartment must be open.
    pub fn add(
        &mut self,
        home: &Home,
        details: &Details,
        value: &str,
    ) -> Result<(Id, bool), SafeError> {
        let place = self.place_of(home)?;
        let id = self.new_id()?;
        let compartment = self.compartment_mut(&place)?;
        compartment.refresh()?;
        let known = compartment.same(&details.variable, value);
        match known
            .as_ref()
            .map(|known| (known, compartment.details(known)))
        {
            None => compartment.add(&id, details, value)?,
            // What was not said of it before would be lost without a word.
            Some((known, Some(old))) if old.told_by(details) != old => {
                compartment.edit(known, &old.told_by(details), None)?;
            }
            Some(_) => {}
        }
        self.sync(&place)?;
        Ok(known.map_or((id, true), |known| (known, false)))
    }

    pub fn edit(&mut self, id: &Id, new: &Details, value: Option<&str>) -> Result<(), SafeError> {
        let place = self.home_of(id)?;
        self.compartment_mut(&place)?.edit(id, new, value)?;
        self.sync(&place)
    }

    pub fn remove(&mut self, id: &Id) -> Result<(), SafeError> {
        let place = self.home_of(id)?;
        self.compartment_mut(&place)?.retire(id)?;
        self.sync(&place)
    }

    /// Moves a secret to another compartment, with its ID: every reference still works.
    pub fn relocate(&mut self, id: &Id, home: &Home) -> Result<(), SafeError> {
        let (from, to) = (self.home_of(id)?, self.place_of(home)?);
        if from == to {
            return Ok(());
        }
        let source = self.compartment_mut(&from)?;
        source.refresh()?;
        let (Some(details), Some(value)) = (source.details(id), source.value(id)) else {
            return Err(SafeError::Gone);
        };
        let text = std::str::from_utf8(&value)
            .map_err(|_| SafeError::Other("the value is not text".to_owned()))?;
        // First there, then not here: a cut in between leaves two copies, never none.
        self.compartment_mut(&to)?.add(id, &details, text)?;
        self.compartment_mut(&from)?.take_out(id)?;
        self.sync(&from)?;
        self.sync(&to)
    }

    pub fn is_approved(&self, rule: &Rule) -> bool {
        self.holding(&rule.secret)
            .is_some_and(|compartment| compartment.rules().contains(rule))
    }

    /// Returns those that were kept. Each compartment is written once, however many they
    /// are: one yes can be for tens of commands, and all of them wait for this.
    pub fn remember(&mut self, rules: Vec<Rule>) -> Vec<Rule> {
        let mut places: BTreeMap<Id, Vec<Rule>> = BTreeMap::new();
        for rule in rules {
            if let Ok(place) = self.home_of(&rule.secret) {
                places.entry(place).or_default().push(rule);
            }
        }
        let mut kept = Vec::new();
        for (place, rules) in places {
            if self.remember_in(&place, &rules).is_ok() {
                kept.extend(rules);
            }
        }
        kept
    }

    fn remember_in(&mut self, place: &Id, rules: &[Rule]) -> Result<(), SafeError> {
        self.compartment_mut(place)?.remember(rules)?;
        self.sync(place)
    }

    fn sync(&mut self, place: &Id) -> Result<(), SafeError> {
        let (Some((index, _)), Some(open)) = (
            &mut self.index,
            self.open.iter().find(|o| o.compartment.id() == place),
        ) else {
            return Err(closed());
        };
        index.take_in(&open.compartment)
    }

    fn new_id(&self) -> Result<Id, SafeError> {
        loop {
            let id = Id::random().map_err(|e| SafeError::Io(e.to_string()))?;
            if self.index().is_none_or(|index| index.at(&id).count() == 0) {
                return Ok(id);
            }
        }
    }

    fn place_of(&self, home: &Home) -> Result<Id, SafeError> {
        match target(self.index().ok_or_else(closed)?, home) {
            Target::Place(id) => Ok(id),
            Target::New(_) => Err(closed()),
            Target::Nowhere => Err(SafeError::Other(
                "this folder is in no project: name one with --project, or use --shared".to_owned(),
            )),
        }
    }

    /// The compartment a `Home` names, once it exists.
    pub fn place(&self, home: &Home) -> Result<Place, SafeError> {
        let id = self.place_of(home)?;
        let place = self.index().and_then(|index| index.place(&id));
        place.cloned().ok_or_else(closed)
    }

    fn home_of(&self, id: &Id) -> Result<Id, SafeError> {
        match self.find(id) {
            Found::One(_, place) => Ok(place.id),
            Found::Closed => Err(closed()),
            Found::Nothing => Err(SafeError::Gone),
            Found::Many(_) => Err(SafeError::Other(
                "several entries have this ID; delete the copies in KeePassXC".to_owned(),
            )),
        }
    }

    fn holding(&self, id: &Id) -> Option<&Compartment> {
        self.compartment(&self.home_of(id).ok()?)
    }

    fn compartment(&self, place: &Id) -> Option<&Compartment> {
        self.open
            .iter()
            .map(|open| &open.compartment)
            .find(|compartment| compartment.id() == place)
    }

    fn compartment_mut(&mut self, place: &Id) -> Result<&mut Compartment, SafeError> {
        self.open
            .iter_mut()
            .map(|open| &mut open.compartment)
            .find(|compartment| compartment.id() == place)
            .ok_or_else(closed)
    }
}

fn closed() -> SafeError {
    SafeError::Other("the safe was closed meanwhile; try again".to_owned())
}

fn target(index: &Index, home: &Home) -> Target {
    let of = |place: Option<&Place>| place.map(|place| Target::Place(place.id.clone()));
    match home {
        Home::Shared => of(index.shared()).unwrap_or(Target::Nowhere),
        Home::Project(folder) => of(index
            .places()
            .iter()
            .find(|place| place.folders.contains(folder)))
        .unwrap_or_else(|| Target::New(folder.clone())),
        Home::Around(folder) => of(index.project_of(folder)).unwrap_or_else(|| {
            let home = std::env::var_os("HOME").map(PathBuf::from);
            project_root(folder, home.as_deref()).map_or(Target::Nowhere, Target::New)
        }),
    }
}

/// The project a folder belongs to: the closest folder around it that git manages, or the
/// folder itself. `None` for a home folder and for `/`, which are no project.
pub fn project_root(folder: &Path, home: Option<&Path>) -> Option<PathBuf> {
    git_root(folder, home)
        .or_else(|| Some(folder.to_owned()).filter(|folder| is_project(folder, home)))
}

pub fn git_root(folder: &Path, home: Option<&Path>) -> Option<PathBuf> {
    folder
        .ancestors()
        .filter(|folder| is_project(folder, home))
        .find(|folder| folder.join(".git").symlink_metadata().is_ok())
        .map(Path::to_owned)
}

fn is_project(folder: &Path, home: Option<&Path>) -> bool {
    folder.parent().is_some() && Some(folder) != home
}

#[cfg(test)]
#[path = "vault_tests.rs"]
mod tests;
