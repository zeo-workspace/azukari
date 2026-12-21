//! The Secret Service, through oo7 (the crate Zed's credential provider uses).
//!
//! - Items are found by the attributes `service` and `account` in every collection,
//!   which is what `secret-tool lookup service S account A` does (R12). A collection
//!   that cannot be searched is skipped rather than allowed to hide an item in another
//!   (review M3); oo7 exposes the one-call Service-level `SearchItems` only under its
//!   `unstable` feature, which a release should not depend on.
//! - Exactly one item must match: two are ambiguous and fail (operator, 2026-11-22).
//! - The session is encrypted (DH): a plain one puts the value on the bus in clear,
//!   where a same-uid `dbus-monitor` sees it. Plain only with `--allow-plain-session`,
//!   logged at warn (review M2). ksecretd and secret-tool use DH by default.
//! - azukari never prompts: a locked item is an error, so a launch cannot wait on a
//!   dialog nobody sees.
//! - A locked collection may hide its items: oo7-daemon encrypts attributes on disk, so
//!   `SearchItems` on its locked collection returns nothing (measured 2026-11-22,
//!   `tests/oo7_daemon_service.rs`), where gnome-keyring and `KWallet` return the locked
//!   item. Nothing found while a collection is locked is therefore `Locked`, not "not
//!   found": the advice is to unlock, never to store a second copy.

use crate::log::{Level, Logger};
use crate::reference::Reference;
use crate::store::{SecretStore, SecretValue, StoreError};
use oo7::dbus::{Error as DbusError, Item, ServiceError};
use serde_json::json;
use std::time::Duration;
use tokio::sync::OnceCell;

/// Connects on the first lookup, so a command that names no reference never touches
/// D-Bus (R5).
#[derive(Debug)]
pub struct Oo7Store {
    method_timeout: Duration,
    allow_plain_session: bool,
    logger: Logger,
    service: OnceCell<oo7::dbus::Service>,
}

impl Oo7Store {
    /// `method_timeout` bounds every D-Bus call at the connection; the resolver bounds
    /// each whole lookup on top of it (R11). oo7's own default is 30 s.
    pub fn new(method_timeout: Duration, allow_plain_session: bool, log_level: Level) -> Self {
        Self {
            method_timeout,
            allow_plain_session,
            logger: Logger::stderr(log_level),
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
                match oo7::dbus::Service::encrypted_with_connection(&connection).await {
                    Ok(service) => Ok(service),
                    Err(error) if refused_by_the_provider(&error) => {
                        if !self.allow_plain_session {
                            return Err(StoreError::EncryptionRefused);
                        }
                        self.logger.log(
                            Level::Warn,
                            "plain_session",
                            json!({"detail": "the Secret Service refused an encrypted session; values cross the bus in clear"}),
                        );
                        oo7::dbus::Service::plain_with_connection(&connection)
                            .await
                            .map_err(|error| unavailable_or_failed(&error))
                    }
                    Err(error) => Err(unavailable_or_failed(&error)),
                }
            })
            .await
    }

    /// The one item matching `reference`, and whether it is locked.
    async fn find(&self, reference: &Reference) -> Result<Option<(Item, bool)>, StoreError> {
        let service = self.service().await?;
        let attributes = [
            ("service", reference.service()),
            ("account", reference.account()),
        ];
        let collections = service.collections().await.map_err(|e| map_error(&e))?;
        let mut matches = Vec::new();
        let mut skipped: Option<StoreError> = None;
        for collection in &collections {
            match collection.search_items(&attributes).await {
                Ok(items) => matches.extend(items),
                Err(error) => {
                    skipped.get_or_insert(map_error(&error));
                }
            }
        }
        if matches.len() > 1 {
            return Err(StoreError::Ambiguous(matches.len()));
        }
        let Some(item) = matches.pop() else {
            // Not found here, but a collection could not be searched: the item may be
            // in it. Fail closed with what that collection said.
            if let Some(error) = skipped {
                return Err(error);
            }
            for collection in &collections {
                if collection.is_locked().await.map_err(|e| map_error(&e))? {
                    return Err(StoreError::Locked);
                }
            }
            return Ok(None);
        };
        let locked = item.is_locked().await.map_err(|e| map_error(&e))?;
        Ok(Some((item, locked)))
    }
}

impl SecretStore for Oo7Store {
    async fn lookup(&self, reference: &Reference) -> Result<Option<SecretValue>, StoreError> {
        match self.find(reference).await? {
            None => Ok(None),
            Some((_, true)) => Err(StoreError::Locked),
            Some((item, false)) => {
                let secret = item.secret().await.map_err(|e| map_error(&e))?;
                Ok(Some(SecretValue::new(secret.as_bytes().to_vec())))
            }
        }
    }

    async fn probe(&self, reference: &Reference) -> Result<bool, StoreError> {
        match self.find(reference).await? {
            None => Ok(false),
            Some((_, true)) => Err(StoreError::Locked),
            Some((_, false)) => Ok(true),
        }
    }

    /// In the default collection, as `secret-tool store` does. A provider without one, or
    /// with it locked, is an error: creating or unlocking it would open a dialog.
    async fn create(&self, reference: &Reference, value: &SecretValue) -> Result<(), StoreError> {
        let service = self.service().await?;
        let collection = service
            .with_alias(oo7::dbus::Service::DEFAULT_COLLECTION)
            .await
            .map_err(|e| map_error(&e))?
            .ok_or_else(|| StoreError::Failed("the keyring has no default collection".into()))?;
        if collection.is_locked().await.map_err(|e| map_error(&e))? {
            return Err(StoreError::Locked);
        }
        let label = format!("{}/{}", reference.service(), reference.account());
        let attributes = [
            ("service", reference.service()),
            ("account", reference.account()),
        ];
        // Marked as text when it is, so the wallet's own editor shows it as a password.
        let secret = std::str::from_utf8(value)
            .map_or_else(|_| oo7::Secret::blob(&**value), oo7::Secret::text);
        collection
            .create_item(&label, &attributes, secret, false, None)
            .await
            .map_err(|e| map_error(&e))?;
        Ok(())
    }
}

/// The provider answered the encrypted `OpenSession` with a method error: it does not
/// offer the algorithm. The same test oo7's `Service::new` uses to fall back.
fn refused_by_the_provider(error: &DbusError) -> bool {
    matches!(
        error,
        DbusError::ZBus(oo7::zbus::Error::MethodError(..) | oo7::zbus::Error::FDO(_))
            | DbusError::Service(ServiceError::ZBus(
                oo7::zbus::Error::MethodError(..) | oo7::zbus::Error::FDO(_)
            ))
    )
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
