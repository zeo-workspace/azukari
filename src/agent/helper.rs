//! Programs that end when the agent does: its windows, and the monitors of the two buses.
//!
//! `azukari lock` ends the agent at once, so that nothing stays in memory, and a signal can end
//! it too. What it had started went on without it: a window nobody listens to, a monitor that
//! waits for the next locked screen. The kernel ends a program together with the one that
//! started it only if the program asks for that itself, so azukari starts itself
//! (`azukari agent --helper`), asks, and becomes the program.

use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

/// `program`, to be started by the agent.
pub fn command(program: &Path) -> Command {
    // In a unit test this process is the runner of the tests, which cannot become a program.
    if cfg!(test) {
        return Command::new(program);
    }
    // Not `current_exe`: after an update that path is another azukari, or nothing.
    let mut command = Command::new("/proc/self/exe");
    command
        .args(["agent", "--helper"])
        .arg(std::process::id().to_string())
        .arg(program);
    command
}

/// The first step, in the new process. Returns only if there is nothing to become.
pub fn become_program(parent: u32, line: &[OsString]) -> std::io::Error {
    use rustix::process::{Signal, getppid, set_parent_process_death_signal};
    if let Err(error) = set_parent_process_death_signal(Some(Signal::KILL)) {
        return error.into();
    }
    // It may have ended before the line above, which then waits for nobody.
    let now = getppid().map(|pid| pid.as_raw_nonzero().get().unsigned_abs());
    if now != Some(parent) {
        return std::io::Error::other("the agent that started this has ended");
    }
    match line.split_first() {
        Some((program, args)) => Command::new(program).args(args).exec(),
        None => std::io::ErrorKind::InvalidInput.into(),
    }
}
