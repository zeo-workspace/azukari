//! A fake Secret Service on a private `dbus-daemon`, so the oo7 path of the real
//! `azukari` binary runs end to end without the operator's session bus or wallet.
//!
//! The bus config has no `<servicedir>`: nothing can be D-Bus-activated on it, so a
//! real secrets daemon can never start against it. It offers the encrypted session
//! (dh-ietf1024-sha256-aes128-cbc-pkcs7, through oo7's own key exchange and AES) and
//! the plain one, or the plain one only. Stage 2 replaces this with oo7-daemon itself;
//! this fake covers only what azukari calls.

#![allow(dead_code)]
// The shapes below are dictated by zbus's `#[interface]`: methods take `&self` and
// owned arguments whether or not they use them.
#![allow(
    clippy::unused_self,
    clippy::needless_pass_by_value,
    clippy::used_underscore_binding
)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::{OwnedObjectPath, OwnedVariant, Str, Variant, fdo, interface};

const ROOT: &str = "/org/freedesktop/secrets";
const DH: &str = "dh-ietf1024-sha256-aes128-cbc-pkcs7";
const SESSIONS: usize = 8;
const IV: [u8; 16] = [7; 16];

fn session_path(n: usize) -> String {
    format!("{ROOT}/session/s{n}")
}

/// How the fake behaves beyond its items.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// Refuse the encrypted session, as an old or misconfigured provider would.
    pub plain_only: bool,
    /// List first a collection whose `SearchItems` fails.
    pub broken_collection: bool,
}

#[derive(Default)]
struct Shared {
    next_session: AtomicUsize,
    keys: Mutex<HashMap<String, Arc<oo7::Key>>>,
    secret_reads: AtomicUsize,
    sessions: Mutex<Vec<&'static str>>,
}

/// One stored item: which collection holds it, its attributes, its value.
#[derive(Clone, Debug)]
pub struct FakeItem {
    pub collection: &'static str,
    pub attributes: Vec<(&'static str, &'static str)>,
    pub secret: &'static [u8],
    pub locked: bool,
}

/// The `secret-tool store --label … service S account A` shape: it adds the generic
/// schema attribute, which a search by service/account must still match.
pub fn secret_tool_item(
    service: &'static str,
    account: &'static str,
    secret: &'static [u8],
) -> FakeItem {
    FakeItem {
        collection: "login",
        attributes: vec![
            ("xdg:schema", "org.freedesktop.Secret.Generic"),
            ("service", service),
            ("account", account),
        ],
        secret,
        locked: false,
    }
}

pub struct FakeBus {
    daemon: Child,
    dir: PathBuf,
    shared: Arc<Shared>,
    pub address: String,
}

impl FakeBus {
    /// How many `GetSecret` calls the service answered.
    pub fn secret_reads(&self) -> usize {
        self.shared.secret_reads.load(Ordering::SeqCst)
    }

    /// The algorithm of every session opened, in order ("plain" or "dh").
    pub fn sessions(&self) -> Vec<&'static str> {
        self.shared
            .sessions
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }
}

impl Drop for FakeBus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

pub fn start(items: Vec<FakeItem>) -> FakeBus {
    start_with(items, Options::default())
}

