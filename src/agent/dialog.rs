//! The approval window and the one that confirms a change, in the desktop's own toolkit:
//! Kirigami run by Qt's `qml`, or GTK 4 run by GNOME's `gjs`. Both are texts of ours, given
//! names only, and answer with one line that starts with a word made for that question.

use super::language::Language;
use super::screen::{ANSWER_TIME, command, end, line_to_window};
use super::window::{Change, Decision, Item, Question, Scope};
use super::words;
use crate::check::escape as visible;
use crate::exec::sealed_memfd;
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read};
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::Stdio;
use std::sync::mpsc::channel;
use std::time::Duration;

const KIRIGAMI_ASK: &str = include_str!("../../assets/ask.qml");
const KIRIGAMI_CONFIRM: &str = include_str!("../../assets/confirm.qml");
/// Both questions, told apart by the request.
const GTK: &str = include_str!("../../assets/ask.js");
/// Where the request goes in each text.
const REQUEST: &str = "null // AZUKARI-REQUEST";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Toolkit {
    Kirigami,
    Gtk,
}

#[derive(Deserialize)]
struct Released {
    release: Vec<usize>,
    folders: Vec<usize>,
    lasts: String,
}

#[derive(Deserialize)]
struct Confirmed {
    yes: bool,
}

pub fn ask_approval(
    toolkit: Toolkit,
    program: &Path,
    question: &Question,
) -> Result<Option<Decision>, String> {
    let language = Language::of_the_desktop();
    let request = json!({
        "heading": words::asks(&visible(&question.program), question, language),
        "folder": visible(&question.folder),
        "folders": folders(question),
        "can_last": question.can_last(),
        "items": rows(question, language),
        "words": words::fixed(language),
    });
    let text = match toolkit {
        Toolkit::Kirigami => KIRIGAMI_ASK,
        Toolkit::Gtk => GTK,
    };
    let Some(answer) = show(toolkit, program, text, request)? else {
        return Ok(None);
    };
    let answer: Released = understood(&answer)?;
    Ok((!answer.release.is_empty()).then(|| Decision {
        released: answer.release,
        folders: (!question.folders.is_empty()).then_some(answer.folders),
        scope: Scope::of(&answer.lasts),
    }))
}

pub fn ask_change(toolkit: Toolkit, program: &Path, change: &Change) -> Result<bool, String> {
    let language = Language::of_the_desktop();
    let texts = change.texts(language);
    let lines: Vec<String> = texts.lines.iter().map(|line| visible(line)).collect();
    let request = json!({
        "heading": visible(&texts.title),
        "asked_by": words::asked_by(&visible(&change.program), language),
        "lines": lines,
        "action": texts.action,
        "words": words::fixed(language),
    });
    let text = match toolkit {
        Toolkit::Kirigami => KIRIGAMI_CONFIRM,
        Toolkit::Gtk => GTK,
    };
    let Some(answer) = show(toolkit, program, text, request)? else {
        return Ok(false);
    };
    Ok(understood::<Confirmed>(&answer)?.yes)
}

fn understood<'a, T: Deserialize<'a>>(answer: &'a str) -> Result<T, String> {
    serde_json::from_str(answer).map_err(|_| "the window answered nonsense".to_owned())
}

fn folders(question: &Question) -> Vec<Value> {
    let folders = question.folders.iter();
    folders
        .map(|one| json!({"name": visible(&one.folder), "items": one.items}))
        .collect()
}

fn rows(question: &Question, language: Language) -> Vec<Value> {
    let rows = question.items.iter().enumerate();
    rows.map(|(at, item)| {
        let mut row = row(item, question.folders.len(), language);
        row["only"] = json!(visible(&words::only_in(question, at, language)));
        row
    })
    .collect()
}

