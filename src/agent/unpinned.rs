//! Commands that run whatever is published at the moment they start. An approval for one
//! would also cover a version nobody has seen yet, so the window says so and leaves it
//! unticked.

/// Runners that fetch a package by name, and the words that come before the package.
const RUNNERS: [(&str, &[&str]); 9] = [
    ("npx", &[]),
    ("bunx", &[]),
    ("pnpx", &[]),
    ("uvx", &[]),
    ("npm", &["exec"]),
    ("npm", &["x"]),
    ("pnpm", &["dlx"]),
    ("yarn", &["dlx"]),
    ("pipx", &["run"]),
];

/// Options that take the next word, which is then not the package.
const TAKES_VALUE: [&str; 8] = [
    "-p",
    "--package",
    "--from",
    "--with",
    "--python",
    "--registry",
    "--spec",
    "--cache",
];

/// The package fetched without an exact version, if the command fetches one.
pub fn unpinned(command: &[String]) -> Option<String> {
    let name = command.first()?.rsplit('/').next()?;
    let words = RUNNERS.iter().find_map(|(runner, before)| {
        let rest = command.get(1..)?;
        (*runner == name
            && rest.starts_with(&before.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>()))
        .then(|| rest.get(before.len()..))
        .flatten()
    })?;
    let mut package = None;
    let mut index = 0;
    while let Some(word) = words.get(index) {
        let (option, inline) = match word.split_once('=') {
            Some((option, value)) if word.starts_with("--") => (option, Some(value.to_owned())),
            _ => (word.as_str(), None),
        };
        if !word.starts_with('-') {
            package = package.or_else(|| Some(word.clone()));
            break;
        }
        if TAKES_VALUE.contains(&option) {
            let value = inline.or_else(|| {
                index += 1;
                words.get(index).cloned()
            });
            // The package these name is what is fetched; the word after is its command.
            if matches!(option, "-p" | "--package" | "--from" | "--spec") {
                package = value;
            }
        }
        index += 1;
    }
    package.filter(|package| !is_pinned(package))
}

/// `name@1.2.3`, `@scope/name@1.2.3`, `name==1.2.3`, or a path on this machine.
fn is_pinned(package: &str) -> bool {
    if package.starts_with(['.', '/']) {
        return true;
    }
    let version = package
        .split_once("==")
        .map(|(_, version)| version)
        .or_else(|| {
            let from = usize::from(package.starts_with('@'));
            package.get(from..)?.split_once('@').map(|(_, v)| v)
        });
    // `latest`, `^1`, `1.x` and `1.2` still move.
    version.is_some_and(|version| {
        version.split('.').count() >= 3
            && version.starts_with(|c: char| c.is_ascii_digit())
            && !version.contains(['x', '*', ' ', '|'])
    })
}

#[cfg(test)]
mod tests {
    use super::unpinned;

    fn of(command: &str) -> Option<String> {
        unpinned(&command.split(' ').map(str::to_owned).collect::<Vec<_>>())
    }

    #[test]
    fn a_moving_version_is_named() {
        for (command, package) in [
            ("npx figma-developer-mcp --stdio", "figma-developer-mcp"),
            ("npx -y @scope/name", "@scope/name"),
            ("/usr/bin/npx --yes name@latest", "name@latest"),
            ("npx name@^1.2.3", "name@^1.2.3"),
            ("npx name@1.2", "name@1.2"),
            ("npx -y -p other name@1.2.3", "other"),
            ("npm exec name", "name"),
            ("pnpm dlx name", "name"),
            ("uvx server", "server"),
            (
                "uvx --from git+https://x.invalid/y server",
                "git+https://x.invalid/y",
            ),
            ("uvx --python 3.12 server", "server"),
            ("bunx name@1.x.0", "name@1.x.0"),
        ] {
            assert_eq!(of(command).as_deref(), Some(package), "{command}");
        }
    }

    #[test]
    fn an_exact_version_and_other_programs_are_not() {
        for command in [
            "npx -y @scope/name@1.2.3 --stdio",
            "npx name@1.2.3-beta.1",
            "npx --package=name@1.2.3 name",
            "uvx server==1.2.3",
            "npx ./local",
            "npm run build",
            "node server.js",
            "npx",
        ] {
            assert_eq!(of(command), None, "{command}");
        }
    }
}
