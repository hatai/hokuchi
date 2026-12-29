//! Runs `cases/json_*.tsv`, which the Blood tests also run.

mod common;

use common::{columns, unescape, write_random_cases};
use raden::Json;

/// Describes a value as JSON without escapes, or tells where the error is.
fn describe(text: &[u8]) -> Vec<u8> {
    match Json::parse(text) {
        Ok(value) => describe_value(&value).into_bytes(),
        Err(error) => format!("error {}", error.offset()).into_bytes(),
    }
}

fn describe_value(value: &Json) -> String {
    match value {
        Json::Null => "null".into(),
        Json::Bool(value) => value.to_string(),
        Json::Number(number) => number.to_string(),
        Json::String(text) => format!("\"{text}\""),
        Json::Array(items) => {
            let items: Vec<_> = items.iter().map(describe_value).collect();
            format!("[{}]", items.join(","))
        }
        Json::Object(members) => {
            let members = members.iter();
            let members: Vec<_> = members
                .map(|(name, value)| format!("\"{name}\":{}", describe_value(value)))
                .collect();
            format!("{{{}}}", members.join(","))
        }
    }
}

/// Each line has a text, and its value or the offset of the error.
#[test]
fn shared_json_value_cases() {
    for line in include_str!("../cases/json_values.tsv").lines() {
        let [text, expected] = columns(line).map(unescape);
        let found = describe(&text);
        assert_eq!(
            found,
            expected,
            "{line}: {}",
            String::from_utf8_lossy(&found)
        );
    }
}

/// Each line has a value, then the value as an `i64`, as a `u64`, and the bits of the `f64`.
#[test]
fn shared_json_number_cases() {
    for line in include_str!("../cases/json_numbers.tsv").lines() {
        let [text, signed, unsigned, float] = columns(line);
        let value = Json::parse(text).expect("valid JSON");
        let or_dash = |text: Option<String>| text.unwrap_or("-".into());
        let found = [
            or_dash(value.as_i64().map(|value| value.to_string())),
            or_dash(value.as_u64().map(|value| value.to_string())),
            or_dash(
                value
                    .as_f64()
                    .map(|value| format!("{:016x}", value.to_bits())),
            ),
        ];
        assert_eq!(found, [signed, unsigned, float], "{line}");
    }
}

#[test]
fn values_have_accessors_for_their_type() {
    let value = Json::parse(r#"{"a": 1, "b": true, "c": "x", "a": 2}"#).expect("valid JSON");
    let get = |name| value.get(name).expect("a value");
    assert_eq!(get("a").as_i64(), Some(2), "the last value counts");
    assert_eq!(get("b").as_bool(), Some(true));
    assert_eq!(get("c").as_str(), Some("x"));
    assert_eq!(value.get("d"), None);
    assert_eq!(get("a").get("a"), None);
    assert_eq!(get("a").as_bool(), None);
    assert_eq!(get("a").as_str(), None);
}

#[test]
fn errors_tell_what_is_missing_and_where() {
    let error = Json::parse("[1 2]").expect_err("a missing comma");
    assert_eq!(
        error.to_string(),
        "invalid JSON: expected `,` or `]` at byte 3"
    );
}

#[test]
#[ignore = "scripts/fuzz-editions.sh runs it"]
fn write_random_json_cases() {
    const PARTS: [&[u8]; 28] = [
        b"{",
        b"}",
        b"[",
        b"]",
        b",",
        b":",
        b"\"",
        b"\\",
        b" ",
        b"\n",
        b"\t",
        b"\0",
        b"\xff",
        b"\xc3\xa9",
        b"-",
        b".",
        b"0",
        b"9",
        b"e",
        b"E+",
        b"\\u",
        b"\\ud83d",
        b"\\ude00",
        b"null",
        b"true",
        b"false",
        b"\"a\":",
        b"{\"b\":[]}",
    ];
    let cases = include_str!("../cases/json_values.tsv").lines();
    let inputs = cases.map(|line| unescape(columns::<2>(line)[0])).collect();
    write_random_cases("json_values.tsv", inputs, &PARTS, describe);
}
