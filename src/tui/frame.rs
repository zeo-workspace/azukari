//! What the screen shows, as lines of styled text, and the bytes that draw it.

use super::text::{cut, width_of};
use crate::check::escape;
use std::fmt::Write as _;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Style {
    #[default]
    Plain,
    Bold,
    Dim,
    /// The row the cursor is on.
    Chosen,
    Warning,
    Error,
    Good,
}

impl Style {
    fn code(self) -> &'static str {
        match self {
            Self::Plain => "0",
            Self::Bold => "0;1",
            Self::Dim => "0;2",
            Self::Chosen => "0;7",
            Self::Warning => "0;33",
            Self::Error => "0;31",
            Self::Good => "0;32",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Line(Vec<(String, Style)>);

impl Line {
    pub fn new(text: &str, style: Style) -> Self {
        Self::default().then(text, style)
    }

    /// Everything shown goes through here, so nothing shown can drive the terminal.
    pub fn then(mut self, text: &str, style: Style) -> Self {
        self.0.push((escape(text), style));
        self
    }

    #[cfg(test)]
    pub fn text(&self) -> String {
        self.0.iter().map(|(text, _)| text.as_str()).collect()
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Frame {
    pub lines: Vec<Line>,
    /// Row and column, from 0.
    pub cursor: Option<(usize, usize)>,
}

impl Frame {
    pub fn push(&mut self, text: &str, style: Style) {
        self.lines.push(Line::new(text, style));
    }

    pub fn blank(&mut self) {
        self.lines.push(Line::default());
    }

    /// The bytes that draw it, over whatever is there. The two marks around it let a terminal
    /// show it in one go.
    pub fn paint(&self, columns: usize, rows: usize) -> String {
        let mut out = String::from("\x1b[?2026h\x1b[?25l\x1b[H");
        for row in 0..rows {
            if row > 0 {
                out.push_str("\r\n");
            }
            let mut room = columns;
            for (text, style) in self.lines.get(row).map_or(&[][..], |line| &line.0) {
                let text = cut(text, room);
                room -= width_of(&text).min(room);
                // Writing to a String cannot fail, here and below.
                let _ = write!(out, "\x1b[{}m{text}", style.code());
            }
            out.push_str("\x1b[0m");
            if room > 0 {
                out.push_str("\x1b[K");
            }
        }
        if let Some((row, column)) = self.cursor {
            let (row, column) = (row.min(rows - 1) + 1, column.min(columns - 1) + 1);
            let _ = write!(out, "\x1b[{row};{column}H\x1b[?25h");
        }
        out.push_str("\x1b[?2026l");
        out
    }
}
