use super::*;
use crate::test_util::os;

#[test]
fn a_name_with_parentheses_does_not_shift_the_fields() {
    let text = "42 (a) b (c) S 7 42 40 34816 42 4194560 1 0 0 0 0 0 0 0 20 0 1 0 987 0 0";
    let stat = parse_stat(text).unwrap();
    assert_eq!(
        (stat.parent, stat.session, stat.terminal, stat.started),
        (7, 40, 34816, 987)
    );
    assert!(parse_stat("42 (cut").is_none());
}

#[test]
fn the_command_is_what_azukari_would_start() {
    let line = os(&["azukari", "--env", "KEY", "--", "npx", "server@1", "--env"]);
    let started = Role {
        command: Some(os(&["npx", "server@1", "--env"])),
        needed: os(&["KEY"]),
        ..Role::default()
    };
    assert_eq!(role(&line), started);
    for printing in [
        os(&["azukari", "get", "[azukari:k7m2q9x4]"]),
        os(&["azukari", "--headers", "A=[azukari:k7m2q9x4]"]),
        os(&["azukari", "--nonsense"]),
    ] {
        assert_eq!(role(&printing), Role::default());
    }
    // What stays to answer never becomes a command.
    for (line, kind) in [
        (os(&["azukari", "tui"]), SeatKind::Interface),
        (os(&["azukari", "tui", "--answer-all"]), SeatKind::Interface),
        (
            os(&["azukari", "attach"]),
            SeatKind::Application { folders: false },
        ),
        (
            os(&["azukari", "attach", "--folders"]),
            SeatKind::Application { folders: true },
        ),
    ] {
        let staying = Role {
            stays: Some(kind),
            ..Role::default()
        };
        assert_eq!(role(&line), staying);
    }
    assert_eq!(role(&os(&["azukari", "tui", "--", "sh"])), Role::default());
}

#[test]
fn what_the_command_can_start_without_is_on_its_own_line() {
    let line = [
        "azukari",
        "--env",
        "A",
        "--optional",
        "B",
        "--fd",
        "C",
        "--",
        "kekkai",
        "--optional",
        "D",
    ];
    let Role {
        optional, needed, ..
    } = role(&os(&line));
    assert_eq!((optional, needed), (os(&["B"]), os(&["A", "C"])));
}

#[test]
#[expect(clippy::disallowed_methods, reason = "a process to look at")]
fn another_program_is_not_served() {
    let own = OwnBinary::read().unwrap();
    let mut other = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let pid = i32::try_from(other.id()).unwrap();
    // For a moment after `spawn` returns the kernel still names the program before it.
    while own.is_also(pid) {
        std::thread::yield_now();
    }
    let answer = identify(pid, &own);
    other.kill().unwrap();
    other.wait().unwrap();
    assert_eq!(answer.unwrap_err(), PeerError::NotAzukari);
    assert!(matches!(identify(pid, &own), Err(PeerError::Gone(_))));
}

#[test]
fn a_reused_number_is_another_process() {
    let me = i32::try_from(std::process::id()).unwrap();
    let started = stat(me).unwrap().started;
    assert!(is_alive(Process { pid: me, started }));
    assert!(!is_alive(Process {
        pid: me,
        started: started + 1
    }));
}
