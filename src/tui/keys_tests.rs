use super::*;
use crate::test_util::Damage;

const NONE: [Key; 0] = [];

fn keys(bytes: &[u8]) -> Vec<Key> {
    Decoder::default().feed(bytes)
}

#[test]
fn each_key_is_named() {
    let cases: [(&[u8], Key); 16] = [
        (b"a", Key::Char('a')),
        ("ç".as_bytes(), Key::Char('ç')),
        (b"\r", Key::Enter),
        (b"\t", Key::Tab),
        (b"\x7f", Key::Backspace),
        (b"\x13", Key::Ctrl('s')),
        (b"\x1b[A", Key::Up),
        (b"\x1bOB", Key::Down),
        (b"\x1b[1;5C", Key::Right),
        (b"\x1b[D", Key::Left),
        (b"\x1b[Z", Key::BackTab),
        (b"\x1b[3~", Key::Delete),
        (b"\x1b[5~", Key::PageUp),
        (b"\x1b[6~", Key::PageDown),
        (b"\x1b[H", Key::Home),
        (b"\x1b[4~", Key::End),
    ];
    for (bytes, key) in cases {
        assert!(keys(bytes) == [key], "{bytes:?}");
    }
}

#[test]
fn a_key_in_two_parts_is_one_key() {
    let mut decoder = Decoder::default();
    assert_eq!(decoder.feed(b"\x1b"), NONE);
    assert!(decoder.is_waiting());
    assert_eq!(decoder.feed(b"[A"), [Key::Up]);
    assert!(!decoder.is_waiting());
    let (first, second) = "é".as_bytes().split_at(1);
    assert_eq!(decoder.feed(first), NONE);
    assert_eq!(decoder.feed(second), [Key::Char('é')]);
}

#[test]
fn a_lone_escape_is_the_key_once_nothing_follows() {
    let mut decoder = Decoder::default();
    assert_eq!(decoder.feed(b"\x1b"), NONE);
    assert_eq!(decoder.settle(), Some(Key::Escape));
    assert!(decoder.settle().is_none() && !decoder.is_waiting());
}

/// `Alt` and `y` is not `y`, and neither is what follows a key nobody knows.
#[test]
fn an_unknown_key_is_not_taken_for_its_last_letter() {
    assert_eq!(keys(b"\x1by"), NONE);
    assert_eq!(keys(b"\x1b[99~"), NONE);
    assert_eq!(keys(b"\x1b[24;80Rx"), [Key::Char('x')]);
}

#[test]
fn a_paste_is_one_key_whatever_is_in_it() {
    let mut decoder = Decoder::default();
    assert_eq!(decoder.feed(b"\x1b[200~one\ry"), NONE);
    // A long one takes its time.
    assert!(decoder.settle().is_none() && decoder.is_waiting());
    let pasted = decoder.feed(b"es\x1b[A\x1b[201~q");
    let text = Zeroizing::new("one\nyes\x1b[A".to_owned());
    assert_eq!(pasted, [Key::Paste(text), Key::Char('q')]);
}

#[test]
fn typed_letters_do_not_show_in_a_debug_line() {
    let text = Zeroizing::new("typed".to_owned());
    let shown = format!("{:?} {:?}", Key::Char('x'), Key::Paste(text));
    assert_eq!(shown, "Char Paste");
}

/// A pasted key arrives in pieces cut anywhere, and a program may print anything.
#[test]
fn keys_do_not_depend_on_where_the_bytes_were_cut() {
    let sample = "aç\x1b[A\x1b[1;5C\x1bOB\x1b[200~sk-ü\r\nx\x1b[201~\x1b[3~q\r\x13".as_bytes();
    let pieces: [&[u8]; 6] = [
        b"\x1b",
        b"\x1b[200~",
        b"\x1b[201~",
        b"\x1b[",
        b";",
        "😀".as_bytes(),
    ];
    let mut damage = Damage::new(0x7e21);
    for _ in 0..20_000 {
        let bytes = damage.spoil(sample, &pieces);
        let whole = keys(&bytes);
        let mut decoder = Decoder::default();
        let mut apart = Vec::new();
        let mut rest = bytes.as_slice();
        while !rest.is_empty() {
            let (now, later) = rest.split_at((1 + damage.below(6)).min(rest.len()));
            apart.extend(decoder.feed(now));
            rest = later;
        }
        assert!(apart == whole, "{:?}", String::from_utf8_lossy(&bytes));
        decoder.settle();
    }
}
