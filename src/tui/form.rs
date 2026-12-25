//! The form for a new secret, and for changing what is written about one.

use super::keys::Key;
use super::text::Input;
use crate::agent::wire::{Call, WireNew};
use crate::reference::Id;
use crate::secret::{self, Changes, Day, Details, Home, Policy};
use zeroize::Zeroizing;

/// A line break in the note, which is one line here.
const BREAK: &str = "⏎";

pub const POLICIES: [(Policy, &str); 4] = [
    (Policy::Session, "session: once per session"),
    (
        Policy::Project,
        "project: once per folder and command, then remembered",
    ),
    (Policy::Each, "each: every time"),
    (
        Policy::EachPassword,
        "each+password: every time, with the password",
    ),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    Variable,
    Value,
    Name,
    Service,
    Site,
    Note,
    Hosts,
    Expires,
    Policy,
    Place,
}

impl Field {
    pub fn label(self) -> &'static str {
        match self {
            Self::Variable => "Variable",
            Self::Value => "Value",
            Self::Name => "Name",
            Self::Service => "Service",
            Self::Site => "Site",
            Self::Note => "Note",
            Self::Hosts => "Hosts",
            Self::Expires => "Expires",
            Self::Policy => "Asked for",
            Self::Place => "Safe",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Variable => "The environment variable it goes in, as CLOUDFLARE_API_TOKEN",
            Self::Value => "The secret itself. It is never shown again",
            Self::Name => "What you call it. Empty: the variable's name",
            Self::Service => "Who issued it, as cloudflare",
            Self::Site => "The site, account or server it is for",
            Self::Note => "Anything else. Do not write the secret here",
            Self::Hosts => "The only hosts it may be sent to, separated by commas",
            Self::Expires => "The last day it works, as 2027-01-31. Empty: never",
            Self::Policy => "← → how often azukari asks before handing it out",
            Self::Place => "← → who may ask for it: this project, or every one",
        }
    }
}

#[derive(Debug)]
pub struct Form {
    /// What it was, when it is not new.
    pub editing: Option<(Id, Details)>,
    pub inputs: Vec<(Field, Input)>,
    /// A position in `POLICIES`.
    pub policy: usize,
    /// `None`: where it is already.
    pub places: Vec<(String, Option<Home>)>,
    pub place: usize,
    /// The row the cursor is on: an input, then the policy, then the place.
    pub at: usize,
    pub error: Option<String>,
}

/// What a key did to the form.
#[derive(Debug)]
pub enum Outcome {
    Stay,
    Cancel,
    Send(Box<Call>),
}

impl Form {
    pub fn add(places: Vec<(String, Option<Home>)>) -> Self {
        let mut form = Self::of(&Details::default(), places);
        form.inputs.insert(1, (Field::Value, Input::hidden()));
        form
    }

    pub fn edit(id: Id, details: &Details, places: Vec<(String, Option<Home>)>) -> Self {
        let mut form = Self::of(details, places);
        form.editing = Some((id, details.clone()));
        form
    }

    fn of(details: &Details, places: Vec<(String, Option<Home>)>) -> Self {
        let expires = details.expires.map(|day| day.to_string());
        let texts = [
            (Field::Variable, details.variable.clone()),
            (Field::Name, details.name.clone()),
            (Field::Service, details.service.clone()),
            (Field::Site, details.site.clone()),
            (Field::Note, details.note.replace('\n', BREAK)),
            (Field::Hosts, details.hosts.join(", ")),
            (Field::Expires, expires.unwrap_or_default()),
        ];
        Self {
            editing: None,
            inputs: texts
                .into_iter()
                .map(|(field, text)| (field, Input::new(&text)))
                .collect(),
            policy: POLICIES
                .iter()
                .position(|(policy, _)| *policy == details.policy)
                .unwrap_or_default(),
            places,
            place: 0,
            at: 0,
            error: None,
        }
    }

    fn rows(&self) -> usize {
        self.inputs.len() + 2
    }

    pub fn field(&self) -> Field {
        match self.at.checked_sub(self.inputs.len()) {
            None => self.inputs[self.at].0,
            Some(0) => Field::Policy,
            Some(_) => Field::Place,
        }
    }

    pub fn on_key(&mut self, key: &Key) -> Outcome {
        let rows = self.rows();
        let field = self.field();
        match key {
            Key::Escape => return Outcome::Cancel,
            Key::Ctrl('s') => return self.save(),
            Key::Enter if self.at + 1 == rows => return self.save(),
            Key::Enter | Key::Tab | Key::Down => self.at = (self.at + 1) % rows,
            Key::BackTab | Key::Up => self.at = (self.at + rows - 1) % rows,
            Key::Left | Key::Right if matches!(field, Field::Policy | Field::Place) => {
                let (at, count) = if field == Field::Policy {
                    (&mut self.policy, POLICIES.len())
                } else {
                    (&mut self.place, self.places.len())
                };
                let step = if *key == Key::Right { 1 } else { count - 1 };
                *at = (*at + step) % count;
            }
            _ => {
                if let Some((_, input)) = self.inputs.get_mut(self.at) {
                    input.on_key(key);
                }
            }
        }
        Outcome::Stay
    }

    fn save(&mut self) -> Outcome {
        match self.call() {
            Ok(call) => {
                self.error = None;
                Outcome::Send(Box::new(call))
            }
            Err(error) => {
                self.error = Some(error);
                Outcome::Stay
            }
        }
    }

    fn text(&self, field: Field) -> &str {
        self.inputs
            .iter()
            .find(|(one, _)| *one == field)
            .map_or("", |(_, input)| input.text())
    }

    fn details(&self) -> Result<Details, String> {
        let trimmed = |field| self.text(field).trim().to_owned();
        let expires = match self.text(Field::Expires).trim() {
            "" | "never" => None,
            text => Some(Day::parse(text).ok_or("the day must be written as 2027-01-31")?),
        };
        let details = Details {
            variable: trimmed(Field::Variable),
            name: trimmed(Field::Name),
            service: trimmed(Field::Service),
            site: trimmed(Field::Site),
            note: trimmed(Field::Note).replace(BREAK, "\n"),
            hosts: secret::hosts(self.text(Field::Hosts)),
            expires,
            policy: POLICIES[self.policy].0,
            was: self.editing.as_ref().and_then(|(_, old)| old.was.clone()),
        };
        details.check()?;
        Ok(details)
    }

    fn call(&self) -> Result<Call, String> {
        let new = self.details()?;
        let home = self
            .places
            .get(self.place)
            .and_then(|(_, home)| home.clone());
        let Some((id, old)) = &self.editing else {
            let value = self.text(Field::Value);
            if value.is_empty() {
                return Err("the value is empty".to_owned());
            }
            return Ok(Call::Add {
                secrets: vec![WireNew {
                    home: home.ok_or("choose a safe")?,
                    details: new,
                    value: Some(Zeroizing::new(value.to_owned())),
                }],
            });
        };
        Ok(Call::Edit {
            id: id.clone(),
            changes: Changes {
                variable: changed(&old.variable, new.variable),
                name: changed(&old.name, new.name),
                service: changed(&old.service, new.service),
                site: changed(&old.site, new.site),
                note: changed(&old.note, new.note),
                hosts: changed(&old.hosts, new.hosts),
                expires: changed(&old.expires, new.expires),
                policy: changed(&old.policy, new.policy),
            },
            home,
            new_value: false,
        })
    }
}

fn changed<T: PartialEq>(old: &T, new: T) -> Option<T> {
    (*old != new).then_some(new)
}

#[cfg(test)]
#[path = "form_tests.rs"]
mod tests;
