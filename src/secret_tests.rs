use super::*;

fn details() -> Details {
    Details {
        name: "Pages deploy".into(),
        service: "cloudflare".into(),
        site: "example.com".into(),
        ..Details::for_variable("CLOUDFLARE_API_TOKEN")
    }
}

#[test]
fn a_secret_is_called_by_its_name_or_its_variable() {
    assert_eq!(details().title(), "Pages deploy");
    assert_eq!(details().about(), "cloudflare · example.com");
    let bare = Details::for_variable("KEY");
    assert_eq!((bare.title(), bare.about().as_str()), ("KEY", ""));
}

#[test]
fn fields_that_cannot_be_kept_or_shown_are_refused_without_quoting_them() {
    assert_eq!(details().check(), Ok(()));
    let bad: [fn(&mut Details); 10] = [
        |d| d.variable = "1KEY".into(),
        |d| d.variable = String::new(),
        |d| d.name = "two\nlines".into(),
        |d| d.name = "\u{1b}[31mred".into(),
        |d| d.site = " example.com".into(),
        |d| d.service = "AutoOpen".into(),
        |d| d.service = "AZUKARI".into(),
        |d| d.note = "bell \u{7}".into(),
        |d| d.hosts = vec!["https://example.com/x".into()],
        |d| d.name = "ghp_pasted".repeat(40),
    ];
    for (index, change) in bad.iter().enumerate() {
        let mut one = details();
        change(&mut one);
        let said = one.check().unwrap_err();
        assert!(
            !said.contains("ghp_") && !said.contains("1KEY"),
            "{index}: {said}"
        );
    }
    let mut note = details();
    note.note = "two\nlines, ção".into();
    assert_eq!(note.check(), Ok(()));
}

#[test]
fn a_day_has_one_spelling_and_lasts_until_its_end() {
    let day = Day::parse("2027-01-31").unwrap();
    assert_eq!(day.to_string(), "2027-01-31");
    assert_eq!(Day::of(day.end()), day);
    for text in ["2027-1-31", "2027-02-30", "31/01/2027", "", "never"] {
        assert_eq!(Day::parse(text), None, "{text}");
    }
    let mut one = details();
    assert!(!one.has_expired(day.end()));
    one.expires = Some(day);
    assert!(!one.has_expired(day.end()));
    assert!(one.has_expired(Day::parse("2027-02-01").unwrap().end()));
}

#[test]
fn changes_touch_only_what_they_name() {
    let changes: Changes =
        serde_json::from_str(r#"{"site":"example.org","expires":null,"policy":"each+password"}"#)
            .unwrap();
    let mut old = details();
    old.expires = Day::parse("2027-01-31");
    let mut new = old.clone();
    changes.apply(&mut new);
    let found = differences(&old, &new);
    let found: Vec<_> = found
        .iter()
        .map(|one| (one.field, one.old.as_str(), one.new.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            (Field::Policy, "session", "each+password"),
            (Field::Expires, "2027-01-31", ""),
            (Field::Site, "example.com", "example.org"),
        ]
    );
    assert_eq!(new.name, old.name);
    // No `expires` leaves the date alone.
    let nothing: Changes = serde_json::from_str("{}").unwrap();
    assert!(nothing.is_empty());
    nothing.apply(&mut new);
    assert_eq!(new.expires, None);
    assert!(serde_json::from_str::<Changes>(r#"{"value":"x"}"#).is_err());
}

#[test]
fn hosts_are_a_list_in_lower_case() {
    assert_eq!(
        hosts(" API.example.com, b.example.com\n"),
        ["api.example.com", "b.example.com"]
    );
    assert_eq!(hosts(" , "), Vec::<String>::new());
}

#[test]
fn policies_are_in_order_and_have_words() {
    let all = [
        Policy::Project,
        Policy::Session,
        Policy::Each,
        Policy::EachPassword,
    ];
    assert!(all.is_sorted());
    for policy in all {
        assert_eq!(Policy::parse(policy.word()), Some(policy));
        assert_eq!(
            serde_json::to_string(&policy).unwrap(),
            format!("\"{}\"", policy.word())
        );
    }
}
