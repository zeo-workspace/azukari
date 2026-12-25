//! The launcher wired to the fixed in-memory store; built only with `test-support`.

use azukari::agent::client::Paths;
use azukari::agent_store::AgentStore;
use azukari::fixture::{SCRIPT, Script, Store};
use std::process::ExitCode;

fn main() -> ExitCode {
    let script = std::env::var_os(SCRIPT);
    let store = if script.is_some() {
        Store::Agent(AgentStore::new(Paths::from_env(|name| {
            std::env::var_os(name)
        })))
    } else {
        Store::Fixed(azukari::fixture::store())
    };
    azukari::app::main_with(&store, Script::new(script.map(Into::into)))
}
