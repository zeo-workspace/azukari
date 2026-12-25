//! azukari: resolve `[azukari:VARIABLE:ID]` references from its safes, then exec.

use azukari::agent::client::Paths;
use azukari::agent::screen::Screen;
use azukari::agent_store::AgentStore;
use std::process::ExitCode;

fn main() -> ExitCode {
    let paths = Paths::from_env(|name| std::env::var_os(name));
    azukari::app::main_with(&AgentStore::new(paths), Screen)
}
