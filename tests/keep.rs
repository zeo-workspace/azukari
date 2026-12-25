//! Storing, listing, changing and importing, with real processes and real safes.
#![cfg(feature = "test-support")]
#![allow(clippy::unwrap_used, clippy::disallowed_methods)]

mod common;

use common::home::{SHOW, TYPED, TestHome, VALUE, complained, said};

#[test]
fn a_secret_is_listed_by_what_the_operator_wrote_about_it() {
    let home = TestHome::with_key("list", &[]);
    let args = [
        "--name",
        "Pages deploy",
        "--service",
        "cloudflare",
        "--site",
        "example.com",
        "--expires",
        "2099-01-31",
        "--policy",
        "each",
        "CLOUDFLARE_API_TOKEN",
    ];
    let reference = home.add(&args, "fixture-other-value-0005");
    assert!(
        reference.starts_with("[azukari:CLOUDFLARE_API_TOKEN:"),
        "{reference}"
    );
    let list = said(&home.run(&["list"]));
    for part in [
        "work  ",
        &reference,
        "Pages deploy · cloudflare · example.com · expires 2099-01-31 · asked: each",
        &home.key,
    ] {
        assert!(list.contains(part), "{part} is not in {list}");
    }
    assert!(!list.contains("fixture-") && home.windows() == 0, "{list}");
    let json = said(&home.run(&["list", "--json"]));
    let json: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["secrets"].as_array().unwrap().len(), 2);
    let places = json["places"].as_array().unwrap();
    let here: Vec<_> = places.iter().filter(|one| one["here"] == true).collect();
    assert_eq!((here.len(), &here[0]["name"]), (1, &"work".into()));
}

#[test]
fn another_project_is_another_safe_with_its_own_password_prompt() {
    let home = TestHome::with_key("projects", &[TYPED, TYPED, "release 0 session"]);
    let safes = || {
        std::fs::read_dir(home.dir.join(".local/share/azukari/compartments"))
            .unwrap()
            .count()
    };
    let before = safes();
    let other = home.dir.join("other").display().to_string();
    let reference = home.add(&["--project", &other, "OTHER"], "fixture-other-value-0005");
    assert_eq!(safes(), before + 1);
    // In the folder of the first project the second one is not shown, only counted.
    let list = said(&home.run(&["list"]));
    assert!(
        !list.contains(&reference) && list.contains("1 more"),
        "{list}"
    );
    assert!(said(&home.run(&["list", "--all"])).contains(&reference));

    // From the first project, a key of the second is one to look twice at.
    assert!(home.run(&["lock"]).status.success());
    let out = home
        .command(&["--env", "KEY", "--", "sh", "-c", SHOW])
        .env("KEY", &reference)
        .output()
        .unwrap();
    assert_eq!(said(&out), "", "{}", complained(&out));
    assert!(home.asked().contains("this command runs in another folder"));
}

#[test]
fn a_change_and_a_removal_wait_for_a_yes() {
    let home = TestHome::with_key("change", &["no", "yes", "yes", "release 0 session"]);
    let edit = ["edit", "--name", "Figma", &home.key];
    let refused = home.run(&edit);
    assert_eq!(refused.status.code(), Some(2));
    assert!(complained(&refused).contains("cancelled"));
    assert!(!said(&home.run(&["list"])).contains("Figma"));
    assert!(home.run(&edit).status.success());
    assert!(said(&home.run(&["list"])).contains("Figma"));

    assert!(home.run(&["rm", &home.key]).status.success());
    let out = home.exec(SHOW);
    assert!(
        complained(&out).contains("not_found"),
        "{}",
        complained(&out)
    );
    assert_eq!((home.asked_for("Change"), home.windows()), (3, 0));
}

#[test]
fn import_moves_keys_into_the_safe_without_a_window() {
    let home = TestHome::with_key("import", &[]);
    let file = home.work().join("secrets");
    std::fs::write(&file, "GITHUB_TOKEN=fixture-import-value-0004\nOTHER=1\n").unwrap();
    let passwords = home.asked().lines().count();
    let out = home.run(&["import", "--apply", "secrets"]);
    assert!(out.status.success(), "{}", complained(&out));
    let now = std::fs::read_to_string(&file).unwrap();
    assert!(
        now.contains("[azukari:GITHUB_TOKEN:") && now.ends_with("\nOTHER=1\n"),
        "{now}"
    );
    assert_eq!(home.asked().lines().count(), passwords);
    let status = said(&home.run(&["status"]));
    assert!(status.starts_with("2 secrets."), "{status}");
    // The file now passes its own check.
    let check = home.run(&["check", "secrets"]);
    assert!(check.status.success(), "{}", said(&check));
}

#[test]
fn a_value_goes_into_a_pipe_after_a_yes() {
    let home = TestHome::with_key("get", &["release 0 once"]);
    let out = home.run(&["get", &home.key]);
    assert_eq!(out.stdout, VALUE.as_bytes(), "{}", complained(&out));
    assert_eq!(home.windows(), 1);
}
