//! The hand-over: build the child's environment and replace azukari with the command.
//!
//! `CommandExt::exec`, not spawn: the PID, signals and stdio belong to the real server
//! and nothing sits in the pipe to filter or buffer MCP's JSON-RPC (R6). No shell is
//! involved: the program and its arguments go to `execvp` as a list. On success this
//! never returns; the old address space, with every copy of the values, is gone.

use crate::log::{Level, Logger};
use crate::resolve::{EnvEntry, ExecPlan};
use rustix::fs::{MemfdFlags, SealFlags};
use rustix::io::FdFlags;
use serde_json::json;
use std::ffi::{OsStr, OsString};
use std::io::{ErrorKind, Write};
use std::os::fd::{AsFd, AsRawFd, IntoRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::process::Command;

/// A memfd holding `value`, sealed against every change (R8). Its name shows in
/// `/proc/<pid>/fd` links only, never its content.
pub fn sealed_memfd(name: &str, value: &[u8]) -> std::io::Result<OwnedFd> {
    let fd = rustix::fs::memfd_create(format!("azukari:{name}"), MemfdFlags::ALLOW_SEALING)?;
    let mut file = std::fs::File::from(fd);
    file.write_all(value)?;
    let fd = OwnedFd::from(file);
    rustix::fs::fcntl_add_seals(
        fd.as_fd(),
        SealFlags::SEAL | SealFlags::SHRINK | SealFlags::GROW | SealFlags::WRITE,
    )?;
    Ok(fd)
}

/// Makes `fd` survive `execve`: moves it above stdio (a launcher started with a closed
/// stdin would otherwise hand the memfd over as the child's stdin) and clears CLOEXEC.
/// The descriptor is leaked on purpose; exec is what closes azukari's side.
pub fn inheritable(fd: OwnedFd) -> std::io::Result<RawFd> {
    let fd = if fd.as_raw_fd() < 3 {
        rustix::io::fcntl_dupfd_cloexec(fd.as_fd(), 3)?
    } else {
        fd
    };
    rustix::io::fcntl_setfd(fd.as_fd(), FdFlags::empty())?;
    Ok(fd.into_raw_fd())
}

/// The shell's convention, which MCP clients already understand: 127 when the command
/// does not exist, 126 when it exists but cannot be executed.
pub fn exit_code_for(error: &std::io::Error) -> u8 {
    if error.kind() == ErrorKind::NotFound {
        127
    } else {
        126
    }
}

/// Red stub.
pub fn exec_failure_reason(error: &std::io::Error) -> &'static str {
    if error.kind() == ErrorKind::NotFound {
        "not_found"
    } else {
        "not_executable"
    }
}

/// Replaces the process with the planned command. Returns only on failure, with the
/// exit code to use.
pub fn hand_over(plan: ExecPlan, logger: &Logger) -> u8 {
    let ExecPlan {
        program,
        args,
        env,
        fds,
    } = plan;
    let mut command = Command::new(&program);
    command.args(&args).env_clear();
    for (name, entry) in &env {
        match entry {
            EnvEntry::Plain(value) => command.env(name, value),
            EnvEntry::Secret(value) => command.env(name, OsStr::from_bytes(value)),
        };
    }
    for (name, value) in &fds {
        let path = match sealed_memfd(&name.to_string_lossy(), value).and_then(inheritable) {
            Ok(raw) => OsString::from(format!("/proc/self/fd/{raw}")),
            Err(error) => {
                logger.log(
                    Level::Error,
                    "memfd_failed",
                    json!({"var": name.to_string_lossy(), "detail": error.to_string()}),
                );
                return 2;
            }
        };
        command.env(name, path);
    }
    logger.log(
        Level::Info,
        "exec",
        json!({
            "program": program.to_string_lossy(),
            "secrets": env.iter().filter(|(_, e)| matches!(e, EnvEntry::Secret(_))).count(),
            "fds": fds.len(),
        }),
    );
    // The values are copied into `command` now; wipe ours before replacing the process.
    drop(env);
    drop(fds);
    let error = command.exec();
    let code = exit_code_for(&error);
    logger.log(
        Level::Error,
        "exec_failed",
        json!({
            "program": program.to_string_lossy(),
            "reason": if code == 127 { "not_found" } else { "not_executable" },
            "detail": error.to_string(),
        }),
    );
    code
}

#[cfg(test)]
#[path = "exec_tests.rs"]
mod tests;
