//! What is known about a secret besides its value: the part people write.

use crate::reference::is_variable;
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use std::fmt;
use std::path::PathBuf;

const MAX_LINE: usize = 200;
const MAX_NOTE: usize = 4_000;
const MAX_HOSTS: usize = 20;
/// Groups of the safe's own. An entry in `AutoOpen` would be a file for `KeePassXC` to open.
const RESERVED_SERVICES: [&str; 2] = ["azukari", "AutoOpen"];

/// How a secret is released, from the easiest to the strictest.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Policy {
    /// Asked once per folder and command, then remembered in the safe.
    Project,
    /// Asked once per session.
    #[default]
    Session,
    /// Asked every time.
    Each,
    /// Asked every time, with the password.
    #[serde(rename = "each+password")]
    EachPassword,
}

impl Policy {
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "project" => Some(Self::Project),
            "session" => Some(Self::Session),
            "each" => Some(Self::Each),
            "each+password" => Some(Self::EachPassword),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Session => "session",
            Self::Each => "each",
            Self::EachPassword => "each+password",
        }
    }
}

/// The last day a secret is good for, as `2027-01-31`, in UTC.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Day(NaiveDate);

impl Day {
    pub fn parse(text: &str) -> Option<Self> {
        // chrono also takes `2027-1-31`; one spelling is enough.
        NaiveDate::parse_from_str(text, "%Y-%m-%d")
            .ok()
            .filter(|day| day.to_string() == text)
            .map(Self)
    }

    /// The last second of the day: `KeePass` keeps a moment, not a day.
    pub fn end(self) -> NaiveDateTime {
        let last = NaiveTime::from_hms_opt(23, 59, 59).unwrap_or(NaiveTime::MIN);
        self.0.and_time(last)
    }

    pub fn of(moment: NaiveDateTime) -> Self {
        Self(moment.date())
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Serialize for Day {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Day {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| D::Error::custom("expected a date like 2027-01-31"))
    }
}

/// Everything but the value. Each field has its place in a `KeePass` entry, so that
/// `KeePassXC` shows and edits all of it (`safe/compartment.rs`).
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Details {
    /// The environment variable it usually goes in.
    pub variable: String,
    /// What the operator calls it. Empty: the variable stands for it.
    pub name: String,
    /// Who issued it: `cloudflare`.
    pub service: String,
    /// What it is for: a site, an account, a server.
    pub site: String,
    pub note: String,
    /// The only hosts it should be sent to. Empty: not said.
    pub hosts: Vec<String>,
    pub expires: Option<Day>,
    pub policy: Policy,
    /// The `secret://` reference it had, so that every file that used it gets the same new
    /// one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
}

impl Details {
    pub fn for_variable(variable: &str) -> Self {
        Self {
            variable: variable.to_owned(),
            ..Self::default()
        }
    }

    pub fn title(&self) -> &str {
        if self.name.is_empty() {
            &self.variable
        } else {
            &self.name
        }
    }

    /// `cloudflare · example.com`, or nothing.
    pub fn about(&self) -> String {
        [self.service.as_str(), self.site.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// These, with what they do not say taken from `newer`. What they say stays.
    #[must_use]
    pub fn told_by(&self, newer: &Self) -> Self {
        let either = |old: &String, new: &String| if old.is_empty() { new } else { old }.clone();
        Self {
            name: either(&self.name, &newer.name),
            service: either(&self.service, &newer.service),
            site: either(&self.site, &newer.site),
            note: either(&self.note, &newer.note),
            hosts: if self.hosts.is_empty() {
                newer.hosts.clone()
            } else {
                self.hosts.clone()
            },
            ..self.clone()
        }
    }

    /// Whether every field can be kept and shown. The message never quotes a field: the
    /// value may have been pasted into the wrong one.
    pub fn check(&self) -> Result<(), String> {
        if !is_variable(&self.variable) || self.variable.len() > MAX_LINE {
            return Err(
                "the variable must be letters, digits and _, and not start with a digit".to_owned(),
            );
        }
        for (what, text) in [
            ("name", &self.name),
            ("service", &self.service),
            ("site", &self.site),
        ] {
            if text.chars().any(char::is_control) || text.trim() != text {
                return Err(format!(
                    "the {what} must be one line, without blanks around it"
                ));
            }
            if text.len() > MAX_LINE {
                return Err(format!("the {what} is longer than {MAX_LINE} bytes"));
            }
        }
        if RESERVED_SERVICES
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&self.service))
        {
            return Err("azukari keeps that service's name for itself".to_owned());
        }
        if self.note.len() > MAX_NOTE || self.note.chars().any(|c| c.is_control() && c != '\n') {
            return Err(format!(
                "the note must be plain text of at most {MAX_NOTE} bytes"
            ));
        }
        if self.hosts.len() > MAX_HOSTS || !self.hosts.iter().all(|host| is_host(host)) {
            return Err("a host must be a name like api.example.com".to_owned());
        }
        if self
            .was
            .as_ref()
            .is_some_and(|was| was.len() > 1024 || !was.starts_with("secret://"))
        {
            return Err("the old reference is not one".to_owned());
        }
        Ok(())
    }

