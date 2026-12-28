//! `azukari agent`: the gatekeeper. A small process of the user's session that opens the
//! safe once, asks in one window about everything requested together, and remembers the
//! answer for a limited time. The command line talks to it over a socket.

mod around;
pub mod attach;
pub mod broker;
mod calls;
pub mod client;
pub mod commands;
mod dialog;
pub mod grants;
pub mod helper;
mod jail;
pub mod language;
mod manage;
pub mod peer;
pub mod pinentry;
pub mod screen;
pub mod seat;
pub mod server;
mod show;
mod table;
#[cfg(test)]
mod test_broker;
mod unlock;
pub mod unpinned;
pub mod vault;
pub mod warning;
pub mod watch;
mod weigh;
pub mod window;
pub mod wire;
pub mod words;
