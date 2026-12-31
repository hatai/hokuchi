//! Runs `cases/websocket_handshakes.tsv`, which the Blood tests also run.

mod common;

use common::{Random, columns, escape, headers, random_inputs, unescape, write_lines};
use hokuchi::{Error, Headers, Method, Request, websocket_handshake};

const CASES: &str = include_str!("../cases/websocket_handshakes.tsv");

fn answer(method: Method, headers: Headers, protocols: &str) -> (u16, Headers, Vec<u8>) {
    let mut request = Request::new(method, "/").expect("a valid target");
    request.headers = headers;
    let protocols: Vec<_> = protocols.split(',').filter(|name| *name != "-").collect();
    let response = websocket_handshake(&request, &protocols).unwrap_or_else(Error::into_response);
    (response.status.code(), response.headers, response.body)
}

/// Each line has the method and the headers of a request, the subprotocols of the app, and the status, the
/// headers and the body of the response. `-` means none.
#[test]
fn shared_websocket_handshake_cases() {
    for line in CASES.lines() {
        let [method, sent, protocols, status, expected, body] = columns(line);
        let method = method.parse().expect("a method");
        let (code, found, text) = answer(method, headers(sent), protocols);
        assert_eq!(code.to_string(), status, "{line}");
        assert_eq!(found, headers(expected), "{line}");
        assert_eq!(escape(&text), body, "{line}");
    }
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_websocket_handshake_cases() {
    const PARTS: [&[u8]; 10] = [
        b"upgrade",
        b"websocket",
        b"WebSocket",
        b", ",
        b",",
        b"\t",
        b"chat",
        b"b",
        b"=",
        b"\xff",
    ];
    let mut inputs = vec![];
    for line in CASES.lines() {
        let [_, sent, ..] = columns::<6>(line);
        let values = sent.split('|').filter_map(|header| header.split_once(": "));
        inputs.extend(values.map(|(_, value)| unescape(value)));
    }
    let mut random = Random::from_env();
    let mut text = String::new();
    for value in random_inputs(&inputs, &PARTS) {
        let valid = [
            ("connection", "upgrade"),
            ("upgrade", "websocket"),
            ("sec-websocket-version", "13"),
            ("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ=="),
            ("sec-websocket-protocol", "b"),
        ];
        let changed = random.below(valid.len());
        let mut sent = Headers::new();
        for (index, (name, usual)) in valid.into_iter().enumerate() {
            let value = if index == changed {
                &value
            } else {
                usual.as_bytes()
            };
            // The error is for a value that no header can have. The case then has no such header.
            let _ = sent.append(name, value);
        }
        // `|` is between the headers of a case.
        if value.contains(&b'|') {
            continue;
        }
        let protocols = random.pick(&["-", "chat", "a,b"]);
        let (status, found, body) = answer(Method::Get, sent.clone(), protocols);
        let [sent, found] = [sent, found].map(|headers| {
            let headers = headers.iter();
            let headers = headers.map(|(name, value)| format!("{name}: {}", escape(value)));
            headers.collect::<Vec<_>>().join("|")
        });
        let body = escape(&body);
        text += &format!("GET\t{sent}\t{protocols}\t{status}\t{found}\t{body}\n");
    }
    write_lines("websocket_handshakes.tsv", &text);
}

#[test]
fn the_error_of_a_refused_handshake_has_the_status() {
    let request = Request::new(Method::Get, "/").expect("a valid target");
    let error = websocket_handshake(&request, &[]).expect_err("no WebSocket");
    assert_eq!(error.status().map(|status| status.code()), Some(426));
    assert_eq!(error.to_string(), "this address needs a WebSocket");
}
