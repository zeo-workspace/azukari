use super::*;
use serde_json::{Value, json};

fn lines(sink: &MemorySink) -> Vec<Value> {
    sink.contents()
        .lines()
        .map(|line| match serde_json::from_str(line) {
            Ok(value) => value,
            Err(error) => panic!("not JSON: {line:?}: {error}"),
        })
        .collect()
}

#[test]
fn levels_parse_case_insensitively() {
    assert_eq!(Level::parse("off"), Some(Level::Off));
    assert_eq!(Level::parse("ERROR"), Some(Level::Error));
    assert_eq!(Level::parse("Warn"), Some(Level::Warn));
    assert_eq!(Level::parse("info"), Some(Level::Info));
    assert_eq!(Level::parse("debug"), Some(Level::Debug));
    assert_eq!(Level::parse("trace"), None);
    assert_eq!(Level::parse(""), None);
}

#[test]
fn the_default_level_is_error() {
    // An MCP client copies the server's stderr into its own log: quiet by default.
    assert_eq!(Level::default(), Level::Error);
}

#[test]
fn an_event_is_one_json_object_per_line() {
    let sink = MemorySink::default();
    let logger = Logger::new(Level::Info, Box::new(sink.clone()));
    logger.log(
        Level::Info,
        "resolve",
        json!({"ref": "secret://a/b", "ok": true}),
    );
    logger.log(Level::Error, "unresolved", json!({"var": "A"}));
    let events = lines(&sink);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["event"], "resolve");
    assert_eq!(events[0]["level"], "info");
    assert_eq!(events[0]["ref"], "secret://a/b");
    assert_eq!(events[0]["ok"], true);
    assert!(events[0]["ts_ms"].is_u64());
    assert_eq!(events[1]["level"], "error");
    assert_eq!(events[1]["var"], "A");
}

#[test]
fn events_below_the_level_are_dropped() {
    let sink = MemorySink::default();
    let logger = Logger::new(Level::Error, Box::new(sink.clone()));
    logger.log(Level::Info, "resolve", json!({}));
    logger.log(Level::Debug, "debug", json!({}));
    logger.log(Level::Error, "unresolved", json!({}));
    let events = lines(&sink);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["event"], "unresolved");
    assert!(logger.enabled(Level::Error));
    assert!(!logger.enabled(Level::Info));
}

#[test]
fn off_drops_everything() {
    let sink = MemorySink::default();
    let logger = Logger::new(Level::Off, Box::new(sink.clone()));
    logger.log(Level::Error, "unresolved", json!({}));
    assert_eq!(sink.contents(), "");
}

#[test]
fn fields_cannot_override_the_envelope() {
    let sink = MemorySink::default();
    let logger = Logger::new(Level::Info, Box::new(sink.clone()));
    logger.log(
        Level::Info,
        "resolve",
        json!({"event": "forged", "level": "debug"}),
    );
    let events = lines(&sink);
    assert_eq!(events[0]["event"], "resolve");
    assert_eq!(events[0]["level"], "info");
}
