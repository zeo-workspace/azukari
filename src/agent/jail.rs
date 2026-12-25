//! What azukari understands of a jail's command line. kekkai (or ai-jail, its base) takes
//! `--secret KEY=host[,host][?param]`: the program inside gets a stand-in for the value,
//! and the real one goes out only to those hosts. So for a jail the command says where the
//! value goes, which no other command does.

use crate::reference::{self, Id};
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;

const JAILS: [&str; 2] = ["kekkai", "ai-jail"];
/// Files the jail writes about its own run, with a new name each time. They change nothing
/// about what runs or where the value goes, and are no part of what is approved.
const REPORTS: [&str; 2] = ["--egress-log", "--run-summary"];
const SECRET: &str = "--secret";

/// The options of the jail itself: what comes after `--` belongs to the program inside.
fn options(command: &[String]) -> Option<&[String]> {
    let name = command.first()?.rsplit('/').next()?;
    if !JAILS.contains(&name) {
        return None;
    }
    let end = command.iter().position(|word| word == "--");
    command.get(1..end.unwrap_or(command.len()))
}

/// The command as an approval knows it: without the names of this run's reports.
pub fn identity(command: &[String]) -> Vec<String> {
    let mut identity = command.to_vec();
    let Some(options) = options(command) else {
        return identity;
    };
    for (at, word) in options.iter().enumerate() {
        for report in REPORTS {
            if word == report && at + 1 < options.len() {
                // `options` starts at the second word of the command.
                "…".clone_into(&mut identity[at + 2]);
            } else if word
                .strip_prefix(report)
                .is_some_and(|rest| rest.starts_with('='))
            {
                identity[at + 1] = format!("{report}=…");
            }
        }
    }
    identity
}

/// Each secret the jail is told to send, and the hosts it may go to. `environ` has the
/// references, as azukari got them.
pub fn sends(command: &[String], environ: &[OsString]) -> Vec<(Id, Vec<String>)> {
    let options = options(command).unwrap_or_default();
    let mut sends = Vec::new();
    for (at, word) in options.iter().enumerate() {
        let binding = if word == SECRET {
            options.get(at + 1).map(String::as_str)
        } else {
            word.strip_prefix(SECRET)
                .and_then(|rest| rest.strip_prefix('='))
        };
        let Some((variable, hosts)) = binding.and_then(|text| text.split_once('=')) else {
            continue;
        };
        let hosts = hosts.split('?').next().unwrap_or_default();
        let id = environ.iter().find_map(|entry| {
            let value = entry
                .as_bytes()
                .strip_prefix(variable.as_bytes())?
                .strip_prefix(b"=")?;
            Some(reference::parse_bytes(value).ok()?.id().clone())
        });
        if let Some(id) = id {
            sends.push((id, crate::secret::hosts(hosts)));
        }
    }
    sends
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{id, os};

    fn words(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn the_names_of_a_runs_reports_are_no_part_of_the_approval() {
        let run = |n: u8| {
            words(&format!(
                "/usr/bin/kekkai --rw-map /w --egress-log /l/{n} --run-summary=/s/{n} -- claude"
            ))
        };
        assert_ne!(run(1), run(2));
        assert_eq!(identity(&run(1)), identity(&run(2)));
        assert_eq!(
            identity(&run(1)).join(" "),
            "/usr/bin/kekkai --rw-map /w --egress-log … --run-summary=… -- claude"
        );
    }

    #[test]
    fn everything_else_is() {
        let whole = [
            // Not a jail.
            "node --egress-log /l/1",
            // Of the program inside.
            "kekkai --rw-map /w -- tool --egress-log /l/1",
            "kekkai --egress-logs /l/1",
            // Cut short: there is no name to leave out.
            "kekkai --egress-log",
            "",
        ];
        for text in whole {
            assert_eq!(identity(&words(text)), words(text), "{text}");
        }
        assert_eq!(identity(&[]), Vec::<String>::new());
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
             --secret C=d.example.com --secret -- x --secret D=e.example.com",
        );
        assert_eq!(
            sends(&command, &environ),
            [
                (
                    id("k7m2q9x4"),
                    vec!["api.example.com".to_owned(), "b.example.com".to_owned()]
                ),
                (id("k7m2q9x5"), vec!["c.example.com".to_owned()]),
            ]
        );
        assert_eq!(sends(&words("curl --secret A=x"), &environ), []);
    }
}
