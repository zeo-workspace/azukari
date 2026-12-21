use super::*;
use crate::test_util::{peer, reference};
use std::path::PathBuf;

const NOW: Duration = Duration::from_secs(1_000);

#[test]
fn a_grant_covers_only_what_was_shown() {
    let asked = peer(10, "npx server@1");
    let key = reference("secret://svc/key");
    let mut grants = Grants::default();
    grants.give(&asked, &key, HOUR, NOW);
    assert!(grants.allows(&asked, &key, NOW));
    // A new process of the same session and command, as a restarted server is.
    let mut again = asked.clone();
    again.process.pid += 1;
    assert!(grants.allows(&again, &key, NOW));

    let mut others = Vec::new();
    for change in 0..6 {
        let mut other = asked.clone();
        match change {
            0 => other.session.pid += 1,
            1 => other.session.started += 1,
            2 => other.purpose.folder = PathBuf::from("/elsewhere"),
            3 => other.purpose.program = PathBuf::from("/tmp/npx"),
            4 => other.purpose.command.push("--more".into()),
            _ => other.purpose.environment = "aa".into(),
        }
        others.push(other);
    }
    for other in &others {
        assert!(!grants.allows(other, &key, NOW), "{other:?}");
    }
    assert!(!grants.allows(&asked, &reference("secret://svc/other"), NOW));
}

#[test]
fn a_grant_ends_with_its_time_or_its_session() {
    let asked = peer(10, "npx server@1");
    let key = reference("secret://svc/key");
    let mut grants = Grants::default();
    grants.give(&asked, &key, HOUR, NOW);
    assert!(grants.allows(
        &asked,
        &key,
        (NOW + HOUR).saturating_sub(Duration::from_secs(1))
    ));
    assert!(!grants.allows(&asked, &key, NOW + HOUR));
    grants.prune(NOW, |_| true);
    assert_eq!(grants.active(NOW).len(), 1);
    grants.prune(NOW, |_| false);
    assert_eq!(grants.active(NOW), []);
}

#[test]
fn a_no_is_remembered_for_a_moment_and_a_yes_ends_it() {
    let asked = peer(10, "npx server@1");
    let key = reference("secret://svc/key");
    let mut grants = Grants::default();
    grants.refuse(&asked, &key, NOW);
    assert!(grants.just_refused(&asked, &key, NOW));
    assert!(!grants.just_refused(&asked, &key, NOW + COOLDOWN));
    grants.give(&asked, &key, HOUR, NOW);
    assert!(!grants.just_refused(&asked, &key, NOW));
}
