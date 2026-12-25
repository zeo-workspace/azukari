//! A safe damaged on the disk, or made by somebody without its key: an error, never a panic
//! (a release build aborts on one) and never different content taken as good.

use super::file::{Key, SafeFile, group_named, parse};
use super::{SafeError, compare, header};
use crate::test_util::{Damage, temp_dir};
use keepass::DatabaseKey;
use sha2::{Digest, Sha256};

const PIECES: [&[u8]; 6] = [
    &[0],
    &[0xff, 0xff, 0xff, 0xff],
    &[0, 0, 0, 0],
    &[0x42, 1, 0, 0, 0],
    &[11, 0, 0, 0, 0],
    &[0, 4, 0, 0, 0, 0x0d, 0x0a, 0x0d, 0x0a],
];

/// Where the value of a numeric key derivation setting is, name and size included.
fn setting(bytes: &[u8], name: u8, size: u8) -> &[u8] {
    let start = [1, 0, 0, 0, name, size, 0, 0, 0];
    match bytes.windows(start.len()).position(|w| w == start) {
        Some(at) => &bytes[at..at + start.len() + usize::from(size)],
        None => panic!("no setting {}", char::from(name)),
    }
}

/// Each field of the header: where it starts, and where its content does and ends.
fn fields(bytes: &[u8]) -> Vec<(usize, usize, usize)> {
    let mut found = Vec::new();
    let mut at = 12;
    while let Some(size) = bytes.get(at + 1..at + 5) {
        let size = u32::from_le_bytes(size.try_into().unwrap()) as usize;
        let end = (at + 5).saturating_add(size);
        if end > bytes.len() {
            break;
        }
        found.push((at, at + 5, end));
        if bytes[at] == 0 {
            break;
        }
        at = end;
    }
    found
}

/// With the plain sum that follows the header made right again, as whoever changes a file
/// on purpose does. It proves nothing, but the library stops there when it is wrong.
fn resealed(mut bytes: Vec<u8>) -> Vec<u8> {
    if let Some((_, _, end)) = fields(&bytes).pop() {
        let sum = Sha256::digest(&bytes[..end]);
        if let Some(place) = bytes.get_mut(end..end + 32) {
            place.copy_from_slice(&sum);
        }
    }
    bytes
}

#[test]
fn a_header_field_of_any_other_size_is_an_error() {
    let folder = temp_dir("sizes");
    let path = folder.join("one.kdbx");
    SafeFile::create(&path, "a key", Key::Random, "sizes").unwrap();
    let good = std::fs::read(&path).unwrap();
    let key = DatabaseKey::new().with_password("a key");
    assert!(parse(&good, &key).is_ok() && resealed(good.clone()) == good);
    let all = fields(&good);
    assert!(all.len() >= 6, "{all:?}");
    for (at, start, end) in all {
        for size in 0..(end - start) + 8 {
            if size == end - start {
                continue;
            }
            let mut bad = good[..=at].to_vec();
            bad.extend_from_slice(&u32::try_from(size).unwrap().to_le_bytes());
            bad.extend((0..size).map(|n| good[start..end].get(n).copied().unwrap_or(0)));
            bad.extend_from_slice(&good[end..]);
            let read = parse(&resealed(bad), &key);
            assert!(read.is_err(), "field {} with {size} bytes", good[at]);
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

/// `bytes` with one numeric setting changed; the size decides 32 or 64 bits.
fn with(bytes: &[u8], name: u8, size: u8, value: u64) -> Vec<u8> {
    let old = setting(bytes, name, size);
    let at = bytes.windows(old.len()).position(|w| w == old).unwrap();
    let size = usize::from(size);
    let mut out = bytes.to_vec();
    out[at + old.len() - size..at + old.len()].copy_from_slice(&value.to_le_bytes()[..size]);
    out
}

/// The numbers are believed before any key proves them: a file that asks for 100 GiB of
/// memory, or for an hour of work, is refused without trying.
#[test]
fn a_cost_out_of_range_is_refused_before_it_is_spent() {
    const GIB: u64 = 1024 * 1024 * 1024;
    let folder = temp_dir("costs");
    let path = folder.join("one.kdbx");
    SafeFile::create(&path, "a key", Key::Random, "costs").unwrap();
    let good = std::fs::read(&path).unwrap();
    for (name, size, value) in [
        // What KeePassXC can write.
        (b'M', 8, 2 * GIB),
        (b'I', 8, 1_000),
        (b'V', 4, 0x10),
    ] {
        let file = with(&good, name, size, value);
        assert_eq!(header::check(&file), Ok(()), "{name} {value}");
    }
    for (name, size, value) in [
        (b'M', 8, 0),
        (b'M', 8, 16 * 1024 - 1),
        (b'M', 8, 2 * GIB + 1),
        (b'M', 8, 100 * GIB),
        (b'M', 8, u64::MAX),
        (b'I', 8, 0),
        (b'I', 8, 1_001),
        (b'I', 8, u64::MAX),
        (b'P', 4, 0),
        (b'P', 4, 9),
        (b'P', 4, u64::from(u32::MAX)),
        (b'V', 4, 0),
        (b'V', 4, 0x14),
    ] {
        let refused = header::check(&with(&good, name, size, value));
        assert!(
            matches!(refused, Err(SafeError::Unsupported(_))),
            "{} {value}: {refused:?}",
            char::from(name)
        );
    }
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_damaged_safe_is_an_error_and_never_other_content() {
    let folder = temp_dir("damaged");
    let path = folder.join("one.kdbx");
    let mut safe = SafeFile::create(&path, "a key", Key::Random, "damaged").unwrap();
    safe.change(|database| {
        let group = group_named(database, "azukari");
        let mut group = database.group_mut(group).unwrap();
        group.add_entry().set_unprotected("Title", "one");
        Some(())
    })
    .unwrap();
    let good = std::fs::read(&path).unwrap();
    // What these ask for is spent before anything proves the file: a test is not to spend it.
    let costs = [
        setting(&good, b'M', 8).to_vec(),
        setting(&good, b'I', 8).to_vec(),
    ];
    let key = DatabaseKey::new().with_password("a key");
    let head = good.len().min(400);

    let mut damage = Damage::new(0x5afe_f11e);
    let mut parsed = 0;
    for round in 0..12_000 {
        // The header is a small part of the file, and the only one read before its key.
        let bad = if round % 3 == 0 {
            damage.spoil(&good, &PIECES)
        } else {
            let mut bad = damage.spoil(&good[..head], &PIECES);
            bad.extend_from_slice(&good[head..]);
            resealed(bad)
        };
        let same_cost = costs
            .iter()
            .all(|cost| bad.windows(cost.len()).any(|w| w == cost.as_slice()));
        if header::check(&bad).is_err() || !same_cost {
            continue;
        }
        parsed += 1;
        if let Ok(read) = parse(&bad, &key) {
            assert!(compare::same(&read, safe.database()), "round {round}");
        }
    }
    assert!(parsed > 1_000, "only {parsed} went past the header");
    let _ = std::fs::remove_dir_all(&folder);
}
