//! The fixed in-memory store behind `azukari-memstore`, so the integration and leak
//! tests drive the real exec path without any D-Bus. Built only with `test-support`.
//! The values are fixtures, not credentials.

use crate::store::InMemorySecretStore;

pub const FIGMA_VALUE: &[u8] = b"fixture-figma-value-0001";
pub const GITHUB_VALUE: &[u8] = b"fixture-github-pat-0002";

pub fn store() -> InMemorySecretStore {
    InMemorySecretStore::new()
        .with_value("figma", "api-key", FIGMA_VALUE)
        .with_value("github", "pat", GITHUB_VALUE)
        .with_value("nul", "value", b"a\0b")
        .with_locked("wallet", "locked")
        .with_hang("slow", "item")
        .with_ambiguous("dup", "item", 2)
        // Over MAX_ARG_STRLEN (128 KiB): execve refuses it with E2BIG.
        .with_value("big", "value", &vec![b'a'; 200_000])
}
