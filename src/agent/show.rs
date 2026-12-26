//! What the operator's commands print. Never a value.

use super::client::Paths;
use super::commands::Command;
use super::wire::{WirePlace, WireSecret, WireStatus};
use crate::check::escape;
use crate::reference::Reference;
use crate::safe::ring::{self, Place};
use crate::secret::Policy;
use serde_json::{Value, json};
use std::fmt::Write as _;

pub fn done(command: &Command, paths: &Paths) -> String {
    let text = match command {
        Command::Init { .. } => {
            return format!(
                "The safe is at {}.\nKeep a copy of its folder and of the password: without \
                 either, the keys are gone.\n",
                escape(&paths.safe.display().to_string())
            );
        }
        Command::Open => "The safe is open.\n",
        Command::Lock => "The safe is closed and every approval is revoked.\n",
        Command::Edit(_) => "Changed.\n",
        Command::Remove(_) => "Removed. It stays in the safe's recycle bin.\n",
        Command::Add(_) | Command::Status { .. } | Command::List { .. } => "",
    };
    text.to_owned()
}

/// The reference alone, so that a script or a person can paste it.
pub fn stored(reference: &Reference, new: bool, json: bool, code_only: bool) -> String {
    if json {
        return line(&json!({
            "id": reference.id(),
            "reference": reference.to_string(),
            "code": reference.short(),
            "new": new,
        }));
    }
    let text = if code_only {
        reference.short()
    } else {
        reference.to_string()
    };
    text + "\n"
}

pub fn status(status: Option<&WireStatus>, json: bool, paths: &Paths) -> String {
    let exists = paths.safe.symlink_metadata().is_ok();
    if json {
        return line(&json!({
            "safe": paths.safe.display().to_string(),
            "exists": exists,
            "kept_in": ring::folder_of(&paths.safe),
            "running": status.is_some(),
            "status": status,
        }));
    }
    if !exists {
        return "No safe yet. azukari init creates it.\n".to_owned();
    }
    let Some(status) = status.filter(|status| status.open) else {
        return "Closed. It opens when a key is needed, or with azukari open.\n".to_owned();
    };
    let secrets = match status.secrets {
        1 => "1 secret".to_owned(),
        count => format!("{count} secrets"),
    };
    let mut text = format!("{secrets}.\n\nOpen now:\n");
    // Writing to a String cannot fail, here and below.
    for place in &status.places {
        let _ = writeln!(
            text,
            "  {}  closes in {}",
            escape(&place.name),
            time(place.closes_in_s)
        );
    }
    if !status.approvals.is_empty() {
        text.push_str("\nApproved now:\n");
    }
    for one in &status.approvals {
        let _ = writeln!(
            text,
            "  {}  [azukari:{}]  {} left\n    {} in {}\n    {}",
            escape(&one.name),
            one.id,
            time(one.left_s),
            escape(&one.session),
            escape(&one.folder),
            escape(&one.command)
        );
    }
    text
}

/// The project here and the shared keys, or with `all` every place.
pub fn list(places: &[WirePlace], secrets: &[WireSecret], json: bool, all: bool) -> String {
    let shown: Vec<&WirePlace> = places
        .iter()
        .filter(|one| all || one.here || one.place.shared)
        .collect();
    let inside = |place: &Place| {
        let mut found: Vec<&WireSecret> = secrets
            .iter()
            .filter(|secret| secret.place == place.id)
            .collect();
        found.sort_by_key(|secret| secret.details.title().to_lowercase());
        found
    };
    if json {
        let secrets: Vec<Value> = shown
            .iter()
            .flat_map(|one| inside(&one.place))
            .map(as_json)
            .collect();
        return line(&json!({"places": shown, "secrets": secrets}));
    }
    let mut text = String::new();
    for one in &shown {
        let folders: Vec<String> = one
            .place
            .folders
            .iter()
            .map(|folder| escape(&folder.display().to_string()))
            .collect();
        let heading = format!("{}  {}", escape(&one.place.name), folders.join(", "));
        let _ = writeln!(text, "{}", heading.trim_end());
        let secrets = inside(&one.place);
        if secrets.is_empty() {
            text.push_str("  nothing yet\n");
        }
        for secret in secrets {
            text.push_str(&row(secret));
        }
        text.push('\n');
    }
    let hidden = places.len() - shown.len();
    if hidden > 0 {
        let _ = writeln!(text, "{hidden} more with azukari list --all");
    }
    text
}

fn row(secret: &WireSecret) -> String {
    let details = &secret.details;
    let mut about = vec![escape(details.title())];
    about.extend(
        [details.about()]
            .iter()
            .filter(|a| !a.is_empty())
            .map(|a| escape(a)),
    );
    if let Some(day) = details.expires {
        let word = if secret.expired { "expired" } else { "expires" };
        about.push(format!("{word} {day}"));
    }
    if details.policy != Policy::default() {
        about.push(format!("asked: {}", details.policy.word()));
    }
    let reference = Reference::new(secret.id.clone(), Some(&details.variable));
    format!("  {reference}\n    {}\n", about.join(" · "))
}

fn as_json(secret: &WireSecret) -> Value {
    let mut value = json!(secret);
    if let Some(fields) = value.as_object_mut() {
        let reference = Reference::new(secret.id.clone(), Some(&secret.details.variable));
        fields.insert("reference".into(), json!(reference.to_string()));
        fields.insert("code".into(), json!(reference.short()));
    }
    value
}

fn line(value: &Value) -> String {
    format!("{value}\n")
}

fn time(seconds: u64) -> String {
    let minutes = seconds.div_ceil(60);
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

#[cfg(test)]
#[path = "show_tests.rs"]
mod tests;