fn row(item: &Item, folders: usize, language: Language) -> Value {
    let about: Vec<String> = [&item.variable, &item.about, &item.place]
        .into_iter()
        .filter(|text| !text.is_empty() && **text != item.title)
        .map(|text| visible(text))
        .collect();
    let warnings = item.warnings.iter();
    let warnings: Vec<String> = warnings
        .map(|one| words::warning(&one.why, language))
        .collect();
    let jailed = item.jailed.as_ref();
    let options: Vec<String> = jailed
        .iter()
        .flat_map(|jailed| &jailed.options)
        .map(|option| visible(option))
        .collect();
    json!({
        "name": visible(&item.title),
        "about": about.join(" · "),
        "command": visible(item.runs()),
        "jail": jailed.map_or_else(String::new, |jailed| visible(&words::jail(jailed, language))),
        "count": jailed.map_or_else(String::new, |jailed| words::options(jailed, language)),
        "options": options.join("\n"),
        "note": words::note(item.policy, folders, language),
        "without": words::without(item, language),
        "warning": visible(&warnings.join(". ")),
    })
}

/// `window` with the request in it. JSON is JavaScript too; the escapes keep every
/// character that could end a line or hide text out of the program.
fn window_text(window: &str, request: &Value) -> Result<String, String> {
    use std::fmt::Write as _;
    let mut json = String::new();
    for c in request.to_string().chars() {
        if c.is_ascii() {
            json.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                // Writing to a String cannot fail.
                let _ = write!(json, "\\u{unit:04x}");
            }
        }
    }
    let (before, after) = window
        .split_once(REQUEST)
        .ok_or("the window has no place for the request")?;
    Ok(format!("{before}({json}){after}"))
}

fn random_word() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    rustix::rand::getrandom(&mut bytes, rustix::rand::GetRandomFlags::empty())
        .map_err(|e| e.to_string())?;
    Ok(format!("azukari-{:032x}:", u128::from_le_bytes(bytes)))
}

/// What the window answered, or `None` when nobody did in time.
#[expect(
    clippy::disallowed_methods,
    reason = "a window of the agent; no MCP pipe here"
)]
fn show(
    toolkit: Toolkit,
    program: &Path,
    window: &str,
    mut request: Value,
) -> Result<Option<String>, String> {
    let nonce = random_word()?;
    request["nonce"] = json!(nonce);
    request["seconds"] = json!(ANSWER_TIME.as_secs());
    // From memory, so that no file on disk decides what the window shows.
    // The request is in it too: a command line is there for every user to read.
    let text = window_text(window, &request)?;
    let window = sealed_memfd("window", text.as_bytes()).map_err(|e| e.to_string())?;
    rustix::io::fcntl_setfd(&window, rustix::io::FdFlags::empty()).map_err(|e| e.to_string())?;
    let (output, theirs) = line_to_window()?;
    let mut command = command(program);
    match toolkit {
        Toolkit::Kirigami => command
            // The built-in configuration, never one found in a folder.
            .args(["-c", "default"])
            // A cached compilation in the home folder would run instead of the text above.
            .env("QML_DISABLE_DISK_CACHE", "1")
            .env("QT_LOGGING_RULES", "qml.debug=true;js.debug=true"),
        Toolkit::Gtk => command.arg("-m"),
    };
    let started = command
        .arg(format!("/proc/self/fd/{}", window.as_raw_fd()))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(theirs)
        .spawn();
    // It holds the other end of the line: kept, the window's death would never be seen.
    drop(command);
    drop(window);
    let mut child = started.map_err(|e| format!("the window did not start: {e}"))?;
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let mut last = String::new();
        for line in BufReader::new(output.take(1024 * 1024)).lines() {
            let Ok(line) = line else { break };
            if let Some((_, answer)) = line.split_once(&nonce) {
                let _ = send.send(Ok(answer.to_owned()));
                return;
            }
            last = line;
        }
        let _ = send.send(Err(last));
    });
    let answer = receive.recv_timeout(ANSWER_TIME + Duration::from_secs(10));
    end(&mut child);
    match answer {
        Ok(Ok(text)) => Ok(Some(text)),
        Ok(Err(last)) => Err(format!("the window ended without an answer: {last}")),
        Err(_) => Ok(None),
    }
}

#[cfg(test)]
#[path = "dialog_tests.rs"]
mod tests;
