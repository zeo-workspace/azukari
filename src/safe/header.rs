//! The part of a KDBX4 file read before the password proves anything: which key
//! derivation, and with what cost.
//!
//! Checked here, before the `keepass` crate sees the file, for two reasons. The crate
//! panics on a compression field that is too short (measured 2026-12-24, 0.18.9), and a
//! release build aborts on a panic. And a file asking for 100 GiB of memory would be
//! believed: nothing authenticates these numbers until the key they produce exists.

use super::SafeError;

const MAGIC: [u8; 8] = [0x03, 0xd9, 0xa2, 0x9a, 0x67, 0xfb, 0x4b, 0xb5];
const FIELD_END: u8 = 0;
const FIELD_COMPRESSION: u8 = 3;
const FIELD_KDF: u8 = 11;
const FIELD_PUBLIC_DATA: u8 = 12;

const ARGON2D: [u8; 16] = [
    0xef, 0x63, 0x6d, 0xdf, 0x8c, 0x29, 0x44, 0x4b, 0x91, 0xf7, 0xa9, 0xa4, 0x03, 0xe3, 0x0a, 0x0c,
];
const ARGON2ID: [u8; 16] = [
    0x9e, 0x29, 0x8b, 0x19, 0x56, 0xdb, 0x47, 0x73, 0xb2, 0x3d, 0xfc, 0x3e, 0xc6, 0xf0, 0xa1, 0xe6,
];

const KIB: u64 = 1024;
/// `KeePassXC` offers up to 1 GiB in its interface for a one-second unlock.
const MAX_MEMORY: u64 = 2 * KIB * KIB * KIB;
const MAX_ITERATIONS: u64 = 1_000;
const MAX_LANES: u64 = 64;

/// Whether this is a file the agent can open and write back.
pub fn check(data: &[u8]) -> Result<(), SafeError> {
    let mut derivation = false;
    let mut cursor = Cursor(data);
    if cursor.take(8)? != MAGIC {
        return Err(SafeError::NotASafe);
    }
    let _minor = cursor.u16()?;
    match cursor.u16()? {
        4 => {}
        3 => return Err(SafeError::OldFormat),
        _ => return Err(SafeError::NotASafe),
    }
    loop {
        let field = cursor.u8()?;
        let length = cursor.u32()?;
        let content = cursor.take(length)?;
        match field {
            FIELD_END if derivation => return Ok(()),
            FIELD_END => return Err(SafeError::Damaged("no key derivation settings")),
            FIELD_KDF => {
                check_kdf(content)?;
                derivation = true;
            }
            FIELD_COMPRESSION if content.len() != 4 => {
                return Err(SafeError::Damaged("a setting has the wrong size"));
            }
            FIELD_PUBLIC_DATA => dictionary(content, |_, _| Ok(()))?,
            _ => {}
        }
    }
}

fn check_kdf(data: &[u8]) -> Result<(), SafeError> {
    let mut kind = None;
    let (mut memory, mut iterations, mut lanes, mut version, mut salt) = (0, 0, 0, 0, 0);
    dictionary(data, |name, value| {
        match name {
            b"$UUID" => kind = Some(value),
            b"S" => salt = value.len(),
            b"M" => memory = number(value)?,
            b"I" => iterations = number(value)?,
            b"P" => lanes = number(value)?,
            b"V" => version = number(value)?,
            _ => {}
        }
        Ok(())
    })?;
    if !kind.is_some_and(|kind| kind == ARGON2D || kind == ARGON2ID) {
        return Err(SafeError::Unsupported(
            "the safe must use Argon2; change it in KeePassXC, Database Security",
        ));
    }
    let sound = (1..=MAX_LANES).contains(&lanes)
        && (8 * KIB * lanes..=MAX_MEMORY).contains(&memory)
        && (1..=MAX_ITERATIONS).contains(&iterations)
        && matches!(version, 0x10 | 0x13)
        && (8..=64).contains(&salt);
    if sound {
        Ok(())
    } else {
        Err(SafeError::Unsupported(
            "its key derivation settings are out of the accepted range",
        ))
    }
}

/// KDBX's typed list of names and values. A value whose size does not fit its type makes
/// the crate read past it.
fn dictionary<'a>(
    data: &'a [u8],
    mut each: impl FnMut(&'a [u8], &'a [u8]) -> Result<(), SafeError>,
) -> Result<(), SafeError> {
    let mut cursor = Cursor(data);
    cursor.u16()?;
    loop {
        let size = match cursor.u8()? {
            0 => return Ok(()),
            0x04 | 0x0c => Some(4),
            0x05 | 0x0d => Some(8),
            0x08 => Some(1),
            0x18 | 0x42 => None,
            _ => return Err(SafeError::Damaged("a setting has an unknown type")),
        };
        let length = cursor.u32()?;
        let name = cursor.take(length)?;
        let length = cursor.u32()?;
        let value = cursor.take(length)?;
        if size.is_some_and(|size| size != value.len()) {
            return Err(SafeError::Damaged("a setting has the wrong size"));
        }
        each(name, value)?;
    }
}

fn number(bytes: &[u8]) -> Result<u64, SafeError> {
    match bytes.len() {
        4 | 8 => {
            let mut wide = [0; 8];
            wide[..bytes.len()].copy_from_slice(bytes);
            Ok(u64::from_le_bytes(wide))
        }
        _ => Err(SafeError::Damaged("a setting has the wrong size")),
    }
}

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], SafeError> {
        let (head, tail) = self
            .0
            .split_at_checked(count)
            .ok_or(SafeError::Damaged("it ends in the middle of the header"))?;
        self.0 = tail;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], SafeError> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8, SafeError> {
        self.array::<1>().map(|[byte]| byte)
    }

    fn u16(&mut self) -> Result<u16, SafeError> {
        self.array().map(u16::from_le_bytes)
    }

    /// A length: the format counts in 32 bits.
    fn u32(&mut self) -> Result<usize, SafeError> {
        let length = self.array().map(u32::from_le_bytes)?;
        usize::try_from(length).map_err(|_| SafeError::Damaged("a length does not fit"))
    }
}
