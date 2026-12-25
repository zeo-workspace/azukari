//! Text on a terminal: how wide it is, cutting and wrapping it, and a line being typed.

use super::keys::Key;
use zeroize::Zeroizing;

/// How many cells a character takes. A short table: a wrong guess for a rare character
/// moves the rest of its line, nothing else.
pub fn width(c: char) -> usize {
    match c {
        '\u{300}'..='\u{36f}'
        | '\u{1ab0}'..='\u{1aff}'
        | '\u{200b}'..='\u{200f}'
        | '\u{20d0}'..='\u{20ff}'
        | '\u{fe00}'..='\u{fe0f}' => 0,
        '\u{1100}'..='\u{115f}'
        | '\u{2e80}'..='\u{303e}'
        | '\u{3041}'..='\u{a4cf}'
        | '\u{ac00}'..='\u{d7a3}'
        | '\u{f900}'..='\u{faff}'
        | '\u{fe30}'..='\u{fe6f}'
        | '\u{ff00}'..='\u{ff60}'
        | '\u{ffe0}'..='\u{ffe6}'
        | '\u{1f300}'..='\u{1f64f}'
        | '\u{1f680}'..='\u{1f6ff}'
        | '\u{1f900}'..='\u{1f9ff}'
        | '\u{20000}'..='\u{3fffd}' => 2,
        _ => 1,
    }
}

pub fn width_of(text: &str) -> usize {
    text.chars().map(width).sum()
}

/// The start of `text`, ending in `…` if it does not fit.
pub fn cut(text: &str, room: usize) -> String {
    if width_of(text) <= room {
        return text.to_owned();
    }
    let mut used = 1;
    let mut out: String = text
        .chars()
        .take_while(|&c| {
            used += width(c);
            used <= room
        })
        .collect();
    if room > 0 {
        out.push('…');
    }
    out
}

/// `text` in exactly `room` cells.
pub fn column(text: &str, room: usize) -> String {
    let mut out = cut(text, room);
    out.extend(std::iter::repeat_n(' ', room - width_of(&out).min(room)));
    out
}

/// Broken at blanks where there are some, and anywhere else: nothing is left out.
pub fn wrap(text: &str, room: usize) -> Vec<String> {
    let room = room.max(2);
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split_inclusive(' ') {
            if width_of(&line) + width_of(word.trim_end()) > room && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            for c in word.chars() {
                if width_of(&line) + width(c) > room {
                    if c == ' ' {
                        continue;
                    }
                    lines.push(std::mem::take(&mut line));
                }
                line.push(c);
            }
        }
        lines.push(line);
    }
    lines
}

/// A line being typed. What it held is wiped when it goes, whatever it was.
pub struct Input {
    text: Zeroizing<String>,
    /// A byte position in `text`.
    at: usize,
    /// Shown as dots.
    hidden: bool,
    /// Keeps line breaks that were pasted: a private key has them.
    lines: bool,
}

impl std::fmt::Debug for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Input")
    }
}

impl Input {
    pub fn new(text: &str) -> Self {
        let mut input = Self {
            text: Zeroizing::new(String::with_capacity(256)),
            at: 0,
            hidden: false,
            lines: false,
        };
        input.insert(text);
        input
    }

    pub fn hidden() -> Self {
        Self {
            text: Zeroizing::new(String::with_capacity(4096)),
            at: 0,
            hidden: true,
            lines: true,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn take(&mut self) -> Zeroizing<String> {
        self.at = 0;
        std::mem::replace(&mut self.text, Zeroizing::new(String::with_capacity(4096)))
    }

    /// Whether the key was for it.
    pub fn on_key(&mut self, key: &Key) -> bool {
        match key {
            Key::Char(c) => self.insert(c.encode_utf8(&mut [0; 4])),
            Key::Paste(text) => {
                // What was copied often ends in a line break that is not part of it.
                let text = text.trim_end_matches(['\r', '\n']);
                if self.lines {
                    self.insert(text);
                } else {
                    self.insert(&Zeroizing::new(text.replace(char::is_control, " ")));
                }
            }
            Key::Backspace => {
                if let Some(c) = self.text[..self.at].chars().next_back() {
                    self.at -= c.len_utf8();
                    self.text.remove(self.at);
                }
            }
            Key::Delete => {
                if self.at < self.text.len() {
                    self.text.remove(self.at);
                }
            }
            Key::Left => {
                let before = self.text[..self.at].chars().next_back();
                self.at -= before.map_or(0, char::len_utf8);
            }
            Key::Right => {
                let after = self.text[self.at..].chars().next();
                self.at += after.map_or(0, char::len_utf8);
            }
            Key::Home => self.at = 0,
            Key::End => self.at = self.text.len(),
            Key::Ctrl('u') => {
                self.take();
            }
            _ => return false,
        }
        true
    }

    /// A growing `String` leaves its old bytes behind: a new one takes over, and the old
    /// one is wiped.
    fn insert(&mut self, more: &str) {
        let needed = self.text.len() + more.len();
        if needed > self.text.capacity() {
            let mut larger = Zeroizing::new(String::with_capacity(needed * 2));
            larger.push_str(&self.text);
            self.text = larger;
        }
        self.text.insert_str(self.at, more);
        self.at += more.len();
    }

    /// What shows in `room` cells, and the column of the cursor in it.
    pub fn shown(&self, room: usize) -> (String, usize) {
        let room = room.max(2);
        let dots = |text: &str| "•".repeat(text.chars().count());
        let (before, after) = self.text.split_at(self.at);
        let (before, after) = if self.hidden {
            (dots(before), dots(after))
        } else {
            (before.to_owned(), after.to_owned())
        };
        // The end nearest to the cursor.
        let mut start = before.as_str();
        while width_of(start) >= room {
            let mut rest = start.chars();
            rest.next();
            start = rest.as_str();
        }
        let column = width_of(start);
        let mut line = start.to_owned();
        for c in after.chars() {
            if width_of(&line) + width(c) > room {
                break;
            }
            line.push(c);
        }
        (line, column)
    }
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
