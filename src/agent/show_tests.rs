use super::*;
use crate::agent::wire::{WireApproval, WireOpen};
use crate::secret::{Day, Details};
use crate::test_util::{id, reference};

fn paths(safe: &str) -> Paths {
    Paths {
        safe: safe.into(),
        socket: "/s".into(),
        log: "/l".into(),
    }
}

#[test]
fn minutes_round_up_and_carry_into_the_hour() {
    for (seconds, text) in [
        (0, "0 min"),
        (1, "1 min"),
        (3_541, "1 h 0 min"),
        (3_600, "1 h 0 min"),
        (3_601, "1 h 1 min"),
        (8 * 3600 - 5, "8 h 0 min"),
    ] {
        assert_eq!(time(seconds), text, "{seconds}");
    }
}

#[test]
fn status_shows_what_is_open_and_what_can_be_released_without_asking() {
    let open = WireStatus {
        open: true,
        secrets: 4,
        places: vec![WireOpen {
            name: "site".into(),
            closes_in_s: 3_700,
        }],
        approvals: vec![WireApproval {
            id: id("k7m2q9x4"),
            name: "DNS".into(),
            session: "zeo\u{1b}".into(),
            folder: "/work".into(),
            command: "npx server".into(),
            left_s: 59,
        }],
    };
    let here = paths("/");
    assert_eq!(
        status(Some(&open), false, &here),
        "4 secrets.\n\nOpen now:\n  site  closes in 1 h 2 min\n\nApproved now:\n  DNS  \
         [azukari:k7m2q9x4]  1 min left\n    zeo\\u{1b} in /work\n    npx server\n"
    );
    assert!(status(None, false, &here).starts_with("Closed."));
    let nowhere = paths("/no/such/file");
    assert!(status(None, false, &nowhere).starts_with("No safe yet."));
    assert!(status(None, true, &nowhere).contains("\"exists\":false"));
    let json: Value = serde_json::from_str(&status(None, true, &nowhere)).unwrap();
    assert_eq!(json["kept_in"], "/no/such/compartments");
}

#[test]
fn a_stored_secret_is_printed_as_something_to_paste() {
    let one = reference("[azukari:DNS_TOKEN:k7m2q9x4]");
    assert_eq!(
        stored(&one, true, false, false),
        "[azukari:DNS_TOKEN:k7m2q9x4]\n"
    );
    assert_eq!(stored(&one, true, false, true), "[azukari:k7m2q9x4]\n");
    let json: Value = serde_json::from_str(&stored(&one, false, true, false)).unwrap();
    assert_eq!(json["reference"], "[azukari:DNS_TOKEN:k7m2q9x4]");
    assert_eq!(json["code"], "[azukari:k7m2q9x4]");
    assert_eq!(json["new"], false);
}

fn listing() -> (Vec<WirePlace>, Vec<WireSecret>) {
    let place = |name: &str, code: &str, here| WirePlace {
        place: Place {
            id: id(code),
            name: name.into(),
            shared: name == "shared",
            folders: if name == "shared" {
                Vec::new()
            } else {
                vec![format!("/w/{name}").into()]
            },
        },
        open: here,
        here,
    };
    let secret = |code: &str, place: &str, details| WireSecret {
        id: id(code),
        place: id(place),
        details,
        expired: false,
        value_since_s: Some(1_798_184_949),
    };
    let dns = Details {
        name: "DNS of example.com".into(),
        service: "cloudflare".into(),
        expires: Day::parse("2027-01-31"),
        policy: Policy::Each,
        ..Details::for_variable("CF_TOKEN")
    };
    (
        vec![
            place("shared", "shared00", false),
            place("site", "s1te0000", true),
            place("other", "0ther000", false),
        ],
        vec![
            secret("k7m2q9x4", "s1te0000", dns),
            secret("k7m2q9x5", "0ther000", Details::for_variable("OTHER_KEY")),
        ],
    )
}

#[test]
fn the_list_shows_this_project_and_the_shared_keys() {
    let (places, mut secrets) = listing();
    assert_eq!(
        list(&places, &secrets, false, false),
        "shared\n  nothing yet\n\nsite  /w/site\n  [azukari:CF_TOKEN:k7m2q9x4]\n    DNS of \
         example.com · cloudflare · expires 2027-01-31 · asked: each\n\n1 more with azukari \
         list --all\n"
    );
    let all = list(&places, &secrets, false, true);
    assert!(all.contains("OTHER_KEY") && !all.contains("--all"), "{all}");
    let json: Value = serde_json::from_str(&list(&places, &secrets, true, false)).unwrap();
    assert_eq!(json["secrets"].as_array().unwrap().len(), 1);
    assert_eq!(json["secrets"][0]["code"], "[azukari:k7m2q9x4]");
    assert_eq!(json["secrets"][0]["expired"], false);
    assert_eq!(json["secrets"][0]["value_since_s"], 1_798_184_949);
    assert_eq!(json["places"][1]["here"], true);
    secrets[0].expired = true;
    let text = list(&places, &secrets, false, false);
    assert!(text.contains("· expired 2027-01-31 ·"), "{text}");
}
