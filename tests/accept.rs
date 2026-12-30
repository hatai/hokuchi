//! Runs `cases/accept.tsv` and `cases/vary.tsv`, which the Blood tests also run.

mod common;

use common::{Random, columns, escape, optional, random_inputs, unescape, write_lines};
use hokuchi::{Accept, Method, Request, Response, Status};

/// Reads the header with the name. Its values have a `|` between them, and `-` means none.
fn accept(name: &str, values: &str) -> Accept {
    let mut request = Request::new(Method::Get, "/").expect("a valid target");
    let other = request.headers.append("x-accept", "text/html, ja, gzip");
    other.expect("a valid header");
    for value in values.split('|').filter(|value| *value != "-") {
        let header = request.headers.append(name, unescape(value));
        header.expect("a valid header");
    }
    match name {
        "accept" => Accept::types(&request),
        "accept-language" => Accept::languages(&request),
        "accept-encoding" => Accept::encodings(&request),
        _ => panic!("unknown header {name:?}"),
    }
}

fn best(name: &str, values: &str, offers: &str) -> String {
    let offers = offers.split('|').filter(|offer| *offer != "-");
    let offers: Vec<_> = offers.map(text).collect();
    let offers: Vec<_> = offers.iter().map(String::as_str).collect();
    let best = accept(name, values).best(&offers);
    best.map_or("-".to_owned(), |best| escape(best.as_bytes()))
}

fn text(escaped: &str) -> String {
    String::from_utf8(unescape(escaped)).expect("UTF-8")
}

/// Each line has the name of a header, its values with a `|` between them, offers with a `|` between
/// them, and the best offer. `-` means none.
#[test]
fn shared_accept_cases() {
    for line in include_str!("../cases/accept.tsv").lines() {
        let [name, values, offers, expected] = columns(line);
        assert_eq!(best(name, values, offers), expected, "{line}");
    }
}

/// Each line has the name of a header, the values of `Vary` with a `|` between them, and the values after
/// the change. `-` means none.
#[test]
fn shared_vary_cases() {
    for line in include_str!("../cases/vary.tsv").lines() {
        let [name, before, expected] = columns(line);
        let mut response = Response::new(Status::OK);
        for value in before.split('|').filter(|value| *value != "-") {
            let header = response.headers.append("vary", unescape(value));
            header.expect("a valid header");
        }
        let other = response.headers.append("x-vary", "*");
        other.expect("a valid header");
        accept(name, "-").vary(&mut response);
        let found: Vec<_> = response
            .headers
            .get_all("vary")
            .map(<[u8]>::to_vec)
            .collect();
        let expected: Vec<_> = expected.split('|').map(unescape).collect();
        assert_eq!(found, expected, "{line}");
    }
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "scripts/fuzz-editions.mjs runs it"]
fn write_random_accept_cases() {
    const PARTS: [&[u8]; 24] = [
        b",",
        b";",
        b";q=0.5",
        b";q=0",
        b";q=1.000",
        b"q=",
        b"=",
        b".",
        b"0",
        b"1",
        b"\"",
        b"\\",
        b" ",
        b"\t",
        b"*",
        b"*/*",
        b"/",
        b"-",
        b"en",
        b"text/html",
        b"level=1",
        b"gzip",
        b"\x80",
        b"\xc3\xa9",
    ];
    const OFFERS: [(&str, &str); 6] = [
        ("accept", "text/html|application/json"),
        ("accept", "text/plain|text/html;level=1|text/html"),
        ("accept-language", "ja|en"),
        ("accept-language", "en-GB|en-US|zh-Hant-TW"),
        ("accept-encoding", "br|gzip|identity"),
        ("accept-encoding", "gzip"),
    ];
    let lines = include_str!("../cases/accept.tsv")
        .lines()
        .map(columns::<4>);
    let lines: Vec<_> = lines.collect();
    let [types, languages, encodings] =
        ["accept", "accept-language", "accept-encoding"].map(|name| {
            let lines = lines.iter().filter(|line| line[0] == name);
            lines.map(|line| unescape(line[1])).collect::<Vec<_>>()
        });
    let mut random = Random::from_env();
    let mut text = String::new();
    for (inputs, kind) in [(types, 0), (languages, 2), (encodings, 4)] {
        for values in random_inputs(&inputs, &PARTS) {
            let mut headers = hokuchi::Headers::new();
            let mut values = values.split(|byte| *byte == b'|');
            if !values.all(|value| headers.append("a", value).is_ok()) {
                continue;
            }
            let values: Vec<_> = headers
                .get_all("a")
                .map(|value| optional(Some(value)))
                .collect();
            let values = values.join("|");
            let (name, offers) = OFFERS[kind + random.below(2)];
            text += &format!(
                "{name}\t{values}\t{offers}\t{}\n",
                best(name, &values, offers)
            );
        }
    }
    write_lines("accept.tsv", &text);
}
