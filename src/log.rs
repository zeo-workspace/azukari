//! JSON logs on stderr (stub).
use std::io::Write;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum Level { Off, #[default] Error, Warn, Info, Debug }

impl Level {
    pub fn parse(_text: &str) -> Option<Self> { unimplemented!() }
}

pub struct Logger;

impl std::fmt::Debug for Logger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("Logger") }
}

impl Logger {
    pub fn new(_level: Level, _sink: Box<dyn Write>) -> Self { unimplemented!() }
    pub fn stderr(_level: Level) -> Self { unimplemented!() }
    pub fn enabled(&self, _level: Level) -> bool { unimplemented!() }
    pub fn log(&self, _level: Level, _event: &str, _fields: serde_json::Value) { unimplemented!() }
}

#[cfg(test)]
#[derive(Clone, Default, Debug)]
pub struct MemorySink(std::rc::Rc<std::cell::RefCell<Vec<u8>>>);

#[cfg(test)]
impl MemorySink {
    pub fn contents(&self) -> String { String::from_utf8_lossy(&self.0.borrow()).into_owned() }
}

#[cfg(test)]
impl Write for MemorySink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> { self.0.borrow_mut().extend_from_slice(buf); Ok(buf.len()) }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}

#[cfg(test)]
#[path = "log_tests.rs"]
mod tests;
