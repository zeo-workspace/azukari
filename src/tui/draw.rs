//! The screens, as frames.

use super::asked::{Asked, LASTS};
use super::form::{Field, Form, POLICIES};
use super::frame::{Frame, Line, Style};
use super::state::{App, Entry, Screen};
use super::text::{column, cut, width_of, wrap};
use crate::agent::language::Language::English;
use crate::agent::seat::Asking;
use crate::agent::window::{Change, Question};
use crate::agent::wire::WireSecret;
use crate::agent::words;
use crate::check::escape;
use crate::reference::Reference;
use crate::secret::Policy;
use std::time::Instant;

const LABEL: usize = 11;

/// Columns and rows.
type Size = (usize, usize);

pub fn draw(app: &App, columns: usize, rows: usize, now: Instant) -> Frame {
    let mut frame = Frame::default();
    if let Some(asked) = &app.asked {
        match &asked.question {
            Asking::Release(question) => release(&mut frame, asked, question, (columns, rows), now),
            Asking::Change(change) => confirm(&mut frame, asked, change, (columns, rows), now),
            Asking::Password(what) => {
                let words::Password {
                    title,
                    text,
                    prompt,
                    ..
                } = words::password(what, English);
                heading(&mut frame, title, asked, columns, now);
                for line in text.lines().flat_map(|line| wrap(line, columns)) {
                    frame.push(&line, Style::Plain);
                }
                frame.blank();
                let prompt = if asked.is_again() { "Again:" } else { prompt };
                typed(&mut frame, prompt, &asked.input, columns);
                if asked.unequal {
                    frame.push("The two were not equal. Choose it again.", Style::Error);
                }
                let foot = foot((columns, rows), &[], "Enter accept  ·  Esc cancel");
                stand(&mut frame, rows, foot);
            }
        }
        return frame;
    }
    match &app.screen {
        Screen::Password(entry) => password(&mut frame, app, entry, columns, rows),
        Screen::List | Screen::Search => list(&mut frame, app, columns, rows),
        Screen::Form(form) => fill(&mut frame, form, columns, rows),
    }
    frame
}

/// A line with something at both ends.
fn ends(left: &str, right: &str, columns: usize, style: Style) -> Line {
    let left = cut(left, columns.saturating_sub(width_of(right) + 2));
    let gap = columns.saturating_sub(width_of(&left) + width_of(right));
    Line::new(&left, style).then(&(" ".repeat(gap) + right), Style::Dim)
}

/// The last rows of the screen: `lines`, and the keys.
fn foot(size: Size, lines: &[(String, Style)], keys: &str) -> Vec<Line> {
    let (columns, rows) = size;
    let mut last: Vec<Line> = lines
        .iter()
        .flat_map(|(text, style)| {
            let parts = wrap(text, columns).into_iter();
            parts.map(|part| Line::new(&part, *style))
        })
        .collect();
    last.push(Line::new(&cut(keys, columns), Style::Dim));
    // In a window with no room for all, some of what is above stays in sight.
    let extra = last.len().saturating_sub(rows.div_ceil(2).max(1));
    last.drain(..extra);
    last
}

/// Fills the screen down to `foot`, which ends it.
fn stand(frame: &mut Frame, rows: usize, foot: Vec<Line>) {
    frame
        .lines
        .resize(rows.saturating_sub(foot.len()), Line::default());
    frame.lines.extend(foot);
}

/// A label, the text being typed, and the cursor in it.
fn typed(frame: &mut Frame, label: &str, input: &super::text::Input, columns: usize) {
    let label = format!("{label} ");
    let start = width_of(&label);
    let (text, at) = input.shown(columns.saturating_sub(start + 1));
    frame.cursor = Some((frame.lines.len(), start + at));
    frame
        .lines
        .push(Line::new(&label, Style::Bold).then(&text, Style::Plain));
}

fn heading(frame: &mut Frame, title: &str, asked: &Asked, columns: usize, now: Instant) {
    let left = format!("{} s left", asked.left(now));
    frame.lines.push(ends(title, &left, columns, Style::Bold));
    frame.blank();
}

