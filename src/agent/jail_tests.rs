use super::*;
use crate::test_util::{id, os};

fn words(text: &str) -> Vec<String> {
    text.split(' ').map(str::to_owned).collect()
}

fn inside(text: &str) -> Option<String> {
    read(&words(text)).map(|line| line.inside.join(" "))
}

fn sent(name: &str, hosts: &[&str], leaks: bool) -> Sent {
    Sent {
        id: id(name),
        hosts: hosts.iter().map(|&host| host.to_owned()).collect(),
        leaks,
    }
}

#[test]
fn what_a_run_picks_for_itself_is_no_part_of_the_approval() {
    let run = |n: u8| {
        words(&format!(
            "/usr/bin/kekkai --rw-map /w --cpus {n}-7 --egress-log /l/{n} --run-summary=/s/{n} -- claude"
        ))
    };
    assert_ne!(run(1), run(2));
    assert_eq!(identity(&run(1)), identity(&run(2)));
    assert_eq!(
        identity(&run(1)).join(" "),
        "/usr/bin/kekkai --rw-map /w --cpus … --egress-log … --run-summary=… -- claude"
    );
}

#[test]
fn everything_else_is() {
    let whole = [
        // Not a jail.
        "node --egress-log /l/1",
        // Of the program inside.
        "kekkai --rw-map /w -- tool --egress-log /l/1",
        "kekkai tool --egress-log /l/1",
        // An option azukari does not know may take the next word.
        "kekkai --egress-logs /l/1",
        "kekkai --newer --egress-log /l/1 -- tool",
        "kekkai -x --egress-log /l/1 -- tool",
        // The name of a report is only the value here, and /bin/x is what runs.
        "kekkai --mask --egress-log /bin/x -- tool",
        "kekkai --mask --cpus /bin/x -- tool",
        // How much it gets is a setting, and not which free processors a run found.
        "kekkai --cpu-quota 400 --memory 4096 -- tool",
        // Cut short: there is no name to leave out.
        "kekkai --egress-log",
        "",
    ];
    for text in whole {
        assert_eq!(identity(&words(text)), words(text), "{text}");
    }
    assert_eq!(identity(&[]), Vec::<String>::new());
}

/// As kekkai 3.10.1 reads them: each was run with a program that prints its own name.
#[test]
fn what_runs_is_what_the_jail_would_run() {
    let runs = [
        ("kekkai --exec --rw-map /w -- claude -p x", "claude -p x"),
        ("kekkai --no-gpu --browser=soft claude", "claude"),
        ("/usr/bin/ai-jail -- claude -- x", "claude -- x"),
        ("kekkai --exec /bin/x -- claude", "/bin/x -- claude"),
        (
            "kekkai --mask --egress-log /bin/x -- claude",
            "/bin/x -- claude",
        ),
        (
            "kekkai --hide-dotdir --secret /bin/x -- claude",
            "/bin/x -- claude",
        ),
        ("kekkai --exec", ""),
    ];
    for (line, program) in runs {
        assert_eq!(inside(line).as_deref(), Some(program), "{line}");
    }
    for line in [
        "bash -- claude",
        "kekkai --newer /bin/x -- claude",
        "kekkai -v -- claude",
        "kekkai --mask -- claude",
    ] {
        assert_eq!(inside(line), None, "{line}");
    }
}

#[test]
fn a_jail_says_where_each_secret_goes() {
    let environ = os(&[
        "A=[azukari:A:k7m2q9x4]",
        "AB=[azukari:k7m2q9x5]",
        "C=plain",
        "D=[azukari:k7m2q9x6]",
    ]);
    let command = words(
        "ai-jail --secret A=API.example.com,b.example.com --secret=AB=c.example.com?key \
         --secret C=d.example.com -- x --secret D=e.example.com",
    );
    assert_eq!(
        sends(&command, &environ),
        [
            sent("k7m2q9x4", &["api.example.com", "b.example.com"], false),
            sent("k7m2q9x5", &["c.example.com"], false),
        ]
    );
    assert_eq!(sends(&words("curl --secret A=x"), &environ), []);
    // The value of another option binds nothing.
    let command = words("kekkai --mask --secret --mask A=x.example -- tool");
    assert_eq!(sends(&command, &environ), []);
    // In a line that is not understood, what looks like one is one.
    let command = words("kekkai --newer --secret A=x.example -- tool");
    let expected = [sent("k7m2q9x4", &["x.example"], false)];
    assert_eq!(sends(&command, &environ), expected);
}

#[test]
fn a_secret_the_jail_can_do_without_goes_to_the_same_hosts() {
    let environ = os(&[
        "TOKEN=[azukari:TOKEN:k7m2q9x4]",
        "OTHER=[azukari:OTHER:g1thvb00]",
    ]);
    let line = words(
        "kekkai --env TOKEN --secret-if-set TOKEN=api.example.com --env OTHER \
         --secret=OTHER=github.com -- claude",
    );
    assert_eq!(
        sends(&line, &environ),
        [
            sent("k7m2q9x4", &["api.example.com"], false),
            sent("g1thvb00", &["github.com"], false),
        ]
    );
    assert_eq!(read(&line).unwrap().inside, words("claude"));
}

#[test]
fn a_secret_is_needed_when_any_needed_variable_holds_it() {
    let environ = os(&[
        "A=[azukari:TOKEN:k7m2q9x4]",
        "B=[azukari:k7m2q9x4]",
        "C=[azukari:OTHER:g1thvb00]",
        "D=plain",
    ]);
    let without = |optional: &[&str], needed: &[&str]| -> Vec<String> {
        held(&environ, &os(optional), &os(needed))
            .iter()
            .map(ToString::to_string)
            .collect()
    };
    assert_eq!(without(&["A", "C"], &["B"]), ["g1thvb00"]);
    assert_eq!(without(&["A", "B", "C"], &[]), ["k7m2q9x4", "g1thvb00"]);
    // One that azukari does not resolve does not count: the command gets its reference.
    assert_eq!(without(&["A", "D"], &[]), ["k7m2q9x4"]);
    assert_eq!(without(&[], &["A", "B", "C"]), [""; 0]);
}

#[test]
fn a_value_in_a_second_variable_is_not_kept_from_the_program() {
    let environ = os(&["A=[azukari:A:k7m2q9x4]", "B=[azukari:k7m2q9x4]"]);
    let one = words("kekkai --secret A=x.example --env B -- tool");
    assert_eq!(
        sends(&one, &environ),
        [sent("k7m2q9x4", &["x.example"], true)]
    );
    let both = words("kekkai --secret A=x.example --secret B=x.example -- tool");
    assert!(sends(&both, &environ).iter().all(|sent| !sent.leaks));
}