    /// Whether the value is past its last day at `now`.
    pub fn has_expired(&self, now: NaiveDateTime) -> bool {
        self.expires.is_some_and(|day| day.end() < now)
    }
}

fn is_host(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 253
        && !text.starts_with(['.', '-'])
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-'))
}

/// `a.example.com, b.example.com` as a list, in lower case.
pub fn hosts(text: &str) -> Vec<String> {
    text.split([',', ' ', '\n'])
        .map(|host| host.trim().to_ascii_lowercase())
        .filter(|host| !host.is_empty())
        .collect()
}

/// Which safe a secret goes to.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Home {
    /// The one every project may ask from.
    Shared,
    /// That of the project in exactly this folder.
    Project(PathBuf),
    /// That of whatever project this folder is in.
    Around(PathBuf),
}

/// New contents for some of the fields.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Changes {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variable: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hosts: Option<Vec<String>>,
    /// `Some(None)` takes the date away.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub expires: Option<Option<Day>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy: Option<Policy>,
}

/// Tells `"expires": null` from no `expires` at all.
#[expect(clippy::option_option, reason = "as in `Changes`")]
fn given<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Option<Day>>, D::Error> {
    Option::<Day>::deserialize(deserializer).map(Some)
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn apply(&self, details: &mut Details) {
        let set = |field: &mut String, new: &Option<String>| {
            if let Some(new) = new {
                field.clone_from(new);
            }
        };
        set(&mut details.variable, &self.variable);
        set(&mut details.name, &self.name);
        set(&mut details.service, &self.service);
        set(&mut details.site, &self.site);
        set(&mut details.note, &self.note);
        if let Some(hosts) = &self.hosts {
            details.hosts.clone_from(hosts);
        }
        if let Some(expires) = self.expires {
            details.expires = expires;
        }
        if let Some(policy) = self.policy {
            details.policy = policy;
        }
    }
}

/// One field that changes. Nothing is the empty text.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Difference {
    pub field: Field,
    pub old: String,
    pub new: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Policy,
    Hosts,
    Expires,
    Variable,
    Name,
    Service,
    Site,
    Note,
    Safe,
}

/// What differs, for the window that asks before a change. First what decides who gets the
/// value; the note last and cut, so that a long one hides nothing.
pub fn differences(old: &Details, new: &Details) -> Vec<Difference> {
    let expiry = |details: &Details| details.expires.map_or_else(String::new, |d| d.to_string());
    let note = |details: &Details| {
        let mut text: String = details.note.chars().take(120).collect();
        if text.len() < details.note.len() {
            text.push('…');
        }
        text.replace('\n', " ")
    };
    let word = |details: &Details| details.policy.word().to_owned();
    let hosts = |details: &Details| details.hosts.join(", ");
    [
        (Field::Policy, word(old), word(new)),
        (Field::Hosts, hosts(old), hosts(new)),
        (Field::Expires, expiry(old), expiry(new)),
        (Field::Variable, old.variable.clone(), new.variable.clone()),
        (Field::Name, old.name.clone(), new.name.clone()),
        (Field::Service, old.service.clone(), new.service.clone()),
        (Field::Site, old.site.clone(), new.site.clone()),
        (Field::Note, note(old), note(new)),
    ]
    .into_iter()
    .filter(|(field, was, is)| was != is || (*field == Field::Note && old.note != new.note))
    .map(|(field, old, new)| Difference { field, old, new })
    .collect()
}

#[cfg(test)]
#[path = "secret_tests.rs"]
mod tests;
