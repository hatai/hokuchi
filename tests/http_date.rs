//! Runs `cases/http_dates.tsv` and `cases/http_date_formats.tsv`, which the Blood tests also run.

mod common;

use common::{
    RANDOM_CASES, Random, columns, random_inputs, show_on_panic, unescape, write_cases, write_lines,
};
use hokuchi::{HttpDate, InvalidDate};

/// Each line has a text, and its seconds since 1970 or the error.
#[test]
fn shared_http_date_cases() {
    for line in include_str!("../cases/http_dates.tsv").lines() {
        let [text, expected] = columns(line);
        assert_eq!(describe_date(&unescape(text)), expected, "{line}");
    }
}

/// Each line has the seconds since 1970, and the preferred format or the error.
#[test]
fn shared_http_date_format_cases() {
    for line in include_str!("../cases/http_date_formats.tsv").lines() {
        let [seconds, expected] = columns(line);
        let date = HttpDate::from_unix_seconds(seconds.parse().expect("a number"));
        match expected {
            "InvalidDate" => assert_eq!(date, Err(InvalidDate), "{line}"),
            _ => {
                assert_eq!(date.expect(line).to_string(), expected, "{line}");
                assert_eq!(HttpDate::parse(expected), date, "{line}");
            }
        }
    }
}

#[test]
fn the_error_names_the_date() {
    assert_eq!(InvalidDate.to_string(), "invalid HTTP date");
}

fn describe_date(text: &[u8]) -> String {
    let seconds = HttpDate::parse(text).map(HttpDate::unix_seconds);
    seconds.map_or("InvalidDate".to_owned(), |seconds| seconds.to_string())
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "scripts/fuzz-editions.mjs runs it"]
fn write_random_date_cases() {
    const PARTS: [&[u8]; 18] = [
        b"0",
        b"1",
        b"9",
        b"29",
        b"31",
        b" ",
        b":",
        b",",
        b"-",
        b"+",
        b"Mon",
        b"Sunday",
        b"Feb",
        b"feb",
        b"GMT",
        b"\0",
        b"\xc3\xa9",
        b"\xff",
    ];
    let mut random = Random::from_env();
    // The range of the dates, and a little more on both sides.
    let mut seconds = || random.below(316_000_000_000) as i64 - 62_300_000_000;
    let days = show_on_panic((0..RANDOM_CASES).map(|_| seconds().to_string())).map(|seconds| {
        let date = HttpDate::from_unix_seconds(seconds.parse().expect("a number"));
        let date = date.map_or("InvalidDate".to_owned(), |date| date.to_string());
        format!("{seconds}\t{date}\n")
    });
    let formats = days.collect::<String>();
    write_lines("http_date_formats.tsv", &formats);

    let dates = include_str!("../cases/http_dates.tsv").lines();
    let dates = dates.map(|line| unescape(columns::<2>(line)[0]));
    let valid = formats.lines().map(|line| columns::<2>(line)[1].into());
    let dates: Vec<_> = dates.chain(valid.take(100)).collect();
    let dates = random_inputs(&dates, &PARTS).map(|date| {
        let answer = describe_date(&date).into_bytes();
        [date, answer]
    });
    write_cases("http_dates.tsv", dates);
}
