//! Runs `cases/fields.tsv`, which the Blood tests also run.

mod common;

use common::{columns, escape, unescape};
use raden::{FieldLimits, InvalidFields, Method, Request};

/// Allows 4 fields of 12 bytes.
fn limits() -> FieldLimits {
    let mut limits = FieldLimits::default();
    limits.count = 4;
    limits.size = 12;
    limits
}

/// Each line has a query string, and its decoded fields or the error.
#[test]
fn shared_field_cases() {
    for line in include_str!("../cases/fields.tsv").lines() {
        let [text, expected] = columns(line);
        let text = String::from_utf8(unescape(text)).expect("UTF-8");
        let request = Request::new(Method::Get, format!("/?{text}")).expect("a valid target");
        let found = match request.query_fields(limits()) {
            Ok(fields) => fields
                .iter()
                .map(|(name, value)| format!("<{name}={value}>"))
                .collect(),
            Err(error) => format!("InvalidFields::{error:?}"),
        };
        assert_eq!(escape(found.as_bytes()), expected, "{line}");
    }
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
}
