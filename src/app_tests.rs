use super::*;
use crate::cli::Settings;
use crate::log::{Level, Logger, MemorySink};
use crate::reference::Reference;
use crate::store::{SecretValue, StoreError};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

/// Records whether it was dropped inside a Tokio runtime context. oo7's
/// `dbus::Service` closes its session from `Drop` with `tokio::spawn`, which panics
/// outside one — after a successful lookup and before the exec.
struct DropProbe(Arc<AtomicU8>);

impl Drop for DropProbe {
    fn drop(&mut self) {
        let inside = tokio::runtime::Handle::try_current().is_ok();
        self.0.store(if inside { 1 } else { 2 }, Ordering::SeqCst);
    }
}

impl SecretStore for DropProbe {
    fn lookup(
        &self,
        _reference: &Reference,
    ) -> impl std::future::Future<Output = Result<Option<SecretValue>, StoreError>> {
        std::future::ready(Ok(None))
    }

    fn probe(
        &self,
        _reference: &Reference,
    ) -> impl std::future::Future<Output = Result<bool, StoreError>> {
        std::future::ready(Ok(false))
    }

    fn create(
        &self,
        _reference: &Reference,
        _value: &SecretValue,
    ) -> impl std::future::Future<Output = Result<(), StoreError>> {
        std::future::ready(Ok(()))
    }
}

fn settings() -> Settings {
    Settings {
        timeout: Duration::from_millis(200),
        log_level: Level::Debug,
        allow_plain_session: false,
    }
}

#[test]
fn the_store_is_dropped_inside_the_runtime() {
    let flag = Arc::new(AtomicU8::new(0));
    let probe = Arc::clone(&flag);
    let logger = Logger::new(Level::Debug, Box::new(MemorySink::default()));
    let mut stdout = Vec::new();
    let outcome = execute(
        Mode::Check {
            json: true,
            names: vec![],
            files: vec![],
        },
        vec![],
        move |_: &Settings| DropProbe(probe),
        &settings(),
        &logger,
        &mut stdout,
    );
    assert!(matches!(outcome, Outcome::Exit(0)), "{outcome:?}");
    assert_eq!(
        flag.load(Ordering::SeqCst),
        1,
        "1 = dropped inside the runtime"
    );
}

#[test]
fn an_exec_plan_comes_back_without_running_anything() {
    let logger = Logger::new(Level::Off, Box::new(MemorySink::default()));
    let mut stdout = Vec::new();
    let outcome = execute(
        Mode::Exec {
            names: vec![],
            fds: vec![],
            command: vec!["server".into()],
        },
        vec![("PATH".into(), "/usr/bin".into())],
        |_: &Settings| crate::store::InMemorySecretStore::new(),
        &settings(),
        &logger,
        &mut stdout,
    );
    assert!(
        matches!(outcome, Outcome::Exec(ref plan) if plan.program == "server"),
        "{outcome:?}"
    );
    assert_eq!(stdout, b"");
}
