use super::*;
use crate::test_util::{read_file, temp_dir, write_file};
use std::os::unix::fs::symlink;

fn source(path: &Path) -> Source {
    match read(path) {
        Ok(source) => source,
        Err(error) => panic!("{error:?}"),
    }
}

fn code(path: &Path) -> &'static str {
    match read(path) {
        Ok(_) => panic!("{} should be refused", path.display()),
        Err(error) => error.code(),
    }
}

fn mode(path: &Path) -> u32 {
    match std::fs::metadata(path) {
        Ok(metadata) => metadata.mode() & 0o7777,
        Err(error) => panic!("{error}"),
    }
}

fn entries(dir: &Path) -> usize {
    std::fs::read_dir(dir).map_or(0, Iterator::count)
}

fn ok<T, E: std::fmt::Debug>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{error:?}"),
    }
}

#[test]
fn a_replaced_file_keeps_its_permissions_and_leaves_nothing_beside_it() {
    let dir = temp_dir("file-replace");
    let path = dir.join("secrets");
    write_file(&path, "old");
    // Read-only, as `~/.config/bentoo/secrets` is.
    ok(std::fs::set_permissions(
        &path,
        Permissions::from_mode(0o400),
    ));
    ok(replace(&source(&path), "new"));
    assert_eq!(read_file(&path), "new");
    assert_eq!(mode(&path), 0o400);
    assert_eq!(entries(&dir), 1);
}

#[test]
fn a_link_stays_a_link_and_its_file_is_replaced() {
    let dir = temp_dir("file-link");
    let (real, link) = (dir.join("real"), dir.join("link"));
    write_file(&real, "old");
    ok(symlink(&real, &link));
    ok(replace(&source(&link), "new"));
    assert_eq!(read_file(&real), "new");
    assert!(ok(std::fs::symlink_metadata(&link)).is_symlink());
}

#[test]
fn a_file_saved_meanwhile_wins() {
    let dir = temp_dir("file-changed");
    let path = dir.join("f");
    write_file(&path, "old");
    let source = source(&path);
    write_file(&path, "theirs");
    let result = replace(&source, "ours");
    assert!(matches!(result, Err(FileError::Changed)), "{result:?}");
    assert_eq!(read_file(&path), "theirs");
    assert_eq!(entries(&dir), 1);
}

#[test]
fn a_file_replaced_by_an_equal_one_counts_as_changed() {
    let dir = temp_dir("file-identity");
    let path = dir.join("f");
    write_file(&path, "old");
    let source = source(&path);
    write_file(&dir.join("g"), "old");
    ok(std::fs::rename(dir.join("g"), &path));
    assert!(matches!(replace(&source, "ours"), Err(FileError::Changed)));
}

#[test]
fn only_a_plain_file_of_this_user_is_read() {
    let dir = temp_dir("file-kinds");
    assert_eq!(code(&dir), "not_a_regular_file");
    assert_eq!(code(&dir.join("missing")), "file_error");
    assert_eq!(code(Path::new("/dev/null")), "not_a_regular_file");
    let (one, two) = (dir.join("one"), dir.join("two"));
    write_file(&one, "x");
    ok(std::fs::hard_link(&one, &two));
    assert_eq!(code(&one), "hard_linked");
    // Opening a FIFO nobody writes to must not hang.
    let fifo = dir.join("fifo");
    ok(rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    ));
    assert_eq!(code(&fifo), "not_a_regular_file");
    let binary = dir.join("binary");
    ok(std::fs::write(&binary, [0xff, 0xfe]));
    assert_eq!(code(&binary), "not_utf8");
    let large = dir.join("large");
    ok(ok(File::create(&large)).set_len(MAX_SIZE + 1));
    assert_eq!(code(&large), "too_large");
}