pub fn start_with(items: Vec<FakeItem>, options: Options) -> FakeBus {
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("azukari-fakebus-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(error) = std::fs::create_dir_all(&dir) {
        panic!("{error}");
    }
    let config = dir.join("bus.conf");
    let socket = dir.join("bus");
    let xml = format!(
        r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path={}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
        socket.display()
    );
    if let Err(error) = std::fs::write(&config, xml) {
        panic!("{error}");
    }
    let daemon = Command::new("dbus-daemon")
        .arg(format!("--config-file={}", config.display()))
        .args(["--nofork", "--print-address=1"])
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn();
    let mut daemon = match daemon {
        Ok(daemon) => daemon,
        Err(error) => panic!("dbus-daemon: {error} (the fake bus needs sys-apps/dbus)"),
    };
    let mut address = String::new();
    if let Some(stdout) = daemon.stdout.take() {
        let _ = BufReader::new(stdout).read_line(&mut address);
    }
    let address = address.trim().to_owned();
    assert!(
        address.starts_with("unix:"),
        "dbus-daemon printed {address:?}"
    );

    let (ready, wait) = std::sync::mpsc::channel();
    let serve_address = address.clone();
    let shared = Arc::new(Shared::default());
    let serve_shared = Arc::clone(&shared);
    std::thread::spawn(move || {
        let runtime = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(error) => {
                let _ = ready.send(Err(error.to_string()));
                return;
            }
        };
        runtime.block_on(async move {
            match serve(&serve_address, items, options, serve_shared).await {
                Ok(connection) => {
                    let _ = ready.send(Ok(()));
                    std::future::pending::<()>().await;
                    drop(connection);
                }
                Err(error) => {
                    let _ = ready.send(Err(error.to_string()));
                }
            }
        });
    });
    match wait.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(())) => {}
        Ok(Err(error)) => panic!("fake service: {error}"),
        Err(error) => panic!("fake service did not start: {error}"),
    }
    FakeBus {
        daemon,
        dir,
        shared,
        address,
    }
}

fn path(text: &str) -> OwnedObjectPath {
    match OwnedObjectPath::try_from(text) {
        Ok(path) => path,
        Err(error) => panic!("{text}: {error}"),
    }
}

fn matches(stored: &HashMap<String, String>, query: &HashMap<String, String>) -> bool {
    query.iter().all(|(k, v)| stored.get(k) == Some(v))
}

#[derive(Clone)]
struct Stored {
    path: OwnedObjectPath,
    collection: &'static str,
    attributes: HashMap<String, String>,
    locked: bool,
}

struct Service {
    collections: Vec<OwnedObjectPath>,
    items: Vec<Stored>,
    options: Options,
    shared: Arc<Shared>,
}

#[interface(name = "org.freedesktop.Secret.Service")]
impl Service {
    fn open_session(
        &self,
        algorithm: &str,
        input: Variant<'_>,
    ) -> fdo::Result<(OwnedVariant, OwnedObjectPath)> {
        let n = self.shared.next_session.fetch_add(1, Ordering::SeqCst) % SESSIONS;
        let session = session_path(n);
        match algorithm {
            "plain" => {
                self.shared.keys.lock().map_err(poisoned)?.remove(&session);
                self.shared.sessions.lock().map_err(poisoned)?.push("plain");
                Ok((OwnedVariant::from(Str::from("")), path(&session)))
            }
            DH if !self.options.plain_only => {
                let client = oo7::Key::try_from(input).map_err(failed)?;
                let private = oo7::Key::generate_private_key().map_err(failed)?;
                let public = oo7::Key::generate_public_key(&private).map_err(failed)?;
                let aes = oo7::Key::generate_aes_key(&private, &client).map_err(failed)?;
                self.shared
                    .keys
                    .lock()
                    .map_err(poisoned)?
                    .insert(session.clone(), Arc::new(aes));
                self.shared.sessions.lock().map_err(poisoned)?.push("dh");
                Ok((OwnedVariant::from(public), path(&session)))
            }
            other => Err(fdo::Error::NotSupported(format!("{other} not offered"))),
        }
    }

    fn search_items(
        &self,
        attributes: HashMap<String, String>,
    ) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
        let found = self
            .items
            .iter()
            .filter(|item| matches(&item.attributes, &attributes));
        let (locked, unlocked): (Vec<&Stored>, Vec<&Stored>) = found.partition(|item| item.locked);
        (
            unlocked.into_iter().map(|item| item.path.clone()).collect(),
            locked.into_iter().map(|item| item.path.clone()).collect(),
        )
    }

    fn read_alias(&self, name: &str) -> OwnedObjectPath {
        if name == "default" {
            path(&format!("{ROOT}/collection/login"))
        } else {
            path("/")
        }
    }

    #[zbus(property)]
    fn collections(&self) -> Vec<OwnedObjectPath> {
        self.collections.clone()
    }
}

fn failed(error: impl std::fmt::Display) -> fdo::Error {
    fdo::Error::Failed(error.to_string())
}

fn poisoned<T>(_: T) -> fdo::Error {
    fdo::Error::Failed("poisoned".into())
}

struct Collection {
    items: Vec<Stored>,
    broken: bool,
}

