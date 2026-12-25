use super::*;

fn pair() -> (UnixStream, UnixStream) {
    let (one, other) = UnixStream::pair().unwrap();
    rustix::net::sockopt::set_socket_passcred(&one, true).unwrap();
    (one, other)
}

#[test]
fn several_messages_at_once_are_read_one_by_one() {
    let (agent, mut client) = pair();
    let long = "x".repeat(3 * CHUNK);
    client
        .write_all(format!("one\ntwo\n{long}\nfour").as_bytes())
        .unwrap();
    let mut lines = Lines::new(&agent);
    for expected in ["one", "two", &long] {
        let (line, from) = lines.receive().unwrap();
        assert_eq!(line.as_slice(), expected.as_bytes());
        assert_eq!(u32::try_from(from).unwrap(), std::process::id());
    }
    drop(client);
    let cut = lines.receive().unwrap_err();
    assert_eq!(cut.kind(), ErrorKind::UnexpectedEof);
}

#[test]
fn an_answer_is_one_line() {
    let (agent, mut client) = pair();
    client.write_all(b"one\ntwo\n").unwrap();
    assert!(receive(&agent).is_err());
}

#[test]
fn a_message_without_end_is_not_kept_forever() {
    let (agent, mut client) = pair();
    let writer = std::thread::spawn(move || {
        let _ = client.write_all(&vec![b'x'; MAX_LINE + CHUNK]);
    });
    assert_eq!(receive(&agent).unwrap_err().kind(), ErrorKind::InvalidData);
    drop(agent);
    writer.join().unwrap();
}

#[test]
fn a_handshake_word_is_new_each_time() {
    let ((seen, expected), (other, _)) = (handshake().unwrap(), handshake().unwrap());
    assert_eq!(go(&seen).unwrap(), expected);
    assert_ne!(seen, other);
    assert_eq!(go(b"{\"refused\":{}}"), None);
}
