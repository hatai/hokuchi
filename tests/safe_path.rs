//! Runs `cases/safe_paths.tsv`, which the Blood tests also run.

mod common;

use common::{columns, optional, random_inputs, unescape, write_lines};
use hokuchi::safe_path;

fn describe(path: &str) -> String {
    optional(safe_path(path).as_deref().map(str::as_bytes))
}

/// Each line has the path of a URL, and the path of the file. `-` means that the path is refused.
#[test]
fn shared_safe_path_cases() {
    for line in include_str!("../cases/safe_paths.tsv").lines() {
        let [path, expected] = columns(line);
        let path = String::from_utf8(unescape(path)).expect("UTF-8");
        assert_eq!(describe(&path), expected, "{line}");
    }
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_safe_path_cases() {
    const PARTS: [&[u8]; 18] = [
        b"/",
        b".",
        b"..",
        b"%",
        b"%2e",
        b"%2F",
        b"%5C",
        b"%C2",
        b"%B9",
        b"%00",
        b":",
        b"\\",
        b"~",
        b"1",
        b" ",
        b"nul",
        b"LPT",
        "²".as_bytes(),
    ];
    let cases = include_str!("../cases/safe_paths.tsv").lines();
    let inputs: Vec<_> = cases.map(|line| unescape(columns::<2>(line)[0])).collect();
    let cases = random_inputs(&inputs, &PARTS).filter_map(|path| {
        let path = String::from_utf8(path).ok()?;
        let answer = describe(&path);
        Some(format!("{}\t{answer}\n", common::escape(path.as_bytes())))
    });
    write_lines("safe_paths.tsv", &cases.collect::<String>());
}
