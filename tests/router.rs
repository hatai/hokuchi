//! Runs `cases/routes.tsv` and other files in `cases/`, which the Blood tests also run.

mod common;

use common::{columns, unescape};
use raden::{InvalidPattern, Method, Router};
use std::cell::Cell;

/// Each line has routes, a request, the index of the route that wins, and its parameters.
/// `ALL` means every method, and `-` means none. A parameter without a `=` has no value.
#[test]
fn shared_route_cases() {
    for line in include_str!("../cases/routes.tsv").lines() {
        let [routes, request, winner, params] = columns(line);
        let mut router = Router::new();
        for (index, route) in routes.split('|').enumerate() {
            let (method, pattern) = route.split_once(' ').expect("a method and a pattern");
            let method: Option<Method> = match method {
                "ALL" => None,
                _ => Some(method.parse().expect("a method")),
            };
            router.add(method, &text(pattern), index).expect(line);
        }

        let (method, path) = request.split_once(' ').expect("a method and a path");
        let found = router.find(method.parse().expect("a method"), path);
        let handler = found.map(|found| found.handler.to_string());
        assert_eq!(handler.as_deref().unwrap_or("-"), winner, "{line}");
        for param in params.split('|').filter(|params| *params != "-") {
            // A name without a value is a parameter that the path does not have.
            let (name, value) = match param.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (param, None),
            };
            let found = found.expect("a route").param(name);
            assert_eq!(found.as_deref(), value, "{line}");
        }
    }
}

/// Each line has the routes, a request, and the indexes of all routes that match. `-` means none.
#[test]
fn shared_route_list_cases() {
    for line in include_str!("../cases/route_lists.tsv").lines() {
        let [routes, request, expected] = columns(line);
        let mut router = Router::new();
        for (index, route) in routes.split(',').enumerate() {
            let (method, pattern) = route.split_once(' ').expect("a method and a pattern");
            router
                .add(
                    (method != "ANY").then(|| method.parse().expect("a method")),
                    pattern,
                    index,
                )
                .expect(line);
        }
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let found = router.find_all(method.parse().expect("a method"), path);
        let found: Vec<_> = found
            .iter()
            .map(|found| found.handler.to_string())
            .collect();
        let found = if found.is_empty() {
            "-".into()
        } else {
            found.join(" ")
        };
        assert_eq!(found, expected, "{line}");
    }
}

#[test]
fn every_match_has_its_own_parameters() {
    let mut router = Router::new();
    router.add(None, "/:first/*", "").expect("a valid pattern");
    router.add(None, "/a/:second", "").expect("a valid pattern");
    let found = router.find_all(Method::Get, "/a/b");
    assert_eq!(found[0].param("first").as_deref(), Some("a"));
    assert_eq!(found[1].param("second").as_deref(), Some("b"));
    assert_eq!(found[1].param("first"), None);
}

/// Each line has a pattern, and `ok` or the error.
#[test]
fn shared_route_pattern_cases() {
    for line in include_str!("../cases/route_patterns.tsv").lines() {
        let [pattern, expected] = columns(line);
        let result = Router::new().add(Method::Get, &text(pattern), ());
        let result = result.map_or_else(|error| format!("{error:?}"), |()| "ok".to_owned());
        assert_eq!(result, expected, "{line}");
    }
}

/// Each line has the expression of a parameter, a path segment, and whether they match.
#[test]
fn shared_expression_cases() {
    for line in include_str!("../cases/expressions.tsv").lines() {
        let [expression, segment, expected] = columns(line);
        let mut router = Router::new();
        let pattern = format!("/:x{{{expression}}}");
        router.add(None, &pattern, ()).expect(line);
        let is_match = router.find(Method::Get, &format!("/{segment}")).is_some();
        assert_eq!(if is_match { "yes" } else { "no" }, expected, "{line}");
    }
}

#[test]
fn an_invalid_pattern_changes_nothing() {
    let mut router = Router::default();
    assert!(router.add(Method::Get, "/a/:id/:id", 0).is_err());
    router.add(Method::Get, "/a/b/c", 1).expect("a pattern");
    let found = router.find(Method::Get, "/a/b/c").expect("a route");
    assert_eq!(*found.handler, 1);
}

