//! Runs `cases/websocket_reads.tsv` and `cases/websocket_writes.tsv`, which the Blood tests also run.

mod common;

use common::{columns, escape, random_inputs, unescape, write_cases};
use hokuchi::{
    InvalidWebSocket, WebSocketClose, WebSocketEvent, WebSocketMessage, WebSocketReader,
};

fn describe_event(event: &WebSocketEvent) -> Vec<u8> {
    let (name, payload) = match event {
        WebSocketEvent::Message(WebSocketMessage::Text(text)) => ("text:", text.as_bytes()),
        WebSocketEvent::Message(WebSocketMessage::Binary(bytes)) => ("binary:", &**bytes),
        WebSocketEvent::Ping(payload) => ("ping:", &**payload),
        WebSocketEvent::Pong(payload) => ("pong:", &**payload),
        WebSocketEvent::Close(None) => ("close", &b""[..]),
        WebSocketEvent::Close(Some(WebSocketClose { code, reason })) => {
            return format!("<close:{code} {reason}>").into_bytes();
        }
    };
    [b"<", name.as_bytes(), payload, b">"].concat()
}

/// Reads messages of at most 200 bytes from input that arrives in pieces of this size.
fn read_all(input: &[u8], size: usize) -> Vec<u8> {
    let mut reader = WebSocketReader::new(200);
    let mut found = Vec::new();
    for mut piece in input.chunks(size) {
        loop {
            match reader.read(&mut piece) {
                Ok(Some(event)) => found.extend(describe_event(&event)),
                Ok(None) => break,
                Err(error) => {
                    assert_eq!(reader.read(&mut &b"\x81\x80"[..]), Err(error));
                    found.extend(format!("InvalidWebSocket::{error:?}").into_bytes());
                    return found;
                }
            }
        }
        assert!(piece.is_empty());
    }
    found
}

/// Each line has the bytes of a client, and the events in them, up to an error.
const READS: &str = include_str!("../cases/websocket_reads.tsv");

#[test]
fn shared_websocket_read_cases() {
    for line in READS.lines() {
        let [input, expected] = columns(line);
        let input = unescape(input);
        for size in [1, 2, 3, 7, 1000] {
            assert_eq!(escape(&read_all(&input, size)), expected, "{size}: {line}");
        }
    }
}

fn event(text: &str) -> WebSocketEvent {
    let (name, payload) = text.split_once(':').unwrap_or((text, ""));
    let payload = unescape(payload);
    let text = |bytes| String::from_utf8(bytes).expect("UTF-8");
    match name {
        "text" => WebSocketEvent::Message(WebSocketMessage::Text(text(payload))),
        "binary" => WebSocketEvent::Message(WebSocketMessage::Binary(payload)),
        "ping" => WebSocketEvent::Ping(payload),
        "pong" => WebSocketEvent::Pong(payload),
        _ if payload.is_empty() => WebSocketEvent::Close(None),
        _ => {
            let payload = text(payload);
            let (code, reason) = payload.split_once(' ').expect("a code and a reason");
            WebSocketEvent::Close(Some(WebSocketClose {
                code: code.parse().expect("a number"),
                reason: reason.into(),
            }))
        }
    }
}

/// Each line has an event, and its frame or the error.
#[test]
fn shared_websocket_write_cases() {
    for line in include_str!("../cases/websocket_writes.tsv").lines() {
        let [text, expected] = columns(line);
        let frame = event(text).to_frame();
        let frame = frame.map(|frame| escape(&frame));
        let found = frame.unwrap_or_else(|error| format!("InvalidWebSocket::{error:?}"));
        assert_eq!(found, expected, "{line}");
    }
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_websocket_cases() {
    const PARTS: [&[u8]; 20] = [
        b"\x81\x81\0\0\0\0a",
        b"\x01\x81\0\0\0\0a",
        b"\0\x81\0\0\0\0a",
        b"\x80\x81\0\0\0\0a",
        b"\x80\x80\0\0\0\0",
        b"\x02\x80\0\0\0\0",
        b"\x89\x80\0\0\0\0",
        b"\x88\x82\0\0\0\0\x03\xe8",
        b"\x82",
        b"\x8a",
        b"\xfe\0",
        b"\xfe\0\x7e",
        b"\xff\0\0\0\0\0\0\0",
        b"\xff\0\0\0\0\0\x01\0\0",
        b"\x83",
        b"\0",
        b"\xc3",
        b"\xa9",
        b"\xf0\x9f",
        b"\x94\xa5",
    ];
    let inputs: Vec<_> = READS
        .lines()
        .map(|line| unescape(columns::<2>(line)[0]))
        .collect();
    let cases = random_inputs(&inputs, &PARTS).map(|input| {
        let answer = read_all(&input, 1000);
        assert_eq!(answer, read_all(&input, 1));
        [input, answer]
    });
    write_cases("websocket_reads.tsv", cases);
}

/// Masks a frame as a client does.
fn client_frame(mut frame: Vec<u8>, head: usize) -> Vec<u8> {
    let mask = [0x12, 0x34, 0x56, 0x78];
    frame[1] |= 0x80;
    for (byte, mask) in frame[head..].iter_mut().zip(mask.iter().cycle()) {
        *byte ^= mask;
    }
    frame.splice(head..head, mask);
    frame
}

#[test]
fn long_messages_have_a_long_length() {
    for (length, start) in [
        (0xffff, &b"\x82\x7e\xff\xff"[..]),
        (0x1_0000, b"\x82\x7f\0\0\0\0\0\x01\0\0"),
        (200_000, b"\x82\x7f\0\0\0\0\0\x03\x0d\x40"),
    ] {
        let bytes: Vec<u8> = (0..length).map(|i| (i % 251) as u8).collect();
        let message = WebSocketMessage::Binary(bytes);
        let frame = message.to_frame();
        assert!(frame.starts_with(start));
        assert_eq!(frame.len(), start.len() + length);

        let frame = client_frame(frame, start.len());
        let mut reader = WebSocketReader::new(length);
        let mut found = Vec::new();
        for mut piece in frame.chunks(4099) {
            found.extend(reader.read(&mut piece).expect("a valid frame"));
            assert!(piece.is_empty());
        }
        assert_eq!(found, [WebSocketEvent::Message(message)]);
        let mut reader = WebSocketReader::new(length - 1);
        assert_eq!(reader.read(&mut &frame[..]), Err(InvalidWebSocket::Size));
    }
}

#[test]
fn the_input_keeps_the_bytes_behind_an_event() {
    let mut reader = WebSocketReader::new(10);
    let mut input = &b"\x89\x80\0\0\0\0\x8a"[..];
    assert_eq!(
        reader.read(&mut input),
        Ok(Some(WebSocketEvent::Ping(Vec::new())))
    );
    assert_eq!(input, b"\x8a");
}

#[test]
fn each_error_has_a_close_code() {
    use InvalidWebSocket as E;
    for (error, code, text) in [
        (E::Protocol, 1002, "invalid WebSocket frame"),
        (E::Encoding, 1007, "WebSocket text is not UTF-8"),
        (E::Size, 1009, "WebSocket message too large"),
    ] {
        assert_eq!((error.close_code(), &*error.to_string()), (code, text));
    }
}
