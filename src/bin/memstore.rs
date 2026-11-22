//! The launcher wired to the fixed in-memory store; built only with `test-support`.
fn main() -> std::process::ExitCode {
    azukari::app::main_with(azukari::fixture::store())
}
