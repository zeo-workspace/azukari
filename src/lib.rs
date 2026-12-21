//! azukari resolves `secret://SERVICE/ACCOUNT` references found in its own environment
//! from the Secret Service, then replaces itself with the real command.

pub mod app;
pub mod check;
pub mod cli;
pub mod exec;
#[cfg(feature = "test-support")]
pub mod fixture;
pub mod get;
pub mod headers;
pub mod import;
pub mod log;
pub mod oo7_store;
pub mod plaintext;
pub mod reference;
pub mod resolve;
pub mod store;

#[cfg(test)]
mod test_util;
