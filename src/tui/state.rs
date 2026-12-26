//! What the interface knows and what each key does. No terminal and no socket here: keys
//! and messages come in, effects go out, so all of it has tests.

use super::asked::Asked;
use super::form::{Form, Outcome};
use super::keys::Key;
use super::text::Input;
use crate::agent::seat::{SeatAnswer, ToSeat};
use crate::agent::wire::{Call, Reply, WirePlace, WireSecret, WireStatus};
use crate::reference::{Id, Reference};
use crate::secret::Home;
use std::path::PathBuf;
use std::time::Instant;
use zeroize::Zeroizing;

/// What the main loop does for a key or a message.
#[derive(Debug)]
pub enum Effect {
    Quit,
    /// Ends the agent, and with it everything that is open.
    Lock,
    Call(Box<Call>, What),
    Answer(u64, SeatAnswer),
}

/// What a call was for, to understand its reply.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum What {
    Create,
    Prove,
    List,
    Status,
    /// The variable, for the reference to show.
    Add(String),
    Edit,
    Remove,
}

#[derive(Debug)]
pub enum Screen {
    /// The safe's password, or the one of a safe about to be created.
    Password(Entry),
    List,
    Search,
    Form(Box<Form>),
}

#[derive(Debug)]
pub struct Entry {
    pub input: Input,
    /// For a new safe: it is typed twice.
    pub creates: bool,
    pub first: Option<Zeroizing<String>>,
    pub busy: bool,
}

