//! azukari keeps secrets in `KeePass` files, one per project, and hands each to the command
//! that needs it: a file holds a reference, `[azukari:VARIABLE:ID]`, and the value reaches
//! the command's environment after the operator agrees.

pub mod agent;
pub mod agent_store;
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
pub mod plaintext;
pub mod reference;
pub mod resolve;
pub mod safe;
pub mod secret;
pub mod store;
pub mod tui;

#[cfg(test)]
mod test_util;
