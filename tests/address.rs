//! Runs `cases/address_ranges.tsv`, which the Blood tests also run.

mod common;

use common::{columns, unescape};
use hokuchi::{AddressRange, InvalidRange};

/// Each line has a range, an address, and whether the range contains it. `invalid` means that the range is
/// refused.
#[test]
fn shared_address_range_cases() {
    for line in include_str!("../cases/address_ranges.tsv").lines() {
        let [range, address, expected] = columns(line);
        let range = String::from_utf8(unescape(range)).expect("UTF-8");
        let answer = match range.parse::<AddressRange>() {
            Ok(range) if range.contains(address.parse().expect("an address")) => "yes",
            Ok(_) => "no",
            Err(InvalidRange) => "invalid",
        };
        assert_eq!(answer, expected, "{line}");
    }
}

#[test]
fn a_range_prints_its_first_address_and_its_length() {
    for (text, expected) in [
        ("192.0.2.0/24", "192.0.2.0/24"),
        ("192.0.2.7", "192.0.2.7/32"),
        ("::ffff:192.0.2.0/120", "192.0.2.0/24"),
        ("2001:DB8:0::/32", "2001:db8::/32"),
        ("::1", "::1/128"),
    ] {
        let range: AddressRange = text.parse().expect("a valid range");
        assert_eq!(range.to_string(), expected);
    }
    assert_eq!(InvalidRange.to_string(), "invalid range of IP addresses");
}
