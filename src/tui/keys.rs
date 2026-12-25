//! What a terminal sends for each key.

use zeroize::Zeroizing;

/// The longest text taken from one paste.
const MAX_PASTE: usize = 512 * 1024;
const PASTE_END: &[u8] = b"\x1b[201~";

#[derive(Clone, PartialEq, Eq)]
pub enum Key {
    Char(char),
    /// Of the letter, in lower case.
    Ctrl(char),
    Enter,
    Escape,
    Tab,
    BackTab,
    Backspace,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Paste(Zeroizing<String>),
}

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Typed passwords come through here.
        f.write_str(match self {
            Self::Char(_) => "Char",
            Self::Paste(_) => "Paste",
            Self::Escape => "Escape",
            Self::Enter => "Enter",
            _ => "Key",
        })
    }
}

/// Bytes in, keys out. A key may arrive in two parts.
#[derive(Default)]
pub struct Decoder {
    pending: Zeroizing<Vec<u8>>,
}

impl std::fmt::Debug for Decoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Decoder")
    }
}

/// The first key of some bytes, and how many it took.
enum Step {
    Key(Key, usize),
    /// Nothing this program uses.
    Skip(usize),
    Wait,
}

impl Decoder {
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Key> {
        let mut all = Zeroizing::new(Vec::with_capacity(self.pending.len() + bytes.len()));
        all.extend_from_slice(&self.pending);
        all.extend_from_slice(bytes);
        let mut keys = Vec::new();
        let mut rest = all.as_slice();
        while !rest.is_empty() {
            let taken = match step(rest) {
                Step::Key(key, taken) => {
                    keys.push(key);
                    taken
                }
                Step::Skip(taken) => taken,
                Step::Wait => break,
            };
            rest = &rest[taken..];
        }
        self.pending = Zeroizing::new(rest.to_vec());
        keys
    }

    /// Whether it waits for the rest of a key.
    pub fn is_waiting(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Nothing more came for a moment: a lone ESC is the Escape key.
    pub fn settle(&mut self) -> Option<Key> {
        if self.pending.as_slice() == b"\x1b" {
            self.pending.clear();
            return Some(Key::Escape);
        }
        if !self.pending.starts_with(b"\x1b[200~") {
            self.pending.clear();
        }
        None
    }
}

fn step(bytes: &[u8]) -> Step {
    let Some(&first) = bytes.first() else {
        return Step::Wait;
    };
    match first {
        b'\x1b' => escape(bytes),
        b'\r' | b'\n' => Step::Key(Key::Enter, 1),
        b'\t' => Step::Key(Key::Tab, 1),
        8 | 127 => Step::Key(Key::Backspace, 1),
        1..=26 => Step::Key(Key::Ctrl(char::from(first - 1 + b'a')), 1),
        0..=31 => Step::Skip(1),
        _ => character(bytes),
    }
}

fn character(bytes: &[u8]) -> Step {
    let long = match bytes[0] {
        0..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        _ => return Step::Skip(1),
    };
    let Some(part) = bytes.get(..long) else {
        return Step::Wait;
    };
    let c = std::str::from_utf8(part)
        .ok()
        .and_then(|t| t.chars().next());
    c.map_or(Step::Skip(1), |c| Step::Key(Key::Char(c), long))
}

fn escape(bytes: &[u8]) -> Step {
    let (kind, rest) = match bytes {
        [_, kind, rest @ ..] => (*kind, rest),
        _ => return Step::Wait,
    };
    if kind == b'O' {
        return match rest.first() {
            None => Step::Wait,
            Some(&last) => named(b"", last, 3),
        };
    }
    if kind != b'[' {
        // Alt and a key: not used here, and not to be taken for the key alone.
        return Step::Skip(2);
    }
    let Some(end) = rest.iter().position(|b| (0x40..=0x7e).contains(b)) else {
        return Step::Wait;
    };
    if &rest[..=end] == b"200~" {
        return paste(bytes, 2 + end + 1);
    }
    named(&rest[..end], rest[end], 2 + end + 1)
}

fn paste(bytes: &[u8], start: usize) -> Step {
    let body = &bytes[start..];
    let Some(end) = body.windows(PASTE_END.len()).position(|w| w == PASTE_END) else {
        return if body.len() > MAX_PASTE {
            Step::Skip(bytes.len())
        } else {
            Step::Wait
        };
    };
    let taken = start + end + PASTE_END.len();
    std::str::from_utf8(&body[..end]).map_or(Step::Skip(taken), |text| {
        // Terminals send a pasted line break as a carriage return.
        let text = Zeroizing::new(text.replace("\r\n", "\n").replace('\r', "\n"));
        Step::Key(Key::Paste(text), taken)
    })
}

fn named(numbers: &[u8], last: u8, taken: usize) -> Step {
    // `1;5A` is Up with Ctrl held: the same key here.
    let number = numbers.split(|&b| b == b';').next().unwrap_or_default();
    let key = match (last, number) {
        (b'A', _) => Key::Up,
        (b'B', _) => Key::Down,
        (b'C', _) => Key::Right,
        (b'D', _) => Key::Left,
        (b'H', _) | (b'~', b"1" | b"7") => Key::Home,
        (b'F', _) | (b'~', b"4" | b"8") => Key::End,
        (b'Z', _) => Key::BackTab,
        (b'~', b"3") => Key::Delete,
        (b'~', b"5") => Key::PageUp,
        (b'~', b"6") => Key::PageDown,
        _ => return Step::Skip(taken),
    };
    Step::Key(key, taken)
}

#[cfg(test)]
#[path = "keys_tests.rs"]
mod tests;
