//! Runs `cases/method.tsv`, which the Blood tests also run.

use raden::{Method, UnknownMethod};

#[test]
fn shared_method_cases() {
    for line in include_str!("../cases/method.tsv").lines() {
        let (name, expected) = line.split_once('\t').expect("two columns");
        let parsed = name.parse::<Method>();
        match expected {
            "ok" => assert_eq!(parsed.map(Method::as_str), Ok(name)),
            "UnknownMethod" => assert_eq!(parsed, Err(UnknownMethod), "{name:?}"),
            other => panic!("unknown expectation {other:?}"),
        }
    }
}
