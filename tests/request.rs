//! Runs `cases/request_targets.tsv` and `cases/request_queries.tsv`, which the Blood tests also run.

mod common;

use common::{Random, columns, escape, optional, random_inputs, unescape, write_lines};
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

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "scripts/fuzz-editions.mjs runs it"]
fn write_random_target_cases() {
    const PARTS: [&[u8]; 26] = [
        b"/",
        b"//",
        b"/.",
        b"/..",
        b".",
        b"?",
        b"#",
        b"*",
        b"&",
        b"=",
        b"+",
        b"%",
        b"%2",
        b"%2e",
        b"%2E",
        b"%2f",
        b"%25",
        b"%E8%9E",
        b"%BA",
        b"%FF",
        b" ",
        b"\0",
        b"\x7f",
        b"\xc3\xa9",
        b"a",
        b"7",
    ];
    let mut random = Random::from_env();
    let targets = include_str!("../cases/request_targets.tsv").lines();
    let targets: Vec<_> = targets
        .map(|line| unescape(columns::<4>(line)[1]))
        .collect();
    let targets = random_inputs(&targets, &PARTS).filter_map(|target| {
        let target = String::from_utf8(target).ok()?;
        let method = [Method::Get, Method::Options, Method::Connect][random.below(3)];
        let answer = match Request::new(method, &*target) {
            Ok(request) => {
                let query = request.query_string().map(str::as_bytes);
                format!("{}\t{}", request.path(), optional(query))
            }
            Err(InvalidTarget) => "InvalidTarget\t-".to_owned(),
        };
        Some(format!(
            "{}\t{}\t{answer}\n",
            method.as_str(),
            escape(target.as_bytes())
        ))
    });
    write_lines("request_targets.tsv", &targets.collect::<String>());

    let queries = include_str!("../cases/request_queries.tsv").lines();
    let queries: Vec<_> = queries.map(|line| columns::<3>(line)[0].into()).collect();
    let queries = random_inputs(&queries, &PARTS).filter_map(|query| {
        let query = String::from_utf8(query).ok()?;
        let request = Request::new(Method::Get, format!("/?{query}")).ok()?;
        // Most names that the query does not have give the same answer, so half of them are in it.
        let fields = query.split('&').map(|field| field.split('=').next());
        let fields: Vec<_> = fields.map(Option::unwrap_or_default).collect();
        let name = match random.below(2) {
            0 => random.pick(&["", "a", "a b", "%", "\u{fffd}"]),
            _ => random.pick(&fields),
        };
        let values: Vec<_> = request.query_all(name).collect();
        let values = (!values.is_empty()).then(|| values.join("|"));
        let values = optional(values.as_deref().map(str::as_bytes));
        Some(format!("{query}\t{}\t{values}\n", escape(name.as_bytes())))
    });
    write_lines("request_queries.tsv", &queries.collect::<String>());
}
