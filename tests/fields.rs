//! Runs `cases/fields.tsv` and `cases/form_types.tsv`, which the Blood tests also run.

mod common;

use common::{columns, escape, random_inputs, unescape, write_cases};
use hokuchi::{FieldLimits, Fields, InvalidFields, Method, Request};

/// Allows 4 fields of 12 bytes.
fn limits() -> FieldLimits {
    let mut limits = FieldLimits::default();
    limits.count = 4;
    limits.size = 12;
    limits
}

fn describe(fields: Result<Fields<'_>, InvalidFields>) -> String {
    match fields {
        Ok(fields) => fields
            .iter()
            .map(|(name, value)| format!("<{name}={value}>"))
            .collect(),
        Err(error) => format!("InvalidFields::{error:?}"),
    }
}

fn form(content_type: &str, body: &[u8]) -> Request {
    let mut request = Request::new(Method::Post, "/").expect("a valid target");
    let header = request.headers.append("content-type", content_type);
    header.expect("a valid header");
    request.body = body.to_vec();
    request
}

fn describe_form(body: &[u8]) -> Vec<u8> {
    let request = form("application/x-www-form-urlencoded", body);
    describe(request.form(limits())).into_bytes()
}

/// Each line has a form, and its decoded fields or the error. A query string gives the same fields if
/// the text is allowed in a target.
#[test]
fn shared_field_cases() {
    let mut queries = 0;
    for line in include_str!("../cases/fields.tsv").lines() {
        let [text, expected] = columns(line);
        let text = unescape(text);
        assert_eq!(escape(&describe_form(&text)), expected, "{line}");

        let target = format!("/?{}", String::from_utf8_lossy(&text));
        if let Ok(request) = Request::new(Method::Get, target) {
            let found = describe(request.query_fields(limits()));
            assert_eq!(escape(found.as_bytes()), expected, "{line}");
            queries += 1;
        }
    }
    assert!(queries > 0);
}

/// Each line has a `Content-Type`, and `ok` or the error. `-` means no header.
#[test]
fn shared_form_type_cases() {
    for line in include_str!("../cases/form_types.tsv").lines() {
        let [content_type, expected] = columns(line);
        let content_type = String::from_utf8(unescape(content_type)).expect("UTF-8");
        let mut request = form(&content_type, b"a=1");
        if content_type == "-" {
            request.headers.remove("content-type");
        }
        let expected = expected.replace("ok", "<a=1>");
        assert_eq!(describe(request.form(limits())), expected, "{line}");
    }
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_field_cases() {
    const PARTS: [&[u8]; 14] = [
        b"&",
        b"=",
        b"%",
        b"+",
        b"%2",
        b"%26",
        b"%3D",
        b"%E8",
        b"%9E",
        b"\xe8\x9e\xba",
        b"\xff",
        b"%00",
        b"a",
        b"#",
    ];
    let cases = include_str!("../cases/fields.tsv").lines();
    let inputs: Vec<_> = cases.map(|line| unescape(columns::<2>(line)[0])).collect();
    let texts = random_inputs(&inputs, &PARTS);
    let cases = texts.map(|text| [text.clone(), describe_form(&text)]);
    write_cases("fields.tsv", cases);

    const TYPE_PARTS: [&[u8]; 10] = [
        b";",
        b",",
        b" ",
        b"\t",
        b"/",
        b"A",
        b"text/plain",
        b"charset=UTF-8",
        b"\x0c",
        b"\xc3\xa9",
    ];
    let types = include_str!("../cases/form_types.tsv").lines();
    let types: Vec<_> = types.map(|line| unescape(columns::<2>(line)[0])).collect();
    let cases = random_inputs(&types, &TYPE_PARTS).filter_map(|content_type| {
        let mut request = Request::new(Method::Post, "/").expect("a valid target");
        // The Blood test reads the header as text, and `-` as no header.
        let text = str::from_utf8(&content_type)
            .ok()
            .filter(|text| *text != "-")?;
        request.headers.append("content-type", text).ok()?;
        let answer = describe(request.form(limits()));
        let answer = if answer.is_empty() {
            "ok".to_owned()
        } else {
            answer
        };
        Some([content_type, answer.into_bytes()])
    });
    write_cases("form_types.tsv", cases);
}

#[test]
fn finds_the_values_of_a_name() {
    let request = Request::new(Method::Get, "/?a=1&b=2&%61=3").expect("a valid target");
    let fields = request.query_fields(limits()).expect("valid fields");
    assert_eq!(fields.len(), 3);
    assert!(!fields.is_empty());
    assert_eq!(fields.get("a"), Some("1"));
    assert_eq!(fields.get("b"), Some("2"));
    assert_eq!(fields.get("A"), None);
    assert!(fields.get_all("a").eq(["1", "3"]));
    assert_eq!(fields.get_all("c").next(), None);
}

#[test]
fn a_target_without_a_query_has_no_fields() {
    let request = Request::new(Method::Get, "/").expect("a valid target");
    let fields = request.query_fields(limits()).expect("valid fields");
    assert_eq!(fields.len(), 0);
    assert!(fields.is_empty());
}

#[test]
fn the_default_limits_are_the_documented_ones() {
    let limits = FieldLimits::default();
    assert_eq!((limits.count, limits.size), (1000, 1_048_576));
}

#[test]
fn the_errors_name_the_problem() {
    assert_eq!(InvalidFields::Encoding.to_string(), "field is not UTF-8");
    assert_eq!(InvalidFields::Count.to_string(), "too many fields");
    assert_eq!(InvalidFields::Size.to_string(), "field too large");
    assert_eq!(
        InvalidFields::ContentType.to_string(),
        "the content type is not application/x-www-form-urlencoded"
    );
}
