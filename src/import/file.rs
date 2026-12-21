//! Reading the file to import and putting its new text in its place: checked on the open
//! file, replaced by a rename, and only if nobody changed it in between.

use rustix::fs::OFlags;
use std::fs::{File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// Far above a real configuration file; bounds what a wrong path can load.
const MAX_SIZE: u64 = 16 * 1024 * 1024;

#[derive(Debug)]
pub enum FileError {
    Io(io::Error),
    NotRegular,
    /// Not this user's: replacing it would change its owner.
    NotOwned,
    /// Another name of the same file would keep the old text.
    HardLinked,
    TooLarge,
    NotUtf8,
    /// Changed since it was read.
    Changed,
}

impl FileError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io(_) => "file_error",
            Self::NotRegular => "not_a_regular_file",
            Self::NotOwned => "not_your_file",
            Self::HardLinked => "hard_linked",
            Self::TooLarge => "too_large",
            Self::NotUtf8 => "not_utf8",
            Self::Changed => "file_changed",
        }
    }

    pub fn detail(&self) -> Option<String> {
        match self {
            Self::Io(error) => Some(error.to_string()),
            _ => None,
        }
    }
}

impl From<io::Error> for FileError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub struct Source {
    /// The file itself: a link is followed once, here, and stays a link.
    pub path: PathBuf,
    pub text: Zeroizing<String>,
    mode: u32,
    identity: (u64, u64),
}

impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Source")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

pub fn read(path: &Path) -> Result<Source, FileError> {
    read_resolved(path.canonicalize()?)
}

fn read_resolved(path: PathBuf) -> Result<Source, FileError> {
    // NONBLOCK: opening a FIFO must not hang before it is refused below.
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits().cast_signed())
        .open(&path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(FileError::NotRegular);
    }
    if metadata.uid() != rustix::process::geteuid().as_raw() {
        return Err(FileError::NotOwned);
    }
    if metadata.nlink() > 1 {
        return Err(FileError::HardLinked);
    }
    if metadata.len() > MAX_SIZE {
        return Err(FileError::TooLarge);
    }
    let expected = usize::try_from(metadata.len()).map_err(|_| FileError::TooLarge)?;
    // One spare byte, so reading to the end never reallocates and leaves a copy behind.
    let mut bytes = Zeroizing::new(Vec::with_capacity(expected + 1));
    file.take(MAX_SIZE + 1).read_to_end(&mut bytes)?;
    let text = std::str::from_utf8(&bytes).map_err(|_| FileError::NotUtf8)?;
    Ok(Source {
        path,
        text: Zeroizing::new(text.to_owned()),
        mode: metadata.mode() & 0o7777,
        identity: (metadata.dev(), metadata.ino()),
    })
}

/// Puts `text` in the place of `source`, with its permissions. The file is compared with
/// what was read just before the rename: a program that saved it meanwhile wins, and the
/// caller reports `Changed`.
pub fn replace(source: &Source, text: &str) -> Result<(), FileError> {
    let directory = source.path.parent().unwrap_or(Path::new("/"));
    let name = source.path.file_name().unwrap_or_default();
    let mut temporary = std::ffi::OsString::from(".");
    temporary.push(name);
    temporary.push(format!(".azukari-{}", std::process::id()));
    let temporary = directory.join(temporary);

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    let result = fill_and_rename(&mut file, &temporary, source, text);
    if result.is_err() {
        // The original is untouched; a leftover would only be noise.
        let _ = std::fs::remove_file(&temporary);
        return result;
    }
    // The rename itself reaches the disk with the directory.
    File::open(directory)?.sync_all()?;
    Ok(())
}

fn fill_and_rename(
    file: &mut File,
    temporary: &Path,
    source: &Source,
    text: &str,
) -> Result<(), FileError> {
    file.write_all(text.as_bytes())?;
    file.set_permissions(Permissions::from_mode(source.mode))?;
    file.sync_all()?;
    let now = read_resolved(source.path.clone())?;
    if now.identity != source.identity || *now.text != *source.text {
        return Err(FileError::Changed);
    }
    std::fs::rename(temporary, &source.path)?;
    Ok(())
}

#[cfg(test)]
#[path = "file_tests.rs"]
mod tests;
