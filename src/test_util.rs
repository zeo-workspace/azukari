//! Helpers shared by the unit tests.

use crate::reference::{Reference, parse};
use std::ffi::OsString;

pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime.block_on(future),
        Err(error) => panic!("runtime: {error}"),
    }
}

pub fn reference(text: &str) -> Reference {
    match parse(text) {
        Ok(reference) => reference,
        Err(error) => panic!("{text}: {error:?}"),
    }
}

pub fn os(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

pub fn env(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    pairs
        .iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect()
}
