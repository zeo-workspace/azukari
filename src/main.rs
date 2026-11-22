//! azukari: resolve `secret://` references from the Secret Service, then exec.

use std::process::ExitCode;

fn main() -> ExitCode {
    azukari::app::main_with(|settings: &azukari::cli::Settings| {
        azukari::oo7_store::Oo7Store::new(
            settings.timeout,
            settings.allow_plain_session,
            settings.log_level,
        )
    })
}
