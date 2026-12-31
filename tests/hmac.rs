//! Runs `cases/hmacs.tsv`, which the Blood tests also run.

mod common;

use common::{Random, columns, random_inputs, unescape, write_cases};
use hokuchi::{HmacSha256, HmacSha384, HmacSha512, constant_time_eq};
use std::{
    hint::black_box,
    time::{Duration, Instant},
};

fn hex(bytes: impl AsRef<[u8]>) -> String {
    let digits = bytes.as_ref().iter().map(|byte| format!("{byte:02x}"));
    digits.collect()
}

/// Signs the pieces one after the other, with SHA-256, SHA-384 and SHA-512.
fn sign<'a>(key: &[u8], pieces: impl IntoIterator<Item = &'a [u8]>) -> [Vec<u8>; 3] {
    let mut sha256 = HmacSha256::new(key);
    let mut sha384 = HmacSha384::new(key);
    let mut sha512 = HmacSha512::new(key);
    for piece in pieces {
        sha256.update(piece);
        sha384.update(piece);
        sha512.update(piece);
    }
    [
        sha256.finish().to_vec(),
        sha384.finish().to_vec(),
        sha512.finish().to_vec(),
    ]
}

fn verify(key: &[u8], data: &[u8], tags: &[Vec<u8>; 3]) -> [bool; 3] {
    let mut sha256 = HmacSha256::new(key);
    let mut sha384 = HmacSha384::new(key);
    let mut sha512 = HmacSha512::new(key);
    sha256.update(data);
    sha384.update(data);
    sha512.update(data);
    [
        sha256.verify(&tags[0]),
        sha384.verify(&tags[1]),
        sha512.verify(&tags[2]),
    ]
}

/// Each line has a key, how often it repeats, a text, how often it repeats, and the tags with SHA-256,
/// SHA-384 and SHA-512. The first seven are the test cases of RFC 4231. It cuts the tags of the fifth
/// one after 16 bytes. The rest of them, and the other lines, come from the module `hmac` of Python.
#[test]
fn shared_hmac_cases() {
    for line in include_str!("../cases/hmacs.tsv").lines() {
        let [key, key_count, text, count, expected @ ..] = columns::<7>(line);
        let key = unescape(key).repeat(key_count.parse().expect("a number"));
        let data = unescape(text).repeat(count.parse().expect("a number"));
        assert_eq!(sign(&key, [&data[..]]).map(hex), expected, "{line}");
        assert_eq!(sign(&key, data.chunks(7)).map(hex), expected, "{line}");
    }
}

#[test]
fn verify_accepts_only_the_whole_tag() {
    let (key, data) = (b"a key", b"session=42");
    let tags = sign(key, [&data[..]]);
    assert_eq!(verify(key, data, &tags), [true; 3]);
    assert_eq!(verify(b"another key", data, &tags), [false; 3]);
    assert_eq!(verify(key, b"session=43", &tags), [false; 3]);

    let changes: [(&str, fn(&mut Vec<u8>)); 5] = [
        ("a wrong first byte", |tag| tag[0] ^= 1),
        ("a wrong last byte", |tag| {
            *tag.last_mut().expect("a byte") ^= 1;
        }),
        ("a shorter tag", |tag| tag.truncate(tag.len() - 1)),
        ("a longer tag", |tag| tag.push(0)),
        ("an empty tag", Vec::clear),
    ];
    for (name, change) in changes {
        let mut tags = tags.clone();
        tags.iter_mut().for_each(change);
        assert_eq!(verify(key, data, &tags), [false; 3], "{name}");
    }
}

#[test]
fn a_clone_signs_another_message_with_the_same_key() {
    let hmac = HmacSha256::new("a key");
    let [first, second] = ["first", "second"].map(|text| {
        let mut hmac = hmac.clone();
        hmac.update(text);
        hmac.finish().to_vec()
    });
    assert_eq!(first, sign(b"a key", [&b"first"[..]])[0]);
    assert_eq!(second, sign(b"a key", [&b"second"[..]])[0]);
}

#[test]
fn constant_time_eq_compares_all_bytes() {
    assert!(constant_time_eq("", ""));
    assert!(constant_time_eq("secret", b"secret"));
    assert!(!constant_time_eq("secret", "Secret"));
    assert!(!constant_time_eq("secret", "secreT"));
    assert!(!constant_time_eq("secret", "secre"));
    assert!(!constant_time_eq("secret", ""));
    // The two differences are the same bits, so they must not cancel each other.
    assert!(!constant_time_eq("ab", "ba"));
}

/// Returns the shortest time for a difference in the first byte, and for one in the last byte.
fn times(equal: fn(&[u8], &[u8]) -> bool) -> [Duration; 2] {
    let secret = vec![7; 256 * 1024];
    let [mut first, mut last] = [secret.clone(), secret.clone()];
    first[0] = 8;
    *last.last_mut().expect("a byte") = 8;
    let mut shortest = [Duration::MAX; 2];
    for _ in 0..20 {
        for (guess, shortest) in [&first, &last].into_iter().zip(&mut shortest) {
            let start = Instant::now();
            let equal = equal(black_box(&secret), black_box(guess));
            *shortest = start.elapsed().min(*shortest);
            assert!(!equal);
        }
    }
    shortest
}

/// Compares the two times only with each other, because a busy machine makes both of them longer.
/// An early exit makes one of them many times shorter, as `==` shows.
#[test]
fn the_time_does_not_show_where_secrets_differ() {
    let is_constant = |equal| {
        let [first, last] = times(equal);
        println!("first byte: {first:?}, last byte: {last:?}");
        first.max(last) < first.min(last) * 4
    };
    assert!((0..5).any(|_| is_constant(|a, b| constant_time_eq(a, b))));
    assert!((0..5).any(|_| !is_constant(|a, b| a == b)));
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_hmac_cases() {
    let cases = include_str!("../cases/hmacs.tsv").lines();
    let (keys, texts): (Vec<_>, Vec<_>) = cases
        .map(|line| {
            let [key, _, text, ..] = columns::<7>(line);
            (unescape(key), unescape(text))
        })
        .unzip();
    let parts: [&[u8]; 4] = [b"\0", b"\xff", b"\x80", b"12345678"];
    let mut random = Random::from_env();
    let cases = random_inputs(&texts, &parts).map(|text| {
        let key = random.change(&keys, &parts);
        let [key_count, count] = [random.below(20), random.below(12)];
        let data = text.repeat(count);
        let tags = sign(&key.repeat(key_count), [&data[..]]).map(hex);
        let [sha256, sha384, sha512] = tags.map(String::into_bytes);
        let [key_count, count] = [key_count, count].map(|count| count.to_string().into_bytes());
        [key, key_count, text, count, sha256, sha384, sha512]
    });
    write_cases("hmacs.tsv", cases);
}