fn password(frame: &mut Frame, app: &App, entry: &Entry, columns: usize, rows: usize) {
    frame.push("azukari", Style::Bold);
    frame.blank();
    let text = match (entry.creates, entry.first.is_some()) {
        (false, _) => "The password of the safe.",
        (true, false) => {
            "There is no safe yet. Choose its password: nobody can recover it for you, so \
             keep a copy with your other important ones."
        }
        (true, true) => "The same password again.",
    };
    for line in wrap(text, columns) {
        frame.push(&line, Style::Plain);
    }
    frame.blank();
    if entry.busy {
        frame.push("Opening…", Style::Dim);
    } else {
        typed(frame, "Password:", &entry.input, columns);
    }
    let foot = foot((columns, rows), &notice(app), "Enter accept  ·  Esc quit");
    stand(frame, rows, foot);
}

fn notice(app: &App) -> Vec<(String, Style)> {
    app.notice
        .iter()
        .map(|notice| {
            let style = if notice.bad {
                Style::Error
            } else {
                Style::Good
            };
            (notice.text.clone(), style)
        })
        .collect()
}

fn list(frame: &mut Frame, app: &App, columns: usize, rows: usize) {
    let folder = app.folder.display().to_string();
    frame.lines.push(ends(
        &format!("azukari  {folder}"),
        &state(app),
        columns,
        Style::Bold,
    ));
    if matches!(app.screen, Screen::Search) || !app.search.text().is_empty() {
        let cursor = frame.cursor;
        typed(frame, "Search:", &app.search, columns);
        if !matches!(app.screen, Screen::Search) {
            frame.cursor = cursor;
        }
    }
    frame.blank();

    let chosen = app.chosen_secret();
    let mut lines = Vec::new();
    let mut at = 0;
    for (place, inside) in app.groups() {
        let folders: Vec<String> = place
            .place
            .folders
            .iter()
            .map(|folder| folder.display().to_string())
            .collect();
        lines.push(
            Line::new(&place.place.name, Style::Bold)
                .then(&format!("  {}", folders.join(", ")), Style::Dim),
        );
        if inside.is_empty() {
            lines.push(Line::new("  Nothing yet: a adds a secret", Style::Dim));
        }
        for secret in inside {
            let is_chosen = chosen.is_some_and(|one| std::ptr::eq(one, secret));
            if is_chosen {
                at = lines.len();
            }
            lines.push(row(secret, is_chosen, columns));
        }
        lines.push(Line::default());
    }
    if lines.is_empty() {
        let text = if app.search.text().is_empty() {
            "Nothing yet: a adds a secret"
        } else {
            "Nothing matches."
        };
        lines.push(Line::new(text, Style::Dim));
    }

    let mut about = notice(app);
    if let Some(secret) = chosen {
        about.splice(0..0, details(secret, columns));
    }
    let keys =
        "a add · e edit · v new value · d remove · / search · p every project · l lock · q quit";
    let foot = foot((columns, rows), &about, keys);
    let room = rows.saturating_sub(frame.lines.len() + foot.len());
    // The chosen one stays in sight, with some of what is around it.
    let start = at
        .saturating_sub(room / 2)
        .min(lines.len().saturating_sub(room));
    frame.lines.extend(lines.into_iter().skip(start).take(room));
    stand(frame, rows, foot);
}

fn state(app: &App) -> String {
    let Some(status) = app.status.as_ref().filter(|status| status.open) else {
        return "closed".to_owned();
    };
    let minutes = status
        .places
        .iter()
        .map(|place| place.closes_in_s / 60)
        .min()
        .unwrap_or_default();
    let answers = if app.all_sessions {
        "answering for every session · "
    } else {
        ""
    };
    format!("{answers}open for {} h {} min", minutes / 60, minutes % 60)
}

fn row(secret: &WireSecret, chosen: bool, columns: usize) -> Line {
    let details = &secret.details;
    let mark = if chosen { "› " } else { "  " };
    let style = if chosen { Style::Chosen } else { Style::Plain };
    let mut notes = Vec::new();
    if let Some(day) = details.expires {
        let word = if secret.expired { "expired" } else { "until" };
        notes.push(format!("{word} {day}"));
    }
    if details.policy != Policy::default() {
        notes.push(details.policy.word().to_owned());
    }
    let room = columns.saturating_sub(4);
    let title = column(details.title(), room * 3 / 10);
    let variable = column(&details.variable, room * 3 / 10);
    let about = column(&details.about(), room * 2 / 10);
    let notes = cut(&notes.join(" · "), room * 2 / 10);
    Line::new(&format!("{mark}{title} {variable} {about} {notes}"), style)
}

