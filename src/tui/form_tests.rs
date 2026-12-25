use super::*;
use crate::test_util::id;

fn places() -> Vec<(String, Option<Home>)> {
    vec![
        ("work".to_owned(), Some(Home::Around("/work".into()))),
        ("shared".to_owned(), Some(Home::Shared)),
    ]
}

fn typing(form: &mut Form, text: &str) {
    form.on_key(&Key::Paste(Zeroizing::new(text.to_owned())));
}

fn sent(outcome: Outcome) -> Call {
    match outcome {
        Outcome::Send(call) => *call,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_new_secret_is_sent_as_it_was_typed() {
    let mut form = Form::add(places());
    for text in ["CF_TOKEN", "value-0001", "Cloudflare", "cloudflare"] {
        typing(&mut form, text);
        form.on_key(&Key::Tab);
    }
    assert_eq!(form.field(), Field::Site);
    form.on_key(&Key::Down);
    typing(&mut form, "for the site");
    form.on_key(&Key::Down);
    typing(&mut form, "api.cloudflare.com, cloudflare.com");
    form.on_key(&Key::Down);
    typing(&mut form, "2027-01-31");
    form.on_key(&Key::Down);
    assert_eq!(form.field(), Field::Policy);
    form.on_key(&Key::Right);
    form.on_key(&Key::Right);
    form.on_key(&Key::Down);
    form.on_key(&Key::Right);
    // Enter saves on the last row only.
    let Call::Add { mut secrets } = sent(form.on_key(&Key::Enter)) else {
        panic!("not an addition");
    };
    let new = secrets.pop().unwrap();
    assert_eq!(new.home, Home::Shared);
    assert_eq!(new.value.unwrap().as_str(), "value-0001");
    let details = new.details;
    assert_eq!(details.variable, "CF_TOKEN");
    assert_eq!(details.title(), "Cloudflare");
    assert_eq!(details.hosts, ["api.cloudflare.com", "cloudflare.com"]);
    assert_eq!(details.expires, Day::parse("2027-01-31"));
    assert_eq!(details.policy, Policy::Each);
}

#[test]
fn what_is_wrong_is_said_and_nothing_is_lost() {
    let mut form = Form::add(places());
    typing(&mut form, "CF_TOKEN");
    assert!(matches!(form.on_key(&Key::Ctrl('s')), Outcome::Stay));
    assert_eq!(form.error.as_deref(), Some("the value is empty"));
    form.at = 7;
    assert_eq!(form.field(), Field::Expires);
    typing(&mut form, "tomorrow");
    assert!(matches!(form.on_key(&Key::Ctrl('s')), Outcome::Stay));
    assert!(form.error.as_deref().unwrap().contains("2027-01-31"));
    assert_eq!(form.text(Field::Variable), "CF_TOKEN");
    assert!(matches!(form.on_key(&Key::Escape), Outcome::Cancel));
}

#[test]
fn a_change_sends_only_what_changed() {
    let details = Details {
        name: "Cloudflare".to_owned(),
        note: "two\nlines".to_owned(),
        policy: Policy::Project,
        ..Details::for_variable("CF_TOKEN")
    };
    let mut places = places();
    places.insert(0, ("here".to_owned(), None));
    let mut form = Form::edit(id("k7m2q9x4"), &details, places);
    assert!(!form.inputs.iter().any(|(field, _)| *field == Field::Value));
    form.on_key(&Key::Tab);
    typing(&mut form, " API");
    let Call::Edit {
        changes,
        home,
        new_value,
        ..
    } = sent(form.on_key(&Key::Ctrl('s')))
    else {
        panic!("not a change");
    };
    let expected = Changes {
        name: Some("Cloudflare API".to_owned()),
        ..Changes::default()
    };
    // The note has its line break back, so it did not change.
    assert_eq!(changes, expected);
    assert!(home.is_none() && !new_value);
}

#[test]
fn the_rows_go_round() {
    let mut form = Form::add(places());
    form.on_key(&Key::Up);
    assert_eq!(form.field(), Field::Place);
    form.on_key(&Key::BackTab);
    assert_eq!(form.field(), Field::Policy);
    form.on_key(&Key::Left);
    assert_eq!(POLICIES[form.policy].0, Policy::EachPassword);
    // A letter on a row without text does nothing.
    form.on_key(&Key::Char('x'));
    form.on_key(&Key::Down);
    form.on_key(&Key::Down);
    assert_eq!(form.field(), Field::Variable);
}
