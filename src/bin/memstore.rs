//! The launcher wired to the fixed in-memory store; built only with `test-support`.

use azukari::agent::client::Paths;
use azukari::fixture::{SCRIPT, Script};
use azukari::gated::GatedStore;
use std::process::ExitCode;

fn main() -> ExitCode {
    azukari::app::main_with(
        |_: &azukari::cli::Settings| {
            // Only the agent's own tests have a safe: never one the developer keeps.
            let paths = std::env::var_os(SCRIPT)
                .and_then(|_| Paths::from_env(|name| std::env::var_os(name)));
            GatedStore::new(azukari::fixture::store(), paths)
        },
        Script::new(std::env::var_os(SCRIPT).map(Into::into)),
    )
}
