use super::*;
use crate::log::MemorySink;
use crate::test_util::temp_dir;

fn refused(command: &Command, paths: Option<&Paths>) -> String {
    let sink = MemorySink::default();
    let logger = Logger::new(Level::Error, Box::new(sink.clone()));
    assert_eq!(run(command, paths, &logger), (2, String::new()));
    sink.contents()
}

fn paths(name: &str) -> Paths {
    let dir = temp_dir(name);
    Paths {
        safe: dir.join("agents.kdbx"),
        socket: dir.join("agent.sock"),
        log: dir.join("agent.log"),
    }
}

fn add(variable: &str) -> Add {
    Add {
        variable: variable.into(),
        home: None,
        fields: Changes::default(),
        stdin: false,
        json: false,
        code_only: false,
    }
}

/// Starting an agent that has nothing to serve would only open a password window that no
/// password answers.
#[test]
fn without_a_safe_only_init_starts_an_agent() {
    let paths = paths("commands-none");
    for command in [
        Command::Open,
        Command::List {
            json: false,
            all: false,
            if_open: false,
        },
        Command::Add(add("KEY")),
        Command::Remove("[azukari:k7m2q9x4]".into()),
    ] {
        let log = refused(&command, Some(&paths));
        assert!(
            log.contains("no_safe") && log.contains("azukari init"),
            "{log}"
        );
    }
    let logger = Logger::new(Level::Off, Box::new(MemorySink::default()));
    let status = run(&Command::Status { json: false }, Some(&paths), &logger);
    assert_eq!(status.0, 0);
    assert_eq!(run(&Command::Lock, Some(&paths), &logger).0, 0);
    assert!(refused(&Command::Open, None).contains("no_place"));
}

#[test]
fn a_bad_field_or_reference_is_refused_without_quoting_it() {
    let paths = paths("commands-bad");
    std::fs::write(&paths.safe, "").unwrap();
    let mut bad = add("KEY");
    bad.fields.name = Some("pasted\nvalue".into());
    let log = refused(&Command::Add(bad), Some(&paths));
    assert!(
        log.contains("bad_field") && !log.contains("pasted"),
        "{log}"
    );
    let log = refused(&Command::Remove("ghp_pasted".into()), Some(&paths));
    assert!(
        log.contains("malformed_reference") && !log.contains("ghp"),
        "{log}"
    );
}

#[test]
fn a_list_of_what_is_open_starts_no_agent() {
    let paths = paths("commands-if-open");
    std::fs::write(&paths.safe, "").unwrap();
    let list = Command::List {
        json: true,
        all: true,
        if_open: true,
    };
    let log = refused(&list, Some(&paths));
    assert!(log.contains("safe_closed"), "{log}");
}

#[test]
fn a_project_is_its_real_folder() {
    let dir = temp_dir("commands-project");
    let link = dir.join("link");
    let real = dir.join("real");
    std::fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let real = real.canonicalize().unwrap();
    assert_eq!(home(&Where::Project(link)), Ok(Home::Project(real)));
    assert_eq!(home(&Where::Shared), Ok(Home::Shared));
    std::fs::write(dir.join("file"), "").unwrap();
    for name in ["missing", "file"] {
        let error = home(&Where::Project(dir.join(name))).unwrap_err();
        assert_eq!(error.0, "project");
    }
}
