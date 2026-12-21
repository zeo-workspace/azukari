//! Closes the safe when the screen locks or the machine is about to sleep.
//!
//! Best effort: without a session or system bus, the safe still closes by its own time
//! and with `azukari lock`. Anybody on the bus can send these signals, which is fine:
//! they can only close it.

use crate::log::{Level, Logger};
use oo7::zbus::export::ordered_stream::OrderedStreamExt;
use oo7::zbus::{Connection, MatchRule, MessageStream, message::Type};
use serde_json::json;
use std::sync::Arc;

type Close = Arc<dyn Fn(&'static str) + Send + Sync>;

struct Signal {
    system: bool,
    interface: &'static str,
    member: &'static str,
    why: &'static str,
}

const SIGNALS: [Signal; 3] = [
    Signal {
        system: false,
        interface: "org.freedesktop.ScreenSaver",
        member: "ActiveChanged",
        why: "screen_locked",
    },
    Signal {
        system: false,
        interface: "org.gnome.ScreenSaver",
        member: "ActiveChanged",
        why: "screen_locked",
    },
    Signal {
        system: true,
        interface: "org.freedesktop.login1.Manager",
        member: "PrepareForSleep",
        why: "sleep",
    },
];

/// Starts watching, each signal on a thread of its own, and returns.
pub fn start(level: Level, close: Box<dyn Fn(&'static str) + Send + Sync>) {
    let close: Close = Arc::from(close);
    for signal in &SIGNALS {
        let close = Arc::clone(&close);
        std::thread::spawn(move || {
            if let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                runtime.block_on(watch(signal, level, &close));
            }
        });
    }
}

async fn watch(signal: &Signal, level: Level, close: &Close) {
    let result = follow(signal, close).await;
    let detail = result.err().map(|error| error.to_string());
    Logger::stderr(level).log(
        Level::Warn,
        "not_watching",
        json!({"signal": signal.member, "interface": signal.interface, "detail": detail}),
    );
}

/// Returns only when the bus is gone.
async fn follow(signal: &Signal, close: &Close) -> oo7::zbus::Result<()> {
    let bus = if signal.system {
        Connection::system().await?
    } else {
        Connection::session().await?
    };
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(signal.interface)
        .member(signal.member)
        .build()?;
    let mut messages = MessageStream::for_match_rule(rule, &bus, None).await?;
    while let Some(message) = messages.next().await {
        // `true`: it is locking, or about to sleep.
        if message?.body().deserialize::<bool>().is_ok_and(|on| on) {
            close(signal.why);
        }
    }
    Ok(())
}
