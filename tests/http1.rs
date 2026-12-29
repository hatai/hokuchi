//! Runs `cases/http1_requests.tsv` and `cases/http1_responses.tsv`, which the Blood tests also run.

mod common;

use common::{columns, escape, unescape};
use raden::{InvalidMessage, Limits, Message, RequestParser, Response, Status};

fn new_parser() -> RequestParser {
    let mut limits = Limits::default();
    limits.request_line = 40;
    limits.headers = 120;
    limits.body = 20;
    RequestParser::new(limits)
}

/// Parses pieces of the input, and describes every request and what follows them.
fn describe<'a>(pieces: impl IntoIterator<Item = &'a [u8]>) -> Vec<u8> {
    let mut parser = new_parser();
    let mut parts = Vec::new();
    for piece in pieces {
        parser.push(piece);
        loop {
            match parser.parse() {
                Ok(Some(message)) => parts.push(describe_message(&message)),
                Ok(None) => break,
                Err(error) => {
                    assert_eq!(parser.parse(), Err(error));
                    assert!(!parser.is_idle());
                    parts.push(error.status().code().to_string().into_bytes());
                    return parts.join(&b" | "[..]);
                }
            }
        }
    }
    let end = if parser.is_idle() { "idle" } else { "wait" };
    parts.push(end.into());
    parts.join(&b" | "[..])
}

fn describe_message(message: &Message) -> Vec<u8> {
    let or_dash = |bytes: Vec<u8>| {
        if bytes.is_empty() {
            b"-".to_vec()
        } else {
            bytes
        }
    };
    let request = &message.request;
    let query = request.query_string().map(|query| format!("?{query}"));
    let target = format!("{}{}", request.path(), query.unwrap_or_default());
    let headers = request.headers.iter();
    let headers: Vec<_> = headers
        .map(|(name, value)| [name.as_bytes(), value].join(&b'='))
        .collect();
    let parts = [
        request.method.as_str().into(),
        target.into_bytes(),
        or_dash(headers.join(&b';')),
        or_dash(request.body.clone()),
        if message.keep_alive { "open" } else { "close" }.into(),
    ];
    parts.join(&b' ')
}

/// Each line has the bytes of a connection, then each request, and `idle`, `wait` or the status of
/// the error. The limits are 40 bytes for the request line, 120 for the headers and 20 for the body.
#[test]
fn shared_http1_request_cases() {
    for line in include_str!("../cases/http1_requests.tsv").lines() {
        let [input, expected] = columns(line);
        let (input, expected) = (unescape(input), unescape(expected));
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        assert_eq!(text(&describe([&input[..]])), text(&expected), "{line}");
        assert_eq!(
            text(&describe(input.chunks(1))),
            text(&expected),
            "in bytes: {line}"
        );
        for at in 0..input.len() {
            let (first, second) = input.split_at(at);
            assert_eq!(
                text(&describe([first, second])),
                text(&expected),
                "at {at}: {line}"
            );
        }
    }
}

/// Each line has the method and the connection, the status, the headers, the body, the bytes, and
/// the connection after the response.
#[test]
fn shared_http1_response_cases() {
    for line in include_str!("../cases/http1_responses.tsv").lines() {
        let [request, status, headers, body, expected, connection] = columns(line);
        let (method, keep_alive) = request.split_once(' ').expect("a method and a connection");
        let status = Status::new(status.parse().expect("a number")).expect("a status");
        let mut response = Response::new(status);
        for header in headers.split(';').filter(|header| *header != "-") {
            let (name, value) = header.split_once(": ").expect("a name and a value");
            response
                .headers
                .append(name, value)
                .expect("a valid header");
        }
        if body != "-" {
            response.body = body.into();
        }
        let mut out = b"before".to_vec();
        let method = method.parse().expect("a method");
        let is_open = response.encode(method, keep_alive == "open", &mut out);
        let expected = [b"before".to_vec(), unescape(expected)].concat();
        assert_eq!(
            String::from_utf8_lossy(&out),
            String::from_utf8_lossy(&expected),
            "{line}"
        );
        assert_eq!(is_open, connection == "open", "{line}");
    }
}

