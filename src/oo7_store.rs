//! The Secret Service, through oo7 (the crate Zed's credential provider uses).
//!
//! Items are found by the attributes `service` and `account` across every collection,
//! which is what `secret-tool lookup service S account A` does (R12). azukari never
//! prompts: a locked item is an error, so a launch cannot wait on a dialog nobody sees.

use crate::reference::Reference;
use crate::store::{SecretStore, SecretValue, StoreError};
use oo7::dbus::{Error as DbusError, ServiceError};
use std::time::Duration;
use tokio::sync::OnceCell;

/// Connects on the first lookup, so a command whose environment holds no reference
/// never touches D-Bus (R5).
#[derive(Debug)]
pub struct Oo7Store {
    method_timeout: Duration,
    service: OnceCell<oo7::dbus::Service>,
}

impl Oo7Store {
    /// `method_timeout` bounds every D-Bus call at the connection; the resolver bounds
    /// each whole lookup on top of it (R11). oo7's own default is 30 s.
    pub fn new(method_timeout: Duration) -> Self {
        Self {
            method_timeout,
            service: OnceCell::new(),
        }
    }

    async fn service(&self) -> Result<&oo7::dbus::Service, StoreError> {
        self.service
            .get_or_try_init(|| async {
                let connection = oo7::zbus::connection::Builder::session()
                    .method_timeout(self.method_timeout)
                    .build()
                    .await
                    .map_err(|error| StoreError::Unavailable(error.to_string()))?;
                // Encrypted session first, plain as a fallback, as oo7's `Service::new`.
                oo7::dbus::Service::new_with_connection(&connection)
                    .await
                    .map_err(|error| unavailable_or_failed(&error))
            })
            .await
    }
}

impl SecretStore for Oo7Store {
    async fn lookup(&self, reference: &Reference) -> Result<Option<SecretValue>, StoreError> {
        let service = self.service().await?;
        let attributes = [
            ("service", reference.service()),
            ("account", reference.account()),
        ];
        let collections = service.collections().await.map_err(|e| map_error(&e))?;
        let mut locked = false;
        for collection in collections {
            let items = collection
                .search_items(&attributes)
                .await
                .map_err(|e| map_error(&e))?;
            for item in items {
                if item.is_locked().await.map_err(|e| map_error(&e))? {
                    locked = true;
                    continue;
                }
                let secret = item.secret().await.map_err(|e| map_error(&e))?;
                return Ok(Some(SecretValue::new(secret.as_bytes().to_vec())));
            }
        }
        if locked {
            Err(StoreError::Locked)
        } else {
            Ok(None)
        }
    }

    /// Red stub: reads the value.
    async fn probe(&self, reference: &Reference) -> Result<bool, StoreError> {
        self.lookup(reference).await.map(|v| v.is_some())
    }
}

fn map_error(error: &DbusError) -> StoreError {
    match error {
        DbusError::Service(ServiceError::IsLocked(_)) | DbusError::Dismissed => StoreError::Locked,
        other => unavailable_or_failed(other),
    }
}

/// A transport failure means "cannot reach the store"; anything else is the store's
/// own answer.
fn unavailable_or_failed(error: &DbusError) -> StoreError {
    match error {
        DbusError::ZBus(_) | DbusError::IO(_) => StoreError::Unavailable(error.to_string()),
        _ => StoreError::Failed(error.to_string()),
    }
}