#[test]
fn an_unknown_parameter_is_none() {
    let mut router = Router::new();
    router.add(None, "/:id", ()).expect("a pattern");
    let found = router.find(Method::Get, "/1").expect("a route");
    assert_eq!(found.param("name"), None);
}

#[test]
fn errors_explain_the_pattern() {
    for (error, message) in [
        (InvalidPattern::Start, "must start"),
        (InvalidPattern::Param, "letters"),
        (InvalidPattern::DuplicateParam, "same name"),
        (InvalidPattern::Optional, "follow"),
        (InvalidPattern::Expression, "expression"),
        (InvalidPattern::Character, "beside"),
        (InvalidPattern::Prefix, "mounted"),
    ] {
        assert!(error.to_string().contains(message), "{error}");
    }
}

#[test]
fn a_match_copies_without_a_copy_of_the_handler() {
    struct Handler;
    let mut router = Router::new();
    router.add(None, "/:id", Handler).expect("a pattern");
    let found = router.find(Method::Get, "/1").expect("a route");
    let copy = found;
    assert_eq!(copy.clone().param("id"), found.param("id"));
}

/// Compares the tree with a scan of the routes in the order in which they were added.
#[test]
fn random_routes_match_like_a_scan() {
    let seed = Cell::new(1u32);
    let random = |limit: usize| {
        let next = seed.get().wrapping_mul(1_664_525);
        seed.set(next.wrapping_add(1_013_904_223));
        (seed.get() >> 16) as usize % limit
    };
    let pattern = |_| -> String {
        let segment = |at| match random(5) {
            0 => format!("/:p{at}"),
            other => ["/a", "/b", "/", "/*"][other - 1].to_owned(),
        };
        let mut pattern: String = (0..random(5)).map(segment).collect();
        // A `*` before an optional parameter is not at the end, so `scan` could not split it off.
        if pattern.is_empty() || !pattern.ends_with('*') && random(3) == 0 {
            pattern += "/:last?";
        }
        pattern
    };

    let mut hits = 0;
    for _ in 0..20_000 {
        let patterns: Vec<String> = (0..1 + random(6)).map(pattern).collect();
        let mut router = Router::new();
        for (index, pattern) in patterns.iter().enumerate() {
            router.add(None, pattern, index).expect(pattern);
        }

        let segments = (0..1 + random(4)).map(|_| ["/a", "/b", "/", "/c"][random(4)]);
        let path: String = segments.collect();
        let expected = patterns.iter().position(|pattern| scan(pattern, &path));
        let found = router.find(Method::Get, &path).map(|found| *found.handler);
        assert_eq!(found, expected, "{path} in {patterns:?}");

        let matches = (0..patterns.len()).filter(|index| scan(&patterns[*index], &path));
        let all = router.find_all(Method::Get, &path).into_iter();
        assert!(
            all.map(|found| *found.handler).eq(matches),
            "{path} in {patterns:?}"
        );
        hits += usize::from(found.is_some());
    }
    assert!(hits > 5_000, "only {hits} paths matched");
}

fn scan(pattern: &str, path: &str) -> bool {
    if let Some(start) = pattern.strip_suffix("/:last?") {
        let without = if start.is_empty() { "/" } else { start };
        return scan(without, path) || scan(&format!("{start}/:last"), path);
    }
    let (pattern, has_tail) = match pattern.strip_suffix("/*") {
        Some(pattern) => (pattern, true),
        None => (pattern, false),
    };
    let segments: Vec<&str> = path.split('/').collect();
    let expected: Vec<&str> = pattern.split('/').collect();
    let has_length =
        segments.len() == expected.len() || has_tail && segments.len() > expected.len();
    has_length
        && expected.iter().zip(&segments).all(|(expected, segment)| {
            let is_any = *expected == "*" || expected.starts_with(':');
            expected == segment || is_any && !segment.is_empty()
        })
}

fn text(escaped: &str) -> String {
    String::from_utf8(unescape(escaped)).expect("UTF-8")
}
