//! A throwaway Secret Service: the real `oo7-daemon` on a private `dbus-daemon`, with a
//! keyring in a temporary directory (SECRETS-LAUNCHER-PROPOSAL §10, stage 2).
//!
//! Isolation is the point, so every layer is closed off on its own:
//! - The bus is one this harness starts, on a socket in its own directory, and its config
//!   has no `<servicedir>`: nothing can be D-Bus-activated on it, and the operator's
//!   session bus (where `KWallet` answers on the desktop) is never named anywhere.
//! - `oo7-daemon` runs with an empty environment whose `HOME` and `XDG_*` point into the
//!   daemon's temporary directory. At start it looks under `XDG_DATA_HOME` for keyrings
//!   and a `kwalletd` directory to take over (its log: `No kwalletd directory found,
//!   skipping KWallet discovery`); with a real `HOME` it would find the operator's.
//! - azukari gets a second, separate directory for its own `HOME`, `XDG_*` and `TMPDIR`,
//!   so the leak test can scan everything azukari could have written without tripping
//!   over the daemon's keyring file.
//!
//! With no keyring on disk, oo7-daemon 0.7.3 creates the `login` collection (alias
//! `default`) — *locked* when nothing is on stdin, so every `CreateItem` then waits on a
//! prompter that does not exist; unlocked when `--login` reads a password from stdin —
//! plus a `session` collection held in memory (measured on the lab image, 2026-11-22).
//! The harness takes the second shape, which is what a desktop login leaves behind: a
//! password-protected keyring, unlocked. Items are seeded through oo7's own client API
//! over an encrypted session: the image has no `secret-tool`.

#![allow(dead_code)]

mod bus_capture;

pub use bus_capture::BusCapture;