#[interface(name = "org.freedesktop.Secret.Collection")]
impl Collection {
    fn search_items(
        &self,
        attributes: HashMap<String, String>,
    ) -> fdo::Result<Vec<OwnedObjectPath>> {
        if self.broken {
            return Err(fdo::Error::Failed(
                "this collection cannot be searched".into(),
            ));
        }
        Ok(self
            .items
            .iter()
            .filter(|item| matches(&item.attributes, &attributes))
            .map(|item| item.path.clone())
            .collect())
    }

    #[zbus(property)]
    fn items(&self) -> Vec<OwnedObjectPath> {
        self.items.iter().map(|item| item.path.clone()).collect()
    }

    #[zbus(property)]
    fn label(&self) -> String {
        "fake".to_owned()
    }

    #[zbus(property)]
    fn locked(&self) -> bool {
        false
    }
}

struct Item {
    stored: Stored,
    secret: Vec<u8>,
    shared: Arc<Shared>,
}

#[derive(serde::Serialize, zbus::Type)]
struct SecretStruct(OwnedObjectPath, Vec<u8>, Vec<u8>, String);

#[interface(name = "org.freedesktop.Secret.Item")]
impl Item {
    fn get_secret(&self, session: OwnedObjectPath) -> fdo::Result<(SecretStruct,)> {
        self.shared.secret_reads.fetch_add(1, Ordering::SeqCst);
        if self.stored.locked {
            return Err(fdo::Error::AccessDenied("locked".into()));
        }
        let key = self
            .shared
            .keys
            .lock()
            .map_err(poisoned)?
            .get(session.as_str())
            .cloned();
        let (parameters, value) = match key {
            Some(key) => (
                IV.to_vec(),
                oo7::crypto::encrypt(&self.secret, &key, IV).map_err(failed)?,
            ),
            None => (Vec::new(), self.secret.clone()),
        };
        Ok((SecretStruct(
            session,
            parameters,
            value,
            "text/plain".to_owned(),
        ),))
    }

    #[zbus(property)]
    fn locked(&self) -> bool {
        self.stored.locked
    }

    #[zbus(property)]
    fn attributes(&self) -> HashMap<String, String> {
        self.stored.attributes.clone()
    }

    #[zbus(property)]
    fn label(&self) -> String {
        "fake item".to_owned()
    }
}

struct Session;

#[interface(name = "org.freedesktop.Secret.Session")]
impl Session {
    fn close(&self) {}
}

async fn serve(
    address: &str,
    items: Vec<FakeItem>,
    options: Options,
    shared: Arc<Shared>,
) -> zbus::Result<zbus::Connection> {
    let mut names = vec!["login", "other"];
    if options.broken_collection {
        names.insert(0, "broken");
    }
    let mut stored = Vec::new();
    let mut secrets = Vec::new();
    for (index, item) in items.iter().enumerate() {
        stored.push(Stored {
            path: path(&format!("{ROOT}/collection/{}/i{index}", item.collection)),
            collection: item.collection,
            attributes: item
                .attributes
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            locked: item.locked,
        });
        secrets.push(item.secret.to_vec());
    }
    let mut builder = zbus::connection::Builder::address(address)
        .name("org.freedesktop.secrets")
        .serve_at(
            ROOT,
            Service {
                collections: names
                    .iter()
                    .map(|n| path(&format!("{ROOT}/collection/{n}")))
                    .collect(),
                items: stored.clone(),
                options,
                shared: Arc::clone(&shared),
            },
        );
    for n in 0..SESSIONS {
        builder = builder.serve_at(session_path(n), Session);
    }
    for name in names {
        builder = builder.serve_at(
            format!("{ROOT}/collection/{name}"),
            Collection {
                items: stored
                    .iter()
                    .filter(|s| s.collection == name)
                    .cloned()
                    .collect(),
                broken: name == "broken",
            },
        );
    }
    for (stored, secret) in stored.into_iter().zip(secrets) {
        let item_path = stored.path.to_string();
        builder = builder.serve_at(
            item_path,
            Item {
                stored,
                secret,
                shared: Arc::clone(&shared),
            },
        );
    }
    builder.build().await
}