#[test]
fn a_client_can_wait_for_the_status_100() {
    let waits = |version: &str, length: &str, expect: &str| {
        let mut parser = new_parser();
        let head = format!(
            "POST / {version}\r\nHost: a\r\nContent-Length: {length}\r\nExpect: {expect}\r\n\r\n"
        );
        parser.push(head.as_bytes());
        let is_whole = parser.parse().expect("a valid message").is_some();
        let waits = parser.take_continue();
        assert!(!parser.take_continue());
        parser.push(b"hi");
        assert!(is_whole || parser.parse().expect("a valid message").is_some());
        assert!(!parser.take_continue());
        waits
    };
    assert!(waits("HTTP/1.1", "2", "100-Continue"));
    assert!(!waits("HTTP/1.1", "0", "100-continue"));
    assert!(!waits("HTTP/1.0", "2", "100-continue"));
    assert!(!waits("HTTP/1.1", "2", "x"));

    let mut parser = new_parser();
    parser
        .push(b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nExpect: 100-continue\r\n\r\nx");
    assert!(parser.parse().expect("a valid message").is_some());
    assert!(!parser.take_continue());
}

#[test]
fn the_default_limits_fit_a_browser() {
    let limits = Limits::default();
    assert_eq!(
        (limits.request_line, limits.headers, limits.body),
        (8192, 32768, 2097152)
    );
}

#[test]
fn errors_explain_the_message() {
    for (error, text) in [
        (InvalidMessage::Syntax, "ambiguous"),
        (InvalidMessage::Version, "version"),
        (InvalidMessage::Method, "method"),
        (InvalidMessage::Coding, "coding"),
        (InvalidMessage::RequestLineTooLong, "request line"),
        (InvalidMessage::HeadersTooLarge, "headers"),
        (InvalidMessage::BodyTooLarge, "body"),
    ] {
        assert!(error.to_string().contains(text), "{error}");
    }
}

/// Writes random requests with the answer of the Rust edition to the file `FUZZ_CASES`, in the form
/// of the shared cases. `scripts/fuzz-editions.sh` then gives them to the Blood edition.
#[test]
#[ignore = "scripts/fuzz-editions.sh runs it"]
fn write_random_request_cases() {
    const COUNT: usize = 20_000;
    const PARTS: [&[u8]; 28] = [
        b"\r",
        b"\n",
        b"\r\n",
        b"\r\n\r\n",
        b" ",
        b"\t",
        b"\0",
        b"\xff",
        b"\xc3\xa9",
        b":",
        b",",
        b";",
        b"/",
        b"//",
        b"?",
        b"[",
        b"]",
        b"0",
        b"9",
        b"f",
        b"close",
        b"chunked",
        b"HTTP/1.0",
        b"http://b",
        b"CONNECT ",
        b"Host: b\r\n",
        b"Content-Length: 1\r\n",
        b"Transfer-Encoding: chunked\r\n",
    ];
    let path = std::env::var("FUZZ_CASES").expect("the path of the file to write");
    let seed = std::env::var("FUZZ_SEED").map_or(1, |seed| seed.parse().expect("a number"));
    let mut state = 0x9e37_79b9_7f4a_7c15u64.wrapping_mul(seed) | 1;
    // xorshift64 (Marsaglia, 2003)
    let mut random = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let cases = include_str!("../cases/http1_requests.tsv").lines();
    let inputs: Vec<_> = cases.map(|line| unescape(columns::<2>(line)[0])).collect();

    let mut out = String::new();
    for _ in 0..COUNT {
        let mut input = inputs[random(inputs.len())].clone();
        for _ in 0..=random(2) {
            let start = random(input.len() + 1);
            let end = start + random((input.len() - start).min(12) + 1);
            let part = match random(4) {
                0 => Vec::new(),
                1 => input[start..end].repeat(2),
                2 => inputs[random(inputs.len())].clone(),
                _ => PARTS[random(PARTS.len())].to_vec(),
            };
            input.splice(start..end, part);
        }
        let expected = describe([&input[..]]);
        assert_eq!(describe(input.chunks(1)), expected, "{}", escape(&input));
        out += &format!("{}\t{}\n", escape(&input), escape(&expected));
    }
    std::fs::write(path, out).expect("the file is written");
}
