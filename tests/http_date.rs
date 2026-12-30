//! Runs `cases/http_dates.tsv` and `cases/http_date_formats.tsv`, which the Blood tests also run.

mod common;

use common::{columns, unescape};
use hokuchi::{HttpDate, InvalidDate};

/// Each line has a text, and its seconds since 1970 or the error.
#[test]
fn shared_http_date_cases() {
    for line in include_str!("../cases/http_dates.tsv").lines() {
        let [text, expected] = columns(line);
        let seconds = HttpDate::parse(unescape(text)).map(HttpDate::unix_seconds);
        match expected {
            "InvalidDate" => assert_eq!(seconds, Err(InvalidDate), "{line}"),
            _ => assert_eq!(seconds, Ok(expected.parse().expect("a number")), "{line}"),
        }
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
