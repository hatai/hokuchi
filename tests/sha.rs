//! Runs `cases/hashes.tsv`, which the Blood tests also run.

mod common;

use common::{Random, columns, random_inputs, unescape, write_cases};
use hokuchi::{Sha1, Sha256, Sha384, Sha512};

fn hex(bytes: impl AsRef<[u8]>) -> String {
    let digits = bytes.as_ref().iter().map(|byte| format!("{byte:02x}"));
    digits.collect()
}

fn digests(data: &[u8]) -> [String; 4] {
    [
        hex(Sha1::digest(data)),
        hex(Sha256::digest(data)),
        hex(Sha384::digest(data)),
        hex(Sha512::digest(data)),
    ]
}

/// Hashes the pieces one after the other.
fn digests_of_pieces<'a>(pieces: impl IntoIterator<Item = &'a [u8]>) -> [String; 4] {
    let mut sha1 = Sha1::default();
    let mut sha256 = Sha256::default();
    let mut sha384 = Sha384::default();
    let mut sha512 = Sha512::default();
    for piece in pieces {
        sha1.update(piece);
        sha256.update(piece);
        sha384.update(piece);
        sha512.update(piece);
    }
    [
        hex(sha1.finish()),
        hex(sha256.finish()),
        hex(sha384.finish()),
        hex(sha512.finish()),
    ]
}

/// Each line has a text, how often it repeats, and its SHA-1, SHA-256, SHA-384 and SHA-512.
#[test]
fn shared_hash_cases() {
    for line in include_str!("../cases/hashes.tsv").lines() {
        let [text, count, expected @ ..] = columns::<6>(line);
        let data = unescape(text).repeat(count.parse().expect("a number"));
        assert_eq!(digests(&data), expected, "{line}");
        assert_eq!(digests_of_pieces(data.chunks(100)), expected, "{line}");
    }
}

/// The data fills three blocks of SHA-512 or six of SHA-256, and a part of the next one.
#[test]
fn a_split_at_any_place_keeps_the_hash() {
    let data: Vec<u8> = (0..400u16).map(|number| number as u8).collect();
    let expected = digests(&data);
    for at in 0..=data.len() {
        let (start, end) = data.split_at(at);
        assert_eq!(digests_of_pieces([start, end]), expected, "split at {at}");
    }
    assert_eq!(digests_of_pieces(data.chunks(1)), expected);
}

#[test]
fn a_clone_goes_on_by_itself() {
    let mut hash = Sha256::new();
    hash.update("Hello");
    let mut clone = hash.clone();
    clone.update(", World!");
    assert_eq!(hash.finish(), Sha256::digest("Hello"));
    assert_eq!(clone.finish(), Sha256::digest("Hello, World!"));
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_hash_cases() {
    let inputs = include_str!("../cases/hashes.tsv").lines();
    let inputs: Vec<_> = inputs.map(|line| unescape(columns::<6>(line)[0])).collect();
    let mut random = Random::from_env();
    let texts = random_inputs(&inputs, &[b"\0", b"\xff", b"\x80", b"12345678"]);
    let cases = texts.map(|text| {
        let count = random.below(12);
        let [sha1, sha256, sha384, sha512] = digests(&text.repeat(count)).map(String::into_bytes);
        let count = count.to_string().into_bytes();
        [text, count, sha1, sha256, sha384, sha512]
    });
    write_cases("hashes.tsv", cases);
}
