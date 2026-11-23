//! Every byte that crossed the private bus while azukari ran, captured by `dbus-monitor
//! --pcap`. A plain session would carry the value in clear inside a `GetSecret` reply;
//! an encrypted one carries ciphertext, so the raw capture must not contain the value.
//! It also shows which session algorithm azukari asked for, and whether `check` ever
//! called `GetSecret`.
//!
//! The capture is bracketed by sentinels: a `NameHasOwner` call for a name nobody owns,
//! waited for in the file. The first proves the monitor is live before azukari starts;
//! the last proves everything before it has been written out before the file is read.

use super::find_program;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

static NEXT: AtomicUsize = AtomicUsize::new(0);

pub struct BusCapture {
    monitor: Child,
    file: PathBuf,
    address: String,
    id: usize,
}

impl BusCapture {
    pub(super) fn start(address: &str, root: &Path) -> Self {
        let Some(program) = find_program("dbus-monitor") else {
            panic!("dbus-monitor not on PATH (it ships with sys-apps/dbus, as dbus-daemon does)");
        };
        let id = NEXT.fetch_add(1, Ordering::SeqCst);
        let file = root.join(format!("capture-{id}.pcap"));
        let out = match std::fs::File::create(&file) {
            Ok(out) => out,
            Err(error) => panic!("{error}"),
        };
        let monitor = Command::new(program)
            .args(["--address", address, "--pcap"])
            .env_clear()
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(Stdio::null())
            .spawn();
        let monitor = match monitor {
            Ok(monitor) => monitor,
            Err(error) => panic!("dbus-monitor: {error}"),
        };
        let capture = Self {
            monitor,
            file,
            address: address.to_owned(),
            id,
        };
        capture.mark("begin");
        capture
    }

    /// Sends a sentinel and waits until the monitor has written it.
    fn mark(&self, label: &str) {
        let name = format!("org.azukari.Sentinel.c{}{label}", self.id);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            send_sentinel(&self.address, &name);
            std::thread::sleep(Duration::from_millis(50));
            let bytes = std::fs::read(&self.file).unwrap_or_default();
            if crate::common::contains(&bytes, name.as_bytes()) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "dbus-monitor never wrote sentinel {name}"
            );
        }
    }

    /// Stops the capture and returns every raw byte it recorded.
    pub fn finish(mut self) -> Vec<u8> {
        self.mark("end");
        let _ = self.monitor.kill();
        let _ = self.monitor.wait();
        std::fs::read(&self.file).unwrap_or_default()
    }
}

impl Drop for BusCapture {
    fn drop(&mut self) {
        let _ = self.monitor.kill();
        let _ = self.monitor.wait();
    }
}

fn send_sentinel(address: &str, name: &str) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => panic!("{error}"),
    };
    let result: zbus::Result<()> = runtime.block_on(async {
        let connection = zbus::connection::Builder::address(address).build().await?;
        let proxy = zbus::fdo::DBusProxy::new(&connection).await?;
        let bus_name = zbus::names::BusName::try_from(name)?;
        proxy.name_has_owner(bus_name).await?;
        drop(proxy);
        drop(connection);
        Ok(())
    });
    if let Err(error) = result {
        panic!("sentinel {name}: {error}");
    }
}
