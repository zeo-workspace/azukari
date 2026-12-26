use super::*;
use crate::test_util::{program, temp_dir};

fn talk(output: &str) -> Assuan<Vec<u8>, &[u8]> {
    Assuan {
        input: Vec::new(),
        output: output.as_bytes(),
    }
}

#[test]
fn a_password_is_unescaped_and_a_refusal_carries_its_code() {
    let mut good = talk("S PIN_REPEATED\nD 100%25 a%0Ab ção\nOK\n");
    let value = good.say("GETPIN").ok().flatten().unwrap();
    assert_eq!(value.as_str(), "100% a\nb ção");
    assert_eq!(good.input, b"GETPIN\n");

    let refused = talk("ERR 83886179 Operation cancelled <Pinentry>\n").answer();
    let Err(Talk::Refused(code)) = refused else {
        panic!("not refused");
    };
    assert_eq!(code & 0xffff, 99);
    assert!(matches!(talk("D half").answer(), Err(Talk::Broken(_))));
    assert!(talk("OK Pleased to meet you\n").answer().is_ok());
}

#[test]
fn text_for_pinentry_stays_on_its_line() {
    assert_eq!(escape("a%b\nGETPIN\r"), "a%25b%0AGETPIN%0D");
}

/// The security review of 0.3: any process could read a password through `/proc/<pid>/fd`.
#[test]
fn pinentry_talks_over_sockets_and_sees_no_folder_of_the_operator() {
    let pinentry = program(
        &temp_dir("pinentry"),
        "pinentry",
        r#"case "$HOME $(readlink /proc/$$/fd/0) $(readlink /proc/$$/fd/1)" in
"/nonexistent socket:"*" socket:"*) ;; *) exit 1 ;; esac
echo OK
while read -r line; do [ "$line" = GETPIN ] && echo "D typed"; echo OK; done
"#,
    );
    let typed = ask_password(&pinentry, &PasswordFor::Create).unwrap();
    assert_eq!(typed.unwrap().as_str(), "typed");
}
