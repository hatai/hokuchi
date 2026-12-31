//! Runs `cases/cache_controls.tsv`, which the Blood tests also run.

mod common;

use common::{columns, escape};
use hokuchi::CacheControl;

/// Each line has the fields that are set, or the name of a constant, and the text of the header.
#[test]
fn shared_cache_control_cases() {
    for line in include_str!("../cases/cache_controls.tsv").lines() {
        let [fields, expected] = columns(line);
        let mut cache = CacheControl::default();
        for field in fields.split(',') {
            let (name, value) = field.split_once('=').unwrap_or((field, "0"));
            let seconds = Some(value.parse().expect("a number"));
            match name {
                "-" => {}
                "always_ask" => cache = CacheControl::ALWAYS_ASK,
                "forever" => cache = CacheControl::FOREVER,
                "private" => cache.private = true,
                "public" => cache.public = true,
                "no_store" => cache.no_store = true,
                "no_cache" => cache.no_cache = true,
                "must_revalidate" => cache.must_revalidate = true,
                "immutable" => cache.immutable = true,
                "max_age" => cache.max_age = seconds,
                "shared_max_age" => cache.shared_max_age = seconds,
                "stale_while_revalidate" => cache.stale_while_revalidate = seconds,
                _ => panic!("{name}"),
            }
        }
        assert_eq!(escape(cache.to_string().as_bytes()), expected, "{line}");
    }
}
