//! Fixed in-memory store for the integration tests (stub).
use crate::store::InMemorySecretStore;

pub const FIGMA_VALUE: &[u8] = b"fixture-figma-value-0001";
pub const GITHUB_VALUE: &[u8] = b"fixture-github-pat-0002";

pub fn store() -> InMemorySecretStore { unimplemented!() }
