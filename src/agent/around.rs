//! What surrounds a command and changes the code it runs: the file its name leads to, the
//! interpreter of a script, and the environment.

use sha2::{Digest, Sha256};
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

/// Variables that make a program load code, or fetch it from elsewhere. The window names
/// the ones that are set.
const LOADERS: [&str; 33] = [
    "LD_PRELOAD",
    "LD_AUDIT",
    "LD_LIBRARY_PATH",
    "GCONV_PATH",
    "NODE_OPTIONS",
    "NODE_PATH",
    "NPM_CONFIG_REGISTRY",
    "NPM_CONFIG_NODE_OPTIONS",
    "NPM_CONFIG_SCRIPT_SHELL",
    "NPM_CONFIG_USERCONFIG",
    "NPM_CONFIG_GLOBALCONFIG",
    "NPM_CONFIG_PREFIX",
    "BUN_OPTIONS",
    "PYTHONPATH",
    "PYTHONHOME",
    "PYTHONSTARTUP",
    "PYTHONUSERBASE",
    "PIP_INDEX_URL",
    "PIP_EXTRA_INDEX_URL",
    "UV_INDEX_URL",
    "UV_DEFAULT_INDEX",
    "UV_INDEX",
    "BASH_ENV",
    "ENV",
    "PERL5OPT",
    "PERL5LIB",
    "RUBYOPT",
    "RUBYLIB",
    "JAVA_TOOL_OPTIONS",
    "GIT_EXEC_PATH",
    "OPENSSL_CONF",
    "ELECTRON_RUN_AS_NODE",
    "ZDOTDIR",
];

/// Those of them that name a settings file or folder. One that only root can write is the
/// system's own and no news: Gentoo sets `NPM_CONFIG_GLOBALCONFIG=/etc/npm/npmrc` for
/// everyone, and a warning in every window is one nobody reads.
const SETTINGS: [&str; 3] = [
    "NPM_CONFIG_GLOBALCONFIG",
    "NPM_CONFIG_PREFIX",
    "OPENSSL_CONF",
];

/// Everyday variables that can lead a program to other code or another server too. They
/// are not worth a warning, but an approval does not outlive a change in them.
const WATCHED: [&str; 3] = ["PATH", "HOME", "XDG_CONFIG_HOME"];
const WATCHED_PREFIXES: [&str; 20] = [
    "LD_",
    "NODE_",
    "NPM_",
    "PNPM_",
    "YARN_",
    "COREPACK_",
    "BUN_",
    "DENO_",
    "PYTHON",
    "PIP_",
    "UV_",
    "PERL",
    "RUBY",
    "JAVA_",
    "GIT_",
    "SSL_",
    "OPENSSL_",
    "GEM_",
    "XDG_DATA_",
    "VIRTUAL_ENV",
];

/// The entries of `/proc/<pid>/environ` or `/proc/<pid>/cmdline`.
pub fn split_nul(bytes: &[u8]) -> Vec<OsString> {
    let bytes = bytes.strip_suffix(b"\0").unwrap_or(bytes);
    if bytes.is_empty() {
        return Vec::new();
    }
    bytes
        .split(|&b| b == 0)
        .map(|part| OsString::from_vec(part.to_vec()))
        .collect()
}

fn pairs(environ: &[OsString]) -> impl Iterator<Item = (&OsStr, &OsStr)> {
    environ.iter().filter_map(|entry| {
        let bytes = entry.as_bytes();
        let at = bytes.iter().position(|&b| b == b'=')?;
        Some((
            OsStr::from_bytes(&bytes[..at]),
            OsStr::from_bytes(&bytes[at + 1..]),
        ))
    })
}

/// The last one counts when a name is given twice, as in the environment azukari builds
/// for the command (`exec.rs`).
pub fn lookup<'a>(environ: &'a [OsString], name: &str) -> Option<&'a OsStr> {
    pairs(environ)
        .filter(|(known, _)| *known == name)
        .last()
        .map(|(_, value)| value)
}

/// npm reads its variables in any case, so none is told apart by it here.
fn upper(name: &OsStr) -> String {
    name.to_string_lossy().to_ascii_uppercase()
}

