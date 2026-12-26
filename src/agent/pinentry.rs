//! The password window: pinentry, the program GPG uses, spoken to in its own line protocol.

use super::language::Language;
use super::screen::{ANSWER_TIME, command, end, line_to_window};
use super::window::PasswordFor;
use super::words;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use zeroize::Zeroizing;

#[expect(
    clippy::disallowed_methods,
    reason = "a window of the agent; no MCP pipe here"
)]
pub fn ask_password(
    pinentry: &Path,
    what: &PasswordFor,
) -> Result<Option<Zeroizing<String>>, String> {
    let language = Language::of_the_desktop();
    let words::Password {
        title,
        text,
        prompt,
        repeat,
    } = words::password(what, language);
    let (input, theirs) = line_to_window()?;
    let (output, their_answers) = line_to_window()?;
    let mut child = command(pinentry)
        .stdin(theirs)
        .stdout(their_answers)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("pinentry did not start: {e}"))?;
    let mut talk = Assuan { input, output };
    let result = (|| {
        talk.answer()?;
        talk.say(&format!("SETTITLE azukari: {}", escape(title)))?;
        talk.say(&format!("SETDESC {}", escape(&text)))?;
        talk.say(&format!("SETPROMPT {prompt}"))?;
        // A pinentry has its own words for these, in English unless it was translated.
        if language == Language::Portuguese {
            talk.say("SETOK OK")?;
            talk.say("SETCANCEL Cancelar")?;
        }
        // Without it, a password left on screen holds every later request.
        let _ = talk.say(&format!("SETTIMEOUT {}", ANSWER_TIME.as_secs()));
        if repeat {
            let again = language.pick("Again:", "De novo:");
            let unequal = language.pick("The two are not equal", "As duas não são iguais");
            talk.say(&format!("SETREPEAT {again}"))?;
            talk.say(&format!("SETREPEATERROR {unequal}"))?;
        }
        talk.say("GETPIN")
    })();
    end(&mut child);
    match result {
        Ok(value) => Ok(value.filter(|value| !value.is_empty())),
        // GPG's codes: 99 cancelled, 62 timed out. The upper bits name the source.
        Err(Talk::Refused(code)) if matches!(code & 0xffff, 62 | 99 | 114) => Ok(None),
        Err(Talk::Refused(code)) => Err(format!("pinentry refused: {code}")),
        Err(Talk::Broken(detail)) => Err(format!("pinentry: {detail}")),
    }
}

enum Talk {
    Refused(u32),
    Broken(String),
}

/// The line protocol of GPG's helpers.
struct Assuan<I, O> {
    input: I,
    output: O,
}

impl<I: Write, O: Read> Assuan<I, O> {
    fn say(&mut self, line: &str) -> Result<Option<Zeroizing<String>>, Talk> {
        self.input
            .write_all(format!("{line}\n").as_bytes())
            .and_then(|()| self.input.flush())
            .map_err(|e| Talk::Broken(e.to_string()))?;
        self.answer()
    }

    /// Up to `OK` or `ERR`; the data in between.
    fn answer(&mut self) -> Result<Option<Zeroizing<String>>, Talk> {
        let mut data: Option<Zeroizing<Vec<u8>>> = None;
        loop {
            let line = self.line()?;
            if line.as_slice() == b"OK" || line.starts_with(b"OK ") {
                return data
                    .map(|bytes| {
                        std::str::from_utf8(&bytes)
                            .map(|text| Zeroizing::new(text.to_owned()))
                            .map_err(|_| Talk::Broken("the answer is not text".to_owned()))
                    })
                    .transpose();
            }
            if let Some(rest) = line.strip_prefix(b"ERR ") {
                let code = std::str::from_utf8(rest)
                    .ok()
                    .and_then(|text| text.split(' ').next()?.parse().ok());
                return Err(Talk::Refused(code.unwrap_or(0)));
            }
            if let Some(rest) = line.strip_prefix(b"D ") {
                let kept = data.get_or_insert_with(|| Zeroizing::new(Vec::with_capacity(8192)));
                unescape(rest, kept);
            }
        }
    }

    /// Byte by byte: a buffered reader would keep a copy of the password.
    fn line(&mut self) -> Result<Zeroizing<Vec<u8>>, Talk> {
        let mut line = Zeroizing::new(Vec::with_capacity(4096));
        let mut byte = [0u8; 1];
        loop {
            match self.output.read(&mut byte) {
                Ok(0) => return Err(Talk::Broken("it ended".to_owned())),
                Ok(_) if byte[0] == b'\n' => return Ok(line),
                Ok(_) if line.len() < 4096 => line.push(byte[0]),
                Ok(_) => return Err(Talk::Broken("a line is too long".to_owned())),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(Talk::Broken(error.to_string())),
            }
        }
    }
}

fn escape(text: &str) -> String {
    text.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

fn unescape(bytes: &[u8], out: &mut Vec<u8>) {
    let mut rest = bytes;
    while let Some((&first, tail)) = rest.split_first() {
        let code = (first == b'%')
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        if let Some(byte) = code {
            out.push(byte);
            rest = &tail[2..];
        } else {
            out.push(first);
            rest = tail;
        }
    }
}

#[cfg(test)]
#[path = "pinentry_tests.rs"]
mod tests;
