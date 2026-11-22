//! exec (stub).
use std::os::fd::{OwnedFd, RawFd};

pub fn sealed_memfd(_name: &str, _value: &[u8]) -> std::io::Result<OwnedFd> { unimplemented!() }
pub fn inheritable(_fd: OwnedFd) -> std::io::Result<RawFd> { unimplemented!() }
pub fn exit_code_for(_error: &std::io::Error) -> u8 { unimplemented!() }

#[cfg(test)]
#[path = "exec_tests.rs"]
mod tests;