fn details(secret: &WireSecret, columns: usize) -> Vec<(String, Style)> {
    let details = &secret.details;
    let reference = Reference::new(secret.id.clone(), Some(&details.variable));
    let mut lines = vec![
        ("─".repeat(columns), Style::Dim),
        (reference.to_string(), Style::Bold),
    ];
    let mut add = |text: String| {
        lines.extend(
            wrap(&text, columns)
                .into_iter()
                .map(|one| (one, Style::Plain)),
        );
    };
    let mut about = vec![format!("Asked for: {}", details.policy.word())];
    if !details.hosts.is_empty() {
        about.push(format!("sent only to {}", details.hosts.join(", ")));
    }
    if let Some(day) = details.expires {
        about.push(if secret.expired {
            format!("expired on {day}")
        } else {
            format!("works until {day}")
        });
    }
    add(about.join(" · "));
    if !details.note.is_empty() {
        let mut note = wrap(&details.note, columns);
        note.truncate(3);
        add(note.join("\n"));
    }
    lines
}

fn fill(frame: &mut Frame, form: &Form, columns: usize, rows: usize) {
    let title = form.editing.as_ref().map_or_else(
        || "New secret".to_owned(),
        |(_, details)| format!("Change {}", details.title()),
    );
    frame.push(&title, Style::Bold);
    frame.blank();
    for (index, (field, input)) in form.inputs.iter().enumerate() {
        let label = column(field.label(), LABEL);
        if index == form.at {
            typed(frame, &label, input, columns);
        } else {
            let (text, _) = input.shown(columns.saturating_sub(LABEL + 2));
            frame
                .lines
                .push(Line::new(&format!("{label} "), Style::Dim).then(&text, Style::Plain));
        }
    }
    let place = form.places.get(form.place).map_or("", |(name, _)| name);
    for (field, text) in [
        (Field::Policy, POLICIES[form.policy].1),
        (Field::Place, place),
    ] {
        let chosen = form.field() == field;
        let style = if chosen { Style::Chosen } else { Style::Plain };
        let label = if chosen { Style::Bold } else { Style::Dim };
        frame.lines.push(
            Line::new(&format!("{} ", column(field.label(), LABEL)), label)
                .then(&format!("‹ {text} ›"), style),
        );
    }
    let mut below = vec![(form.field().hint().to_owned(), Style::Dim)];
    if let Some(error) = &form.error {
        below.push((error.clone(), Style::Error));
    }
    let foot = foot(
        (columns, rows),
        &below,
        "Tab next · Ctrl-S save · Esc cancel",
    );
    stand(frame, rows, foot);
}

