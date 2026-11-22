//! The launcher wired to the fixed in-memory store; built only with `test-support`.

use std::process::ExitCode;

fn main() -> ExitCode {
    azukari::app::main_with(|_: &azukari::cli::Settings| azukari::fixture::store())
}
