//! glue (stub).
use crate::store::SecretStore;
use std::process::ExitCode;

pub fn main_with<S: SecretStore>(_store: S) -> ExitCode { unimplemented!() }