use std::io::{BufRead, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// What `secret-tool store service S account A` writes, so the search azukari makes is
/// the one it would make against a keyring filled by hand.
const SCHEMA: (&str, &str) = ("xdg:schema", "org.freedesktop.Secret.Generic");

/// Set to `1` to turn a missing `oo7-daemon` into a failure instead of a skip.
pub const REQUIRE_ENV: &str = "AZUKARI_REQUIRE_OO7_DAEMON";

/// The throwaway keyring's password. It protects only a keyring that is deleted with its
/// directory when the test ends.
const KEYRING_PASSWORD: &[u8] = b"azukari-throwaway-keyring";

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// A program on the test process's own `PATH`, plus the sbin directories, where Gentoo
/// installs `dbus-daemon` and `dbus-monitor`.
pub fn find_program(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(["/usr/local/sbin", "/usr/sbin", "/sbin"].map(PathBuf::from))
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// The daemon, its bus and both temporary directories; torn down on drop.
pub struct ThrowawaySecretService {
    bus: Child,
    daemon: Child,
    root: PathBuf,
    pub address: String,
    /// `HOME`, `XDG_*` and `TMPDIR` handed to azukari.
    pub client_dir: PathBuf,
}

/// Starts the throwaway service, or returns `None` after saying loudly that the test is
/// skipped because the image lacks `oo7-daemon`.
pub fn start_or_skip(test: &str) -> Option<ThrowawaySecretService> {
    let (Some(daemon), Some(bus)) = (find_program("oo7-daemon"), find_program("dbus-daemon"))
    else {
        let message = format!(
            "SKIPPED {test}: oo7-daemon or dbus-daemon not on PATH; the real Secret Service \
             path is NOT covered (the lab image has both; set {REQUIRE_ENV}=1 to fail instead)"
        );
        assert!(
            std::env::var_os(REQUIRE_ENV).is_none_or(|v| v != "1"),
            "{message}"
        );
        // A skip must be visible in the test output, not only in a passing count.
        #[allow(clippy::disallowed_macros)]
        {
            eprintln!("{message}");
        }
        return None;
    };
    Some(start(&daemon, &bus))
}

fn start(daemon_program: &Path, bus_program: &Path) -> ThrowawaySecretService {
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let root = std::env::temp_dir().join(format!("azukari-oo7d-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let daemon_dir = root.join("daemon");
    let client_dir = root.join("client");
    for dir in [&daemon_dir, &client_dir] {
        make_xdg_tree(dir);
    }
    let (bus, address) = start_bus(bus_program, &root);
    let daemon = start_daemon(daemon_program, &daemon_dir, &address);
    let service = ThrowawaySecretService {
        bus,
        daemon,
        root,
        address,
        client_dir,
    };
    service.wait_until_ready();
    service
}

fn make_xdg_tree(dir: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    for sub in ["home", "data", "config", "cache", "state", "runtime", "tmp"] {
        let path = dir.join(sub);
        if let Err(error) = std::fs::create_dir_all(&path) {
            panic!("{}: {error}", path.display());
        }
        // XDG_RUNTIME_DIR must be 0700 or clients refuse it; the rest follow suit.
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700));
    }
}

/// `HOME`, `XDG_*` and `TMPDIR` inside `dir`, nothing else.
pub fn xdg_env(dir: &Path) -> Vec<(&'static str, PathBuf)> {
    vec![
        ("HOME", dir.join("home")),
        ("XDG_DATA_HOME", dir.join("data")),
        ("XDG_CONFIG_HOME", dir.join("config")),
        ("XDG_CACHE_HOME", dir.join("cache")),
        ("XDG_STATE_HOME", dir.join("state")),
        ("XDG_RUNTIME_DIR", dir.join("runtime")),
        ("TMPDIR", dir.join("tmp")),
    ]
}

fn start_bus(program: &Path, root: &Path) -> (Child, String) {
    let config = root.join("bus.conf");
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
        root.join("bus").display()
    );
    if let Err(error) = std::fs::write(&config, xml) {
        panic!("{error}");
    }
    let bus = Command::new(program)
        .arg(format!("--config-file={}", config.display()))
        .args(["--nofork", "--print-address=1"])
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn();
    let mut bus = match bus {
        Ok(bus) => bus,
        Err(error) => panic!("dbus-daemon: {error}"),
    };
    let mut address = String::new();
    if let Some(stdout) = bus.stdout.take() {
        let _ = BufReader::new(stdout).read_line(&mut address);
    }
    let address = address.trim().to_owned();
    // The one guard that matters most: this address is ours, never the session bus.
    let ours = format!("unix:path={}", root.join("bus").display());
    assert!(
        address.starts_with(&ours),
        "dbus-daemon printed {address:?}"
    );
    (bus, address)
}

fn start_daemon(program: &Path, dir: &Path, address: &str) -> Child {
    let log = match std::fs::File::create(dir.join("oo7-daemon.log")) {
        Ok(log) => log,
        Err(error) => panic!("{error}"),
    };
    let stderr = match log.try_clone() {
        Ok(stderr) => stderr,
        Err(error) => panic!("{error}"),
    };
    let daemon = Command::new(program)
        .args(["--login", "--verbose"])
        .env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("DBUS_SESSION_BUS_ADDRESS", address)
        .envs(xdg_env(dir))
        .stdin(Stdio::piped())
        .stdout(log)
        .stderr(stderr)
        .spawn();
    let mut daemon = match daemon {
        Ok(daemon) => daemon,
        Err(error) => panic!("oo7-daemon: {error}"),
    };
    // `--login` reads the password up to EOF: write it, then close stdin.
    if let Some(mut stdin) = daemon.stdin.take()
        && let Err(error) = stdin.write_all(KEYRING_PASSWORD)
    {
        panic!("oo7-daemon stdin: {error}");
    }
    daemon
}

impl ThrowawaySecretService {
    /// The daemon's own log, for a failing assertion's message.
    pub fn daemon_log(&self) -> String {
        std::fs::read_to_string(self.root.join("daemon/oo7-daemon.log")).unwrap_or_default()
    }

    /// Runs `body` against an encrypted oo7 client on the private bus, inside its own
    /// runtime, and drops the connection inside it (zbus's tasks belong to the runtime).
    pub fn with_client<T>(
        &self,
        body: impl AsyncFnOnce(&oo7::dbus::Service) -> Result<T, oo7::dbus::Error>,
    ) -> Result<T, oo7::dbus::Error> {
        let runtime = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(error) => panic!("{error}"),
        };
        runtime.block_on(async {
            let connection = zbus::connection::Builder::address(self.address.as_str())
                .method_timeout(Duration::from_secs(10))
                .build()
                .await?;
            let service = oo7::dbus::Service::encrypted_with_connection(&connection).await?;
            let result = body(&service).await;
            drop(service);
            drop(connection);
            result
        })
    }

    fn wait_until_ready(&self) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let ready = self.with_client(async |service| {
                service.with_alias("default").await.map(|c| c.is_some())
            });
            match ready {
                Ok(true) => return,
                _ if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
                other => panic!(
                    "oo7-daemon did not come up: {other:?}\n{}",
                    self.daemon_log()
                ),
            }
        }
    }

    /// Stores `value` under `service`/`account` in the collection with `alias`
    /// (`default` is `login`; `session` is the in-memory one). Never replaces: two calls
    /// with the same attributes leave two items, which is how a duplicate is made.
    pub fn store(&self, alias: &str, service: &str, account: &str, value: &[u8]) {
        let result = self.with_client(async |client| {
            let Some(collection) = client.with_alias(alias).await? else {
                return Err(oo7::dbus::Error::NotFound(alias.to_owned()));
            };
            let attributes = [SCHEMA, ("service", service), ("account", account)];
            let label = format!("azukari test {service}/{account}");
            collection
                .create_item(&label, &attributes, value.to_vec(), false, None)
                .await
                .map(|_| ())
        });
        if let Err(error) = result {
            panic!("store {service}/{account}: {error}\n{}", self.daemon_log());
        }
    }

    /// Locks the collection with `alias`, as a screen lock or `Lock` from a client would.
    pub fn lock(&self, alias: &str) {
        let result = self.with_client(async |client| {
            let Some(collection) = client.with_alias(alias).await? else {
                return Err(oo7::dbus::Error::NotFound(alias.to_owned()));
            };
            collection.lock(None).await?;
            collection.is_locked().await
        });
        match result {
            Ok(true) => {}
            other => panic!("lock {alias}: {other:?}\n{}", self.daemon_log()),
        }
    }

    /// Starts a capture of every message on the private bus from now on.
    pub fn capture(&self) -> BusCapture {
        BusCapture::start(&self.address, &self.root)
    }

    /// Every regular file under azukari's own directories.
    pub fn client_files(&self) -> Vec<PathBuf> {
        let mut files = Vec::new();
        collect_files(&self.client_dir, &mut files);
        files
    }
}

fn collect_files(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => collect_files(&path, files),
            Ok(kind) if kind.is_file() => files.push(path),
            _ => {}
        }
    }
}

impl Drop for ThrowawaySecretService {
    fn drop(&mut self) {
        for child in [&mut self.daemon, &mut self.bus] {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