fn release(frame: &mut Frame, asked: &Asked, question: &Question, size: Size, now: Instant) {
    let (columns, rows) = size;
    let title = words::asks(&question.program, question, English);
    heading(frame, &title, asked, columns, now);
    let mut lines: Vec<Line> = Vec::new();
    let mut at = 0;
    if question.folders.is_empty() {
        frame.lines.pop();
        for line in wrap(&escape(&question.folder), columns) {
            frame.push(&line, Style::Dim);
        }
        frame.blank();
    } else {
        for (index, one) in question.folders.iter().enumerate() {
            let mut style = Style::Plain;
            if index == asked.at {
                at = lines.len();
                style = Style::Chosen;
            }
            let mark = ["[ ]", "[x]"][usize::from(asked.folders[index])];
            // Whole, as the command: two projects may differ in the middle.
            let folder = wrap(&escape(&one.folder), columns.saturating_sub(6));
            for (row, line) in folder.iter().enumerate() {
                let mark = if row == 0 { mark } else { "   " };
                lines.push(Line::new(&format!("  {mark} {line}"), style));
            }
        }
        lines.push(Line::default());
    }
    for (index, item) in question.items.iter().enumerate() {
        let mark = if asked.ticks[index] { "[x]" } else { "[ ]" };
        let style = if question.folders.len() + index == asked.at {
            at = lines.len();
            Style::Chosen
        } else {
            Style::Bold
        };
        lines.push(Line::new(&format!("  {mark} {}", item.title), style));
        let about: Vec<&str> = [&item.variable, &item.about, &item.place]
            .into_iter()
            .map(String::as_str)
            .filter(|text| !text.is_empty() && *text != item.title)
            .collect();
        // The command whole, never cut: the end is where a bad one would hide.
        let mut texts = vec![
            (about.join(" · "), Style::Dim),
            (item.runs().to_owned(), Style::Plain),
        ];
        if let Some(jailed) = &item.jailed {
            texts.push((words::jail(jailed, English), Style::Dim));
            texts.push((words::options(jailed, English), Style::Dim));
            let options = jailed.options.iter().filter(|_| asked.options);
            texts.extend(options.map(|option| (format!("  {option}"), Style::Dim)));
        }
        texts.push((words::only_in(question, index, English), Style::Dim));
        let note = words::note(item.policy, question.folders.len(), English);
        texts.push((note.to_owned(), Style::Dim));
        if !asked.ticks[index] {
            texts.push((words::without(item, English).to_owned(), Style::Plain));
        }
        let warnings = item.warnings.iter().map(|one| format!("! {}", one.text));
        texts.extend(warnings.map(|text| (text, Style::Warning)));
        for (text, style) in texts {
            let text = escape(&text);
            for line in wrap(&text, columns.saturating_sub(6))
                .iter()
                .filter(|l| !l.is_empty())
            {
                lines.push(Line::new(&format!("      {line}"), style));
            }
        }
        lines.push(Line::default());
    }
    let chosen = asked.chosen();
    let mut below = Vec::new();
    let mut keys = "↑ ↓ move · space tick".to_owned();
    if question.can_last() {
        let choices = LASTS.iter().enumerate().map(|(index, (_, text))| {
            let mark = if index == asked.lasts { "•" } else { " " };
            format!("({mark}) {text}")
        });
        let choices: Vec<String> = choices.collect();
        below.push((format!("Release for  {}", choices.join("  ")), Style::Plain));
        keys.push_str(" · ← → how long");
    }
    if question.items.iter().any(|item| item.jailed.is_some()) {
        keys.push_str(" · o options");
    }
    below.push((
        format!("r release {chosen}  ·  d deny (also Esc)"),
        Style::Bold,
    ));
    let foot = foot(size, &below, &keys);
    scrolled(frame, lines, at, rows.saturating_sub(foot.len()));
    stand(frame, rows, foot);
}

fn confirm(frame: &mut Frame, asked: &Asked, change: &Change, size: Size, now: Instant) {
    let (columns, rows) = size;
    heading(frame, &change.title, asked, columns, now);
    frame.lines.pop();
    frame.push(&format!("Asked by {}", change.program), Style::Dim);
    frame.blank();
    let lines = change
        .lines
        .iter()
        .flat_map(|line| wrap(&escape(line), columns))
        .map(|line| Line::new(&line, Style::Plain))
        .collect();
    let keys = format!("y {} · n cancel (also Esc)", change.action.to_lowercase());
    let foot = foot(size, &[], &keys);
    scrolled(frame, lines, 0, rows.saturating_sub(foot.len()));
    stand(frame, rows, foot);
}

/// Adds the lines that fit up to row `end`, from around `at`, and says what is left out.
fn scrolled(frame: &mut Frame, lines: Vec<Line>, at: usize, end: usize) {
    let room = end.saturating_sub(frame.lines.len());
    if lines.len() <= room {
        frame.lines.extend(lines);
        return;
    }
    let shown = room.saturating_sub(1);
    let start = at.min(lines.len().saturating_sub(shown));
    let below = lines.len() - start - shown.min(lines.len());
    frame
        .lines
        .extend(lines.into_iter().skip(start).take(shown));
    let more = format!("… {start} lines above, {below} below: the window is too small");
    frame.push(&more, Style::Warning);
}

#[cfg(test)]
#[path = "draw_tests.rs"]
mod tests;
