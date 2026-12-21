//! `azukari agent`: the gatekeeper. A small process of the user's session that opens the
//! safe once, asks in one window about everything requested together, and remembers the
//! answer for a limited time. The command line talks to it over a socket.

mod around;
pub mod broker;
pub mod client;
pub mod commands;
pub mod grants;
pub mod peer;
pub mod screen;
pub mod server;
pub mod unpinned;
pub mod watch;
pub mod wire;
