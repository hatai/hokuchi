//! Runs `cases/json_*.tsv`, which the Blood tests also run.

mod common;

use common::{RANDOM_CASES, Random, columns, random_inputs, unescape, write_cases};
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

/// Each line has a text, the same value without spaces, and the value with indentation.
#[test]
fn shared_json_encoding_cases() {
    for line in include_str!("../cases/json_encodings.tsv").lines() {
        let [text, compact, indented] = columns(line).map(unescape);
        let value = Json::parse(text).expect("valid JSON");
        let found = value.to_string();
        assert_eq!(found.as_bytes(), compact, "{line}: {found}");
        assert_eq!(Json::parse(&found), Ok(value.clone()), "{line}");
        let found = format!("{value:#}");
        assert_eq!(found.as_bytes(), indented, "{line}: {found}");
        assert_eq!(Json::parse(&found), Ok(value), "{line}");
    }
}

/// Each line has the bits of an `f64`, and its JSON.
#[test]
fn shared_json_float_cases() {
    for line in include_str!("../cases/json_floats.tsv").lines() {
        let [bits, expected] = columns(line);
        let bits = u64::from_str_radix(bits, 16).expect("hex digits");
        let value = Json::from(f64::from_bits(bits));
        assert_eq!(value.to_string(), expected, "{line}");
        let same = Json::parse(expected).expect("valid JSON");
        assert_eq!(same, value, "{line}");
        if let Some(same) = same.as_f64() {
            assert_eq!(same.to_bits(), bits, "{line}");
        }
    }
}

#[test]
fn rust_values_become_json() {
    for (value, text) in [
        (Json::from(true), "true"),
        (Json::from("a"), r#""a""#),
        (Json::from(String::from("a")), r#""a""#),
        (Json::from(-1), "-1"),
        (Json::from(i64::MIN), "-9223372036854775808"),
        (Json::from(7u32), "7"),
        (Json::from(u64::MAX), "18446744073709551615"),
        (Json::from(7usize), "7"),
    ] {
        assert_eq!(value.to_string(), text);
        assert_eq!(Json::parse(text), Ok(value));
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
    let inputs: Vec<_> = cases.map(|line| unescape(columns::<2>(line)[0])).collect();
    let texts = random_inputs(&inputs, &PARTS);
    let values = texts.iter().map(|text| [text.clone(), describe(text)]);
    write_cases("json_values.tsv", values);

    let encodings = texts.iter().filter_map(|text| {
        let value = Json::parse(text).ok()?;
        let texts = [value.to_string(), format!("{value:#}")];
        let [compact, indented] = texts.map(String::into_bytes);
        Some([text.clone(), compact, indented])
    });
    write_cases("json_encodings.tsv", encodings);

    let mut random = Random::from_env();
    let floats = (0..RANDOM_CASES).filter_map(|_| {
        // Half of the values are decimals such as prices, because random bits are mostly very large
        // or very small.
        let value = match random.below(2) {
            0 => f64::from_bits(random.bits()),
            _ => random.below(1 << 30) as f64 / 10f64.powi(random.below(16) as i32),
        };
        // If two of the shortest texts are equally close, Rust takes the upper one and Blood the even
        // one. Both give the same value again, so this leaves them out.
        let shortest = format!("{value:e}");
        let (digits, _) = shortest.split_once('e')?;
        let precision = digits.split_once('.').map_or(0, |(_, digits)| digits.len());
        if format!("{value:.precision$e}") != shortest {
            return None;
        }
        let text = Json::from(value).to_string().into_bytes();
        Some([format!("{:016x}", value.to_bits()).into_bytes(), text])
    });
    write_cases("json_floats.tsv", floats);
}