/// The code-loading variables that are set, by name. Each occurrence counts: which one a
/// program would read is not for this list to guess. `sees_our_files`: a path means the same
/// file to the asker as to this process, which a mount namespace of its own would change.
pub fn loaders(environ: &[OsString], sees_our_files: bool) -> Vec<String> {
    let mut found: Vec<String> = pairs(environ)
        .filter(|(_, value)| !value.is_empty())
        .map(|(name, value)| (upper(name), value))
        .filter(|(name, value)| {
            LOADERS.contains(&name.as_str())
                && !(sees_our_files
                    && SETTINGS.contains(&name.as_str())
                    && only_root_writes(Path::new(value)))
        })
        .map(|(name, _)| name)
        .collect();
    found.sort();
    found.dedup();
    found
}

/// Whether only root can put something at `path`, or change what is there: true too for a file
/// that does not exist in a folder of root's. A path with a link in it is not looked into.
fn only_root_writes(path: &Path) -> bool {
    let Some(there) = path
        .ancestors()
        .find(|part| part.symlink_metadata().is_ok())
    else {
        return false;
    };
    path.components()
        .all(|part| matches!(part, Component::RootDir | Component::Normal(_)))
        && there.canonicalize().is_ok_and(|real| real == there)
        && there.ancestors().all(|part| {
            part.metadata()
                .is_ok_and(|meta| meta.uid() == 0 && meta.permissions().mode() & 0o022 == 0)
        })
}

/// Digest of every variable that can change which code runs, each occurrence included.
pub fn digest(environ: &[OsString]) -> String {
    use std::fmt::Write as _;
    let mut counted: Vec<(&OsStr, &OsStr)> = pairs(environ)
        .filter(|(name, _)| {
            let name = upper(name);
            LOADERS.contains(&name.as_str())
                || WATCHED.contains(&name.as_str())
                || WATCHED_PREFIXES.iter().any(|start| name.starts_with(start))
                || name.ends_with("_PROXY")
        })
        .collect();
    // By name only: two of the same name keep their order, which decides who wins.
    counted.sort_by_key(|(name, _)| *name);
    let mut hasher = Sha256::new();
    for (name, value) in counted {
        for part in [name.as_bytes(), value.as_bytes()] {
            hasher.update((part.len() as u64).to_le_bytes());
            hasher.update(part);
        }
    }
    let mut out = String::new();
    for byte in hasher.finalize().iter().take(16) {
        // Writing to a String cannot fail.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Where `execvp` would find the command. A name found nowhere stays as written: the
/// start will fail by itself.
pub fn find_program(name: &OsStr, folder: &Path, path: Option<&OsStr>) -> PathBuf {
    if name.as_bytes().contains(&b'/') {
        return folder.join(name);
    }
    std::env::split_paths(path.unwrap_or(OsStr::new("/bin:/usr/bin")))
        .map(|dir| folder.join(dir).join(name))
        .find(|file| {
            file.metadata()
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
        .unwrap_or_else(|| PathBuf::from(name))
}

/// The program that runs `script`, if it is one: `npx` and most others start with
/// `#!/usr/bin/env node`, and the `node` meant is whichever the `PATH` has first.
pub fn interpreter(script: &Path, folder: &Path, path: Option<&OsStr>) -> Option<PathBuf> {
    // The kernel reads no more of the first line than this.
    let mut start = Vec::with_capacity(256);
    std::fs::File::open(script)
        .ok()?
        .take(256)
        .read_to_end(&mut start)
        .ok()?;
    let line = start.strip_prefix(b"#!")?.split(|&b| b == b'\n').next()?;
    let mut words = line
        .split(u8::is_ascii_whitespace)
        .filter(|word| !word.is_empty());
    let named = Path::new(OsStr::from_bytes(words.next()?));
    if named.file_name() != Some(OsStr::new("env")) {
        return Some(folder.join(named));
    }
    words
        .find(|word| !word.starts_with(b"-") && !word.contains(&b'='))
        .map_or_else(
            || Some(named.to_owned()),
            |name| Some(find_program(OsStr::from_bytes(name), folder, path)),
        )
}

#[cfg(test)]
#[path = "around_tests.rs"]
mod tests;