impl Entry {
    fn new(creates: bool) -> Self {
        Self {
            input: Input::hidden(),
            creates,
            first: None,
            busy: false,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Notice {
    pub text: String,
    pub bad: bool,
}

#[derive(Debug)]
pub struct App {
    pub folder: PathBuf,
    /// Whether it shows what other sessions ask for too.
    pub all_sessions: bool,
    pub screen: Screen,
    pub asked: Option<Asked>,
    pub status: Option<WireStatus>,
    pub places: Vec<WirePlace>,
    secrets: Vec<WireSecret>,
    pub search: Input,
    /// A position among the secrets shown.
    pub chosen: usize,
    /// The one just stored, to be on when the new list comes.
    stored: Option<Id>,
    /// The secrets of every project, not only of this one.
    pub everything: bool,
    pub notice: Option<Notice>,
    /// Kept between the creation of a safe and its first opening.
    password: Option<Zeroizing<String>>,
}

impl App {
    pub fn new(folder: PathBuf, all_sessions: bool, has_safe: bool) -> Self {
        Self {
            folder,
            all_sessions,
            screen: Screen::Password(Entry::new(!has_safe)),
            asked: None,
            status: None,
            places: Vec::new(),
            secrets: Vec::new(),
            search: Input::new(""),
            chosen: 0,
            stored: None,
            everything: false,
            notice: None,
            password: None,
        }
    }

    /// Whether the password was given, so that the agent answers.
    pub fn is_in(&self) -> bool {
        !matches!(self.screen, Screen::Password(_))
    }

    /// The agent ended: nothing is open, and nothing of it stays here.
    pub fn locked(&mut self, has_safe: bool) {
        *self = Self::new(self.folder.clone(), self.all_sessions, has_safe);
        self.say("The safe is closed.");
    }

    pub fn on_key(&mut self, key: &Key, now: Instant) -> Vec<Effect> {
        if *key == Key::Ctrl('c') {
            return vec![Effect::Quit];
        }
        if let Some(asked) = &mut self.asked {
            let n = asked.n;
            let Some(answer) = asked.on_key(key, now) else {
                return Vec::new();
            };
            self.asked = None;
            return vec![Effect::Answer(n, answer)];
        }
        match &mut self.screen {
            Screen::Password(_) => self.on_password_key(key),
            Screen::List => self.on_list_key(key),
            Screen::Search => {
                match key {
                    Key::Escape => {
                        self.search.take();
                        self.screen = Screen::List;
                    }
                    Key::Enter => self.screen = Screen::List,
                    Key::Up | Key::Down => self.step(key),
                    _ => {
                        self.search.on_key(key);
                        self.chosen = 0;
                    }
                }
                Vec::new()
            }
            Screen::Form(form) => match form.on_key(key) {
                Outcome::Stay => Vec::new(),
                Outcome::Cancel => {
                    self.screen = Screen::List;
                    Vec::new()
                }
                Outcome::Send(call) => {
                    let what = match call.as_ref() {
                        Call::Add { secrets } => What::Add(
                            secrets
                                .first()
                                .map(|one| one.details.variable.clone())
                                .unwrap_or_default(),
                        ),
                        _ => What::Edit,
                    };
                    vec![Effect::Call(call, what)]
                }
            },
        }
    }

    fn on_password_key(&mut self, key: &Key) -> Vec<Effect> {
        let Screen::Password(entry) = &mut self.screen else {
            return Vec::new();
        };
        match key {
            Key::Escape => return vec![Effect::Quit],
            Key::Enter if entry.busy || entry.input.text().is_empty() => {}
            Key::Enter => {
                self.notice = None;
                let typed = entry.input.take();
                if entry.creates {
                    let Some(first) = entry.first.take() else {
                        entry.first = Some(typed);
                        return Vec::new();
                    };
                    if first != typed {
                        self.warn("The two were not equal. Choose it again.");
                        return Vec::new();
                    }
                    entry.busy = true;
                    self.password = Some(first);
                    let create = Call::Create {
                        password: Some(typed),
                        homes: Vec::new(),
                    };
                    return vec![call(create, What::Create)];
                }
                entry.busy = true;
                return vec![self.prove(typed)];
            }
            _ => {
                entry.input.on_key(key);
            }
        }
        Vec::new()
    }

    fn prove(&self, password: Zeroizing<String>) -> Effect {
        let all = self.all_sessions;
        call(Call::Prove { password, all }, What::Prove)
    }

    fn on_list_key(&mut self, key: &Key) -> Vec<Effect> {
        self.notice = None;
        let chosen = self.chosen_secret().cloned();
        match key {
            Key::Char('q') => return vec![Effect::Quit],
            Key::Char('l') => return vec![Effect::Lock],
            Key::Char('/') => self.screen = Screen::Search,
            Key::Escape => {
                self.search.take();
            }
            Key::Char('p') => {
                self.everything = !self.everything;
                self.chosen = 0;
            }
            Key::Char('a') => {
                self.screen = Screen::Form(Box::new(Form::add(self.homes(None))));
            }
            Key::Char('e') | Key::Enter => {
                if let Some(one) = chosen {
                    let homes = self.homes(Some(&one));
                    let form = Form::edit(one.id, &one.details, homes);
                    self.screen = Screen::Form(Box::new(form));
                }
            }
            Key::Char('v') => {
                if let Some(one) = chosen {
                    let edit = Call::Edit {
                        id: one.id,
                        changes: crate::secret::Changes::default(),
                        home: None,
                        new_value: true,
                    };
                    return vec![call(edit, What::Edit)];
                }
            }
            Key::Char('d') | Key::Delete => {
                if let Some(one) = chosen {
                    return vec![call(Call::Remove { id: one.id }, What::Remove)];
                }
            }
            _ => self.step(key),
        }
        Vec::new()
    }

    fn step(&mut self, key: &Key) {
        let last = self.shown().count().saturating_sub(1);
        self.chosen = match key {
            Key::Up => self.chosen.saturating_sub(1),
            Key::Down => (self.chosen + 1).min(last),
            Key::PageUp => self.chosen.saturating_sub(10),
            Key::PageDown => (self.chosen + 10).min(last),
            Key::Home => 0,
            Key::End => last,
            _ => self.chosen,
        };
    }

    /// Where a secret may go. For one that exists, the first is where it is.
    fn homes(&self, of: Option<&WireSecret>) -> Vec<(String, Option<Home>)> {
        let here = self.places.iter().find(|one| one.here && !one.place.shared);
        let here_name = here.map_or_else(
            || format!("this project ({})", self.folder.display()),
            |one| one.place.name.clone(),
        );
        let mut homes = vec![
            (here_name, Some(Home::Around(self.folder.clone()))),
            ("shared: every project".to_owned(), Some(Home::Shared)),
        ];
        if let Some(secret) = of {
            let own = self.places.iter().find(|one| one.place.id == secret.place);
            if let Some(own) = own {
                homes.retain(|(name, home)| {
                    *name != own.place.name && !(own.place.shared && *home == Some(Home::Shared))
                });
                homes.insert(0, (own.place.name.clone(), None));
            }
        }
        homes
    }

    /// The places on screen, each with its secrets that match the search.
    pub fn groups(&self) -> Vec<(&WirePlace, Vec<&WireSecret>)> {
        let words: Vec<String> = self
            .search
            .text()
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        // Searching looks everywhere: what is sought may be in another project.
        let all = self.everything || !words.is_empty();
        self.places
            .iter()
            .filter(|one| all || one.here || one.place.shared)
            .map(|place| {
                let mut inside: Vec<&WireSecret> = self
                    .secrets
                    .iter()
                    .filter(|secret| secret.place == place.place.id)
                    .filter(|secret| matches(secret, &place.place.name, &words))
                    .collect();
                inside.sort_by_key(|secret| secret.details.title().to_lowercase());
                (place, inside)
            })
            .filter(|(_, inside)| words.is_empty() || !inside.is_empty())
            .collect()
    }

    fn shown(&self) -> impl Iterator<Item = &WireSecret> {
        self.groups().into_iter().flat_map(|(_, inside)| inside)
    }

    pub fn chosen_secret(&self) -> Option<&WireSecret> {
        self.shown().nth(self.chosen)
    }

    pub fn on_message(&mut self, message: ToSeat, now: Instant) {
        match message {
            ToSeat::Ask {
                n,
                seconds,
                question,
            } => self.asked = Some(Asked::new(n, seconds, question, now)),
            ToSeat::Over { n } => {
                if self.asked.as_ref().is_some_and(|asked| asked.n == n) {
                    self.asked = None;
                    self.warn("Nobody answered in time, so nothing was done.");
                }
            }
            // The main loop knows what each was for (`on_reply`).
            // The second is for applications.
            ToSeat::Reply { .. } | ToSeat::Dismissed(_) => {}
        }
    }

    pub fn on_reply(&mut self, what: What, reply: Reply) -> Vec<Effect> {
        let refused = match &reply {
            Reply::Refused { detail, .. } => Some(detail.clone()),
            _ => None,
        };
        let done = matches!(reply, Reply::Done(true));
        match (what, reply) {
            (What::Create, _) if done => {
                let password = self.password.take().unwrap_or_default();
                return vec![self.prove(password)];
            }
            (What::Create | What::Prove, _) if !done => {
                let creates = matches!(&self.screen, Screen::Password(entry) if entry.creates);
                // The safe may exist by now, although its first opening failed.
                self.screen = Screen::Password(Entry::new(creates && self.password.is_some()));
                self.password = None;
                self.warn(refused.as_deref().unwrap_or("Wrong password."));
            }
            (What::Prove, _) => {
                self.screen = Screen::List;
                return self.reload();
            }
            (What::List, Reply::Listing { places, secrets }) => {
                self.places = places;
                self.secrets = secrets;
                let last = self.shown().count().saturating_sub(1);
                let stored = self.stored.take();
                let at = stored.and_then(|id| self.shown().position(|one| one.id == id));
                self.chosen = at.unwrap_or(self.chosen).min(last);
            }
            (What::Status, Reply::Status(status)) => self.status = Some(status),
            (What::Add(variable), Reply::Stored(stored)) => {
                self.screen = Screen::List;
                if let Some((id, new)) = stored.into_iter().next() {
                    self.stored = Some(id.clone());
                    let reference = Reference::new(id, Some(&variable));
                    self.say(&if new {
                        format!("Stored. Its reference: {reference}")
                    } else {
                        format!("That value was already there: {reference}")
                    });
                }
                return self.reload();
            }
            (What::Edit | What::Remove, _) if done => {
                self.screen = Screen::List;
                self.say("Done.");
                return self.reload();
            }
            (_, _) => match (refused, &mut self.screen) {
                // The form stays, with what was typed.
                (Some(detail), Screen::Form(form)) => form.error = Some(detail),
                (Some(detail), _) => self.warn(&detail),
                (None, _) => self.say("Nothing was changed."),
            },
        }
        Vec::new()
    }

    #[allow(clippy::unused_self)] // Read as what the interface does next.
    fn reload(&self) -> Vec<Effect> {
        vec![
            call(Call::List { if_open: false }, What::List),
            call(Call::Status, What::Status),
        ]
    }

    fn say(&mut self, text: &str) {
        self.notice = Some(Notice {
            text: text.to_owned(),
            bad: false,
        });
    }

    fn warn(&mut self, text: &str) {
        self.notice = Some(Notice {
            text: text.to_owned(),
            bad: true,
        });
    }
}

pub fn call(call: Call, what: What) -> Effect {
    Effect::Call(Box::new(call), what)
}

fn matches(secret: &WireSecret, place: &str, words: &[String]) -> bool {
    let details = &secret.details;
    let text = [
        &details.name,
        &details.variable,
        &details.service,
        &details.site,
        &details.note,
        place,
        secret.id.as_str(),
    ]
    .join("\n")
    .to_lowercase();
    words.iter().all(|word| text.contains(word))
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
