use super::*;
use rustix::fs::SealFlags;
use std::io::{ErrorKind, Write};
use std::os::fd::{AsFd, AsRawFd};

#[test]
fn a_memfd_holds_the_value_and_is_sealed() {
    let fd = match sealed_memfd("TEST", b"fixture-memfd-value") {
        Ok(fd) => fd,
        Err(error) => panic!("{error}"),
    };
    let seals = match rustix::fs::fcntl_get_seals(fd.as_fd()) {
        Ok(seals) => seals,
        Err(error) => panic!("{error}"),
    };
    for seal in [
        SealFlags::SEAL,
        SealFlags::SHRINK,
        SealFlags::GROW,
        SealFlags::WRITE,
    ] {
        assert!(seals.contains(seal), "missing {seal:?} in {seals:?}");
    }
    let path = format!("/proc/self/fd/{}", fd.as_raw_fd());
    assert_eq!(
        std::fs::read(&path).ok().as_deref(),
        Some(&b"fixture-memfd-value"[..])
    );
    let writable = std::fs::OpenOptions::new().write(true).open(&path);
    let wrote = writable.and_then(|mut file| file.write_all(b"x"));
    assert!(wrote.is_err(), "a sealed memfd must refuse writes");
}

#[test]
fn an_inherited_fd_survives_exec_and_avoids_stdio() {
    let fd = match sealed_memfd("TEST", b"v") {
        Ok(fd) => fd,
        Err(error) => panic!("{error}"),
    };
    let raw = match inheritable(fd) {
        Ok(raw) => raw,
        Err(error) => panic!("{error}"),
    };
    assert!(raw >= 3, "fd {raw} would shadow stdio");
    // The fd is deliberately leaked to survive exec, and the crate forbids unsafe
    // code, so read its flags from /proc instead of re-borrowing it.
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{raw}")).unwrap_or_default();
    let octal = info
        .lines()
        .find_map(|line| line.strip_prefix("flags:"))
        .map_or("", str::trim);
    let flags = u32::from_str_radix(octal, 8);
    // O_CLOEXEC is 0o2000000 on Linux.
    assert_eq!(
        flags.map(|f| f & 0o2_000_000),
        Ok(0),
        "fdinfo flags {octal:?}"
    );
}

#[test]
fn a_memfd_is_rewound_for_a_child_reading_the_fd_directly() {
    // Review L7: a child that reads fd N instead of reopening /proc/self/fd/N shares
    // the file offset; left at EOF it would read nothing.
    use std::io::Read;
    let fd = match sealed_memfd("TEST", b"fixture-offset") {
        Ok(fd) => fd,
        Err(error) => panic!("{error}"),
    };
    let mut file = std::fs::File::from(fd);
    let mut read = Vec::new();
    if let Err(error) = file.read_to_end(&mut read) {
        panic!("{error}");
    }
    assert_eq!(read, b"fixture-offset");
}

#[test]
fn exit_codes_follow_the_shell_convention() {
    assert_eq!(
        exit_code_for(&std::io::Error::from(ErrorKind::NotFound)),
        127
    );
    assert_eq!(
        exit_code_for(&std::io::Error::from(ErrorKind::PermissionDenied)),
        126
    );
    assert_eq!(exit_code_for(&std::io::Error::other("x")), 126);
}

#[test]
fn exec_failures_name_their_real_reason() {
    // Review L8: "not executable" for E2BIG sends the operator after the wrong thing.
    let reason = |kind| exec_failure_reason(&std::io::Error::from(kind));
    assert_eq!(reason(ErrorKind::NotFound), "not_found");
    assert_eq!(reason(ErrorKind::PermissionDenied), "not_executable");
    assert_eq!(reason(ErrorKind::ArgumentListTooLong), "too_big");
    assert_eq!(reason(ErrorKind::OutOfMemory), "out_of_memory");
    assert_eq!(
        exec_failure_reason(&std::io::Error::from_raw_os_error(40)),
        "exec_failed"
    );
}
