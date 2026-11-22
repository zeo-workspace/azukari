//! The `secret://SERVICE/ACCOUNT` grammar (stub).
use std::ops::Range;

pub const MAX_REFERENCE_LEN: usize = 1024;

#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Reference {
    service: String,
    account: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RefError {
    NotAReference,
    MissingAccount,
    EmptyService,
    EmptyAccount,
    ExtraSegment,
    InvalidChar { offset: usize },
    BadEscape { offset: usize },
    NotUtf8,
    ControlChar,
    TooLong,
}

impl RefError {
    pub fn code(&self) -> &'static str {
        unimplemented!()
    }
}

impl Reference {
    pub fn new(_service: &str, _account: &str) -> Result<Self, RefError> {
        unimplemented!()
    }
    pub fn service(&self) -> &str {
        &self.service
    }
    pub fn account(&self) -> &str {
        &self.account
    }
}

impl std::fmt::Display for Reference {
    fn fmt(&self, _f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        unimplemented!()
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Embedded {
    pub range: Range<usize>,
    pub parsed: Result<Reference, RefError>,
}

pub fn parse(_text: &str) -> Result<Reference, RefError> {
    unimplemented!()
}
pub fn parse_bytes(_bytes: &[u8]) -> Result<Reference, RefError> {
    unimplemented!()
}
pub fn scheme_len(_bytes: &[u8]) -> Option<usize> {
    unimplemented!()
}
pub fn contains_scheme(_bytes: &[u8]) -> bool {
    unimplemented!()
}
pub fn scan(_text: &str) -> Vec<Embedded> {
    unimplemented!()
}

#[cfg(test)]
#[path = "reference_tests.rs"]
mod tests;
