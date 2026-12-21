//! azukari: resolve `secret://` references from its safe or the Secret Service, then exec.

use azukari::agent::client::Paths;
use azukari::agent::screen::Screen;
use azukari::gated::GatedStore;
use azukari::oo7_store::Oo7Store;
use std::process::ExitCode;

fn main() -> ExitCode {
    azukari::app::main_with(
        |settings: &azukari::cli::Settings| {
            let keyring = Oo7Store::new(
                settings.timeout,
                settings.allow_plain_session,
                settings.log_level,
            );
            GatedStore::new(keyring, Paths::from_env(|name| std::env::var_os(name)))
        },
        Screen,
    )
}
