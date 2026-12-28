//! A question of the agent's, on screen until it is answered.

use super::keys::Key;
use super::text::Input;
use crate::agent::seat::{Asking, SeatAnswer};
use crate::agent::window::{PasswordFor, Scope};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// No key counts until none was pressed for this long: what was meant for the screen before
/// approves nothing.
const CALM: Duration = Duration::from_millis(800);
pub const LASTS: [(Scope, &str); 3] = [
    (Scope::Session, "this session"),
    (Scope::Once, "once"),
    (Scope::Hour, "1 hour"),
];

#[derive(Debug)]
pub struct Asked {
    pub n: u64,
    pub question: Asking,
    until: Instant,
    calm: Instant,
    /// For a release: which items, and to which folders when they are several.
    pub ticks: Vec<bool>,
    pub folders: Vec<bool>,
    /// Where the cursor is: on a folder, or after them on an item.
    pub at: usize,
    /// A position in `LASTS`.
    pub lasts: usize,
    /// Whether the options of a jail are shown.
    pub options: bool,
    /// For a password.
    pub input: Input,
    /// The first of two, for a new safe's password.
    first: Option<Zeroizing<String>>,
    pub unequal: bool,
}

impl Asked {
    pub fn new(n: u64, seconds: u64, question: Asking, now: Instant) -> Self {
        let (ticks, folders) = match &question {
            // What has a warning starts unticked.
            Asking::Release(question) => (
                question
                    .items
                    .iter()
                    .map(|item| item.warnings.is_empty())
                    .collect(),
                vec![true; question.folders.len()],
            ),
            _ => Default::default(),
        };
        Self {
            n,
            question,
            until: now + Duration::from_secs(seconds),
            calm: now + CALM,
            ticks,
            folders,
            at: 0,
            lasts: 0,
            options: false,
            input: Input::hidden(),
            first: None,
            unequal: false,
        }
    }

    pub fn left(&self, now: Instant) -> u64 {
        self.until.saturating_duration_since(now).as_secs()
    }

    pub fn is_armed(&self, now: Instant) -> bool {
        now >= self.calm
    }

    /// Whether the password is being typed a second time.
    pub fn is_again(&self) -> bool {
        self.first.is_some()
    }

    /// The answer, if this key gave one.
    pub fn on_key(&mut self, key: &Key, now: Instant) -> Option<SeatAnswer> {
        if !self.is_armed(now) {
            self.calm = now + CALM;
            return None;
        }
        match &self.question {
            Asking::Release(_) => self.on_release_key(key),
            Asking::Change(_) => match key {
                Key::Char('y') => Some(SeatAnswer::Change(true)),
                Key::Char('n') | Key::Escape => Some(SeatAnswer::Change(false)),
                _ => None,
            },
            Asking::Password(what) => {
                let twice = *what == PasswordFor::Create;
                self.on_password_key(key, twice)
            }
        }
    }

    fn on_release_key(&mut self, key: &Key) -> Option<SeatAnswer> {
        let last = (self.folders.len() + self.ticks.len()).saturating_sub(1);
        match key {
            Key::Up => self.at = self.at.saturating_sub(1),
            Key::Down | Key::Tab => self.at = (self.at + 1).min(last),
            Key::Char(' ') => {
                let mut ticks = self.folders.iter_mut().chain(&mut self.ticks);
                if let Some(tick) = ticks.nth(self.at) {
                    *tick = !*tick;
                }
            }
            Key::Right => self.lasts = (self.lasts + 1) % LASTS.len(),
            Key::Left => self.lasts = (self.lasts + LASTS.len() - 1) % LASTS.len(),
            Key::Char('o') => self.options = !self.options,
            Key::Char('r') if self.chosen() > 0 => return Some(self.release(|tick| tick)),
            Key::Char('d') | Key::Escape => return Some(self.release(|_| false)),
            _ => {}
        }
        None
    }

    /// How many secrets a yes would release: ticked, and for a folder that is.
    pub fn chosen(&self) -> usize {
        let Asking::Release(question) = &self.question else {
            return 0;
        };
        question.chosen(&self.ticks, &self.folders)
    }

    fn release(&self, wanted: impl Fn(bool) -> bool) -> SeatAnswer {
        let ticked = |ticks: &[bool]| (0..ticks.len()).filter(|&at| wanted(ticks[at])).collect();
        SeatAnswer::Release {
            items: ticked(&self.ticks),
            folders: (!self.folders.is_empty()).then(|| ticked(&self.folders)),
            lasts: LASTS[self.lasts].0,
        }
    }

    fn on_password_key(&mut self, key: &Key, twice: bool) -> Option<SeatAnswer> {
        match key {
            Key::Escape => Some(SeatAnswer::Password(None)),
            Key::Enter if self.input.text().is_empty() => None,
            Key::Enter => {
                let typed = self.input.take();
                if !twice {
                    return Some(SeatAnswer::Password(Some(typed)));
                }
                match self.first.take() {
                    None => self.first = Some(typed),
                    Some(first) if first == typed => {
                        return Some(SeatAnswer::Password(Some(typed)));
                    }
                    Some(_) => self.unequal = true,
                }
                None
            }
            _ => {
                self.input.on_key(key);
                None
            }
        }
    }
}

#[cfg(test)]
#[path = "asked_tests.rs"]
mod tests;
