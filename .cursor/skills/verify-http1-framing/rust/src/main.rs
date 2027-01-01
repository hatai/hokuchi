//! Feeds each generated connection to `RequestParser` and prints what it returns.
//!
//! Each line of standard input is `all HEX` or `bytes HEX`. `all` pushes the whole
//! connection at once. `bytes` pushes one byte at a time. The answer is one line:
//! `msg METHOD PATH BODYHEX KEEP` for each request, then `end idle`, `end wait`,
//! or `end err KIND`.

use hokuchi::{InvalidMessage, Limits, RequestParser};
use std::io::{self, BufRead, Write};

fn main() {
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    for line in stdin.lock().lines() {
        let line = line.expect("standard input");
        if line.is_empty() {
            continue;
        }
        let (mode, hex) = line.split_once(' ').expect("mode and hex");
        let bytes = decode_hex(hex);
        let answer = match mode {
            "all" => run(&bytes, false),
            "bytes" => run(&bytes, true),
            _ => panic!("unknown mode {mode}"),
        };
        writeln!(stdout, "{answer}").expect("standard output");
    }
}

fn run(bytes: &[u8], one_byte: bool) -> String {
    let mut parser = RequestParser::new(Limits::default());
    let mut parts = Vec::new();
    let pieces: Vec<&[u8]> = if one_byte {
        bytes.chunks(1).collect()
    } else {
        vec![bytes]
    };
    for piece in pieces {
        parser.push(piece);
        if let Some(end) = drain(&mut parser, &mut parts) {
            parts.push(end);
            return parts.join(" | ");
        }
    }
    parts.push(if parser.is_idle() {
        "end idle".into()
    } else {
        "end wait".into()
    });
    parts.join(" | ")
}

fn drain(parser: &mut RequestParser, parts: &mut Vec<String>) -> Option<String> {
    loop {
        match parser.parse() {
            Ok(Some(message)) => {
                let body = hex_of(&message.request.body);
                parts.push(format!(
                    "msg {} {} {} {}",
                    message.request.method.as_str(),
                    message.request.path(),
                    if body.is_empty() { "-" } else { &body },
                    u8::from(message.keep_alive),
                ));
            }
            Ok(None) => return None,
            Err(error) => return Some(format!("end err {}", kind(error))),
        }
    }
}

fn kind(error: InvalidMessage) -> &'static str {
    match error {
        InvalidMessage::Syntax => "Syntax",
        InvalidMessage::Version => "Version",
        InvalidMessage::Method => "Method",
        InvalidMessage::Coding => "Coding",
        InvalidMessage::RequestLineTooLong => "RequestLineTooLong",
        InvalidMessage::HeadersTooLarge => "HeadersTooLarge",
        InvalidMessage::BodyTooLarge => "BodyTooLarge",
        _ => "Other",
    }
}

fn decode_hex(hex: &str) -> Vec<u8> {
    assert!(hex.len() % 2 == 0, "odd hex");
    hex.as_bytes()
        .chunks(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).expect("hex");
            u8::from_str_radix(text, 16).expect("hex")
        })
        .collect()
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
