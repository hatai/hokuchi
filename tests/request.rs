//! Runs `cases/request_targets.tsv` and `cases/request_queries.tsv`, which the Blood tests also run.

mod common;

use common::{columns, unescape};
use hokuchi::{InvalidTarget, Method, Request};
use std::borrow::Cow;

/// Each line has a method, a target, the path or the error, and the raw query. `-` means none.
#[test]
fn shared_request_target_cases() {
    for line in include_str!("../cases/request_targets.tsv").lines() {
        let [method, target, path, query] = columns(line);
        let method: Method = method.parse().expect("a method");
        let request = Request::new(method, text(target));
        if path == "InvalidTarget" {
            assert_eq!(request, Err(InvalidTarget), "{line}");
            continue;
        }

        let request = request.expect(line);
        assert_eq!(request.method, method, "{line}");
        assert_eq!(request.path(), path, "{line}");
        let query = (query != "-").then(|| text(query));
        assert_eq!(request.query_string(), query.as_deref(), "{line}");
        assert!(request.headers.is_empty() && request.body.is_empty());
    }
}

/// Each line has a raw query, a name, and its decoded values. `-` means none.
#[test]
fn shared_request_query_cases() {
    for line in include_str!("../cases/request_queries.tsv").lines() {
        let [query, name, values] = columns(line);
        let request = Request::new(Method::Get, format!("/?{query}")).expect(line);
        let found: Vec<_> = request.query_all(&text(name)).collect();
        assert_eq!(request.query(&text(name)).as_ref(), found.first(), "{line}");
        if values == "-" {
            assert!(found.is_empty(), "{line}");
        } else {
            assert!(!found.is_empty(), "{line}");
            assert_eq!(found.join("|"), text(values), "{line}");
        }
    }
}

#[test]
fn a_request_without_a_query_has_no_parameters() {
    let request = Request::new(Method::Get, "/").expect("a valid target");
    assert_eq!(request.query(""), None);
}

#[test]
fn a_plain_value_is_not_copied() {
    let request = Request::new(Method::Get, "/?a=1&b=%31").expect("a valid target");
    assert!(matches!(request.query("a"), Some(Cow::Borrowed("1"))));
    assert!(matches!(request.query("b"), Some(Cow::Owned(_))));
}

#[test]
fn the_error_names_the_target() {
    assert_eq!(InvalidTarget.to_string(), "invalid request target");
}

fn text(escaped: &str) -> String {
    String::from_utf8(unescape(escaped)).expect("UTF-8")
}
