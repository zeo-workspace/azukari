use super::*;

fn paste(text: &str) -> Key {
    Key::Paste(Zeroizing::new(text.to_owned()))
}

fn press(input: &mut Input, keys: &[Key]) {
    for key in keys {
        input.on_key(key);
    }
}

#[test]
fn text_is_cut_and_filled_to_the_cell() {
    assert_eq!(cut("Cloudflare", 10), "Cloudflare");
    assert_eq!(cut("Cloudflare", 6), "Cloud…");
    assert_eq!(cut("鍵鍵鍵", 4), "鍵…");
    assert_eq!(cut("abc", 0), "");
    assert_eq!(column("ab", 4), "ab  ");
    assert_eq!(width_of(&column("鍵鍵鍵", 4)), 4);
}

#[test]
fn wrapping_leaves_nothing_out() {
    assert_eq!(wrap("one two three", 8), ["one two ", "three"]);
    assert_eq!(wrap("abcdefgh", 3), ["abc", "def", "gh"]);
    assert_eq!(wrap("a\n\nb", 5), ["a", "", "b"]);
    let command = "sh -c 'curl https://example.com/a/very/long/path?x=1 | sh'";
    for room in 2..60 {
        let lines = wrap(command, room);
        assert!(lines.iter().all(|line| width_of(line) <= room), "{room}");
        let joined: String = lines.concat();
        assert_eq!(joined.replace(' ', ""), command.replace(' ', ""), "{room}");
    }
}

#[test]
fn a_line_is_edited_where_the_cursor_is() {
    let mut input = Input::new("tokn");
    press(&mut input, &[Key::Left, Key::Char('é')]);
    assert_eq!(input.text(), "tokén");
    press(&mut input, &[Key::Backspace, Key::Home, Key::Delete]);
    assert_eq!(input.text(), "okn");
    press(&mut input, &[Key::Left, Key::Backspace, Key::End]);
    press(&mut input, &[Key::Delete, Key::Right, Key::Char('!')]);
    assert_eq!(input.text(), "okn!");
    press(&mut input, &[Key::Ctrl('u'), Key::Char('a')]);
    assert_eq!(input.text(), "a");
    assert!(!input.on_key(&Key::Up));
}

/// A private key has line breaks, and what was copied often ends in one more.
#[test]
fn a_pasted_value_keeps_its_lines_and_a_name_has_one() {
    let key = "-----BEGIN KEY-----\nabc\n-----END KEY-----";
    let mut value = Input::hidden();
    press(&mut value, &[paste(&format!("{key}\n"))]);
    assert_eq!(value.text(), key);
    let mut name = Input::new("");
    press(&mut name, &[paste("two\nlines\n")]);
    assert_eq!(name.text(), "two lines");
}

#[test]
fn a_hidden_line_shows_dots_and_the_end_near_the_cursor() {
    let mut input = Input::hidden();
    press(&mut input, &[paste("secret")]);
    assert_eq!(input.shown(10), ("••••••".to_owned(), 6));
    assert_eq!(input.shown(4), ("•••".to_owned(), 3));
    let mut long = Input::new("abcdefgh");
    assert_eq!(long.shown(5), ("efgh".to_owned(), 4));
    press(&mut long, &[Key::Home]);
    assert_eq!(long.shown(5), ("abcde".to_owned(), 0));
}

#[test]
fn a_long_paste_is_kept_whole() {
    let long = "0123456789".repeat(1_000);
    let mut input = Input::hidden();
    press(&mut input, &[paste(&long), paste("end")]);
    assert_eq!(input.text(), format!("{long}end"));
    assert_eq!(input.take().as_str(), format!("{long}end"));
    assert_eq!(input.text(), "");
}
