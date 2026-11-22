//! JSON logs on stderr, one object per line, only before `execve` (after it azukari is
//! gone). Callers never pass a value, its length or a prefix: the fields are names,
//! references, reasons and timings. Level from `AZUKARI_LOG`, `error` by default, so an
//! MCP client's log stays quiet.

use serde_json::{Map, Value};
use std::cell::RefCell;
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum Level {
    Off,
    #[default]
    Error,
    Warn,
    Info,
    Debug,
}

impl Level {
    pub fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "error" => Some(Self::Error),
            "warn" => Some(Self::Warn),
            "info" => Some(Self::Info),
            "debug" => Some(Self::Debug),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
        }
    }
}

pub struct Logger {
    level: Level,
    sink: RefCell<Box<dyn Write>>,
}

impl std::fmt::Debug for Logger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Logger")
            .field("level", &self.level)
            .finish_non_exhaustive()
    }
}

impl Logger {
    pub fn new(level: Level, sink: Box<dyn Write>) -> Self {
        Self {
            level,
            sink: RefCell::new(sink),
        }
    }

    pub fn stderr(level: Level) -> Self {
        Self::new(level, Box::new(std::io::stderr()))
    }

    pub fn enabled(&self, level: Level) -> bool {
        level != Level::Off && level <= self.level
    }

    /// Writes `{"ts_ms":…,"level":…,"event":…, …fields}`. `fields` should be an object;
    /// its own `ts_ms`/`level`/`event` keys cannot override the envelope.
    pub fn log(&self, level: Level, event: &str, fields: Value) {
        if !self.enabled(level) {
            return;
        }
        let ts_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| {
                u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
            });
        let mut object = Map::new();
        object.insert("ts_ms".into(), Value::from(ts_ms));
        object.insert("level".into(), Value::from(level.name()));
        object.insert("event".into(), Value::from(event));
        if let Value::Object(fields) = fields {
            for (key, value) in fields {
                object.entry(key).or_insert(value);
            }
        }
        let Ok(mut line) = serde_json::to_vec(&Value::Object(object)) else {
            return;
        };
        line.push(b'\n');
        // A log write that fails (closed stderr) must not stop the launch.
        let mut sink = self.sink.borrow_mut();
        let _ = sink.write_all(&line);
        let _ = sink.flush();
    }
}

/// A sink that keeps what was written, for tests.
#[cfg(test)]
#[derive(Clone, Default, Debug)]
pub struct MemorySink(std::rc::Rc<RefCell<Vec<u8>>>);

#[cfg(test)]
impl MemorySink {
    pub fn contents(&self) -> String {
        String::from_utf8_lossy(&self.0.borrow()).into_owned()
    }
}

#[cfg(test)]
impl Write for MemorySink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "log_tests.rs"]
mod tests;
