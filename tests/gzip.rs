//! Runs `cases/gzip.tsv`, which the Blood tests also run.

mod common;
#[path = "common/gunzip.rs"]
mod gunzip;

use common::{Random, columns, escape, show_on_panic, unescape, write_lines};
use gunzip::gunzip;
use hokuchi::gzip;

/// Reads parts with a `|` between them. `3*ab` stands for `ababab`.
fn expand(text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    for part in text.split('|') {
        let (count, part) = part.split_once('*').expect("a count and a text");
        bytes.extend(unescape(part).repeat(count.parse().expect("a number")));
    }
    bytes
}

/// Each line has a text and its compressed form. Blood reads the output of Rust, but compresses the text in
/// another way.
#[test]
fn shared_gzip_cases() {
    for line in include_str!("../cases/gzip.tsv").lines() {
        let [text, expected] = columns(line);
        let bytes = expand(text);
        let found = gzip(&bytes);
        assert!(gunzip(&found) == bytes, "{text}");
        assert_eq!(escape(&found), expected, "{text}");
    }
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "scripts/fuzz-editions.mjs runs it"]
fn write_random_gzip_cases() {
    const PARTS: [&[u8]; 6] = [b"a", b"\0", b"\xff\xfe", b"abcd", b"0123456789", b"\n"];
    const COUNTS: [usize; 12] = [0, 1, 1, 1, 1, 2, 3, 64, 259, 260, 5000, 33000];
    let mut texts = Vec::new();
    for line in include_str!("../cases/gzip.tsv").lines() {
        for part in columns::<2>(line)[0].split('|') {
            texts.push(unescape(part.split_once('*').expect("a count").1));
        }
    }
    let mut random = Random::from_env();
    let inputs = (0..2000).map(|_| {
        let mut parts = Vec::new();
        for _ in 0..=random.below(5) {
            let part = random.change(&texts, &PARTS);
            // Repeated long parts would take too long.
            let count = if part.len() > 10 {
                1
            } else {
                COUNTS[random.below(COUNTS.len())]
            };
            parts.push(format!("{count}*{}", escape(&part).replace('|', "\\x7c")));
        }
        parts.join("|")
    });
    let mut lines = String::new();
    for text in show_on_panic(inputs) {
        let bytes = expand(&text);
        let found = gzip(&bytes);
        assert!(gunzip(&found) == bytes);
        lines += &format!("{text}\t{}\n", escape(&found));
    }
    write_lines("gzip.tsv", &lines);
}

#[test]
fn data_that_does_not_get_smaller_grows_little() {
    let mut random = Random::from_env();
    let bytes: Vec<_> = (0..100_000).map(|_| random.bits() as u8).collect();
    let found = gzip(&bytes);
    assert!(gunzip(&found) == bytes);
    // The header and the trailer have 18 bytes, and each of the 4 blocks starts with 5.
    assert_eq!(found.len(), bytes.len() + 18 + 4 * 5);
}
