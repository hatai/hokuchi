//! Runs `cases/method.tsv`, which the Blood tests also run.

use hokuchi::{InvalidMethod, Method};

/// Each line has a name, and `ok`, `custom` or the error.
#[test]
fn shared_method_cases() {
    for line in include_str!("../cases/method.tsv").lines() {
        let (name, expected) = line.split_once('\t').expect("two columns");
        let parsed = name.parse::<Method>();
        if expected == "InvalidMethod" {
            assert_eq!(parsed, Err(InvalidMethod), "{name:?}");
            continue;
        }
        let method = parsed.expect(line);
        assert_eq!(method.as_str(), name);
        let is_custom = matches!(method, Method::Custom(_));
        assert_eq!(is_custom, expected == "custom", "{name:?}");
    }
}

#[test]
fn a_custom_method_shows_its_name() {
    let method: Method = "PURGE".parse().expect("a method");
    assert_eq!(format!("{method:?}"), "Custom(\"PURGE\")");
}
