//! Runs `cases/base64.tsv`, which the Blood tests also run.

mod common;

use common::{RANDOM_CASES, Random, columns, escape, show_on_panic, unescape, write_cases};
use hokuchi::{Base64, InvalidBase64};

const VARIANTS: [Base64; 4] = [
    Base64::Standard,
    Base64::StandardNoPad,
    Base64::Url,
    Base64::UrlNoPad,
];

fn describe(decoded: Result<Vec<u8>, InvalidBase64>) -> String {
    decoded.map_or("invalid".into(), |data| escape(&data))
}

/// Each line has a variant, a text, and its bytes or `invalid`. The bytes also give the text.
#[test]
fn shared_base64_cases() {
    for line in include_str!("../cases/base64.tsv").lines() {
        let [name, text, expected] = columns(line);
        let mut variants = VARIANTS.into_iter();
        let variant = variants.find(|variant| format!("{variant:?}") == name);
        let variant = variant.expect("a variant");
        let text = unescape(text);
        assert_eq!(describe(variant.decode(&text)), expected, "{line}");
        if expected != "invalid" {
            let encoded = variant.encode(unescape(expected));
            assert_eq!(encoded.as_bytes(), text, "{line}");
        }
    }
}

#[test]
fn errors_have_a_text() {
    assert_eq!(InvalidBase64.to_string(), "invalid base64");
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_base64_cases() {
    const PARTS: [&[u8]; 16] = [
        b"=", b"==", b"===", b"A", b"Q", b"g", b"w", b"9", b"+", b"/", b"-", b"_", b" ", b"\n",
        b"\0", b"\xff",
    ];
    let mut random = Random::from_env();
    let texts = (0..RANDOM_CASES).map(|i| {
        let data: Vec<u8> = (0..random.below(100))
            .map(|_| random.bits() as u8)
            .collect();
        let mut text = VARIANTS[i % 4].encode(data).into_bytes();
        // A third of the texts stay valid. Half of the changes are in the last four characters, where the
        // padding and the unused bits are.
        for _ in 0..random.below(3) {
            let first = match random.below(2) {
                0 => 0,
                _ => text.len().saturating_sub(4),
            };
            let start = first + random.below(text.len() - first + 1);
            let end = text.len().min(start + random.below(3));
            let part = match random.below(4) {
                0 => b"",
                _ => random.pick(&PARTS),
            };
            text.splice(start..end, part.iter().copied());
        }
        text
    });
    let cases = show_on_panic(texts).enumerate().map(|(i, text)| {
        let variant = VARIANTS[i % 4];
        let decoded = variant.decode(&text).unwrap_or(b"invalid".into());
        [format!("{variant:?}").into_bytes(), text, decoded]
    });
    write_cases("base64.tsv", cases);
}
