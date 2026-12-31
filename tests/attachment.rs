//! Runs `cases/attachments.tsv`, which the Blood tests also run.

mod common;

use common::{columns, escape, random_inputs, unescape, write_lines};
use hokuchi::{Headers, attachment};

/// Each line has the name of a file and the header.
#[test]
fn shared_attachment_cases() {
    for line in include_str!("../cases/attachments.tsv").lines() {
        let [name, expected] = columns(line);
        let name = String::from_utf8(unescape(name)).expect("UTF-8");
        assert_eq!(escape(attachment(&name).as_bytes()), expected, "{line}");
    }
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_attachment_cases() {
    const PARTS: [&[u8]; 14] = [
        b"/",
        b"\\",
        b".",
        b"..",
        b"\"",
        b"%",
        b"\0",
        b"\x7f",
        b"\r\n",
        b"\xc2\x85",
        b"\xe2\x80\xae",
        b"\xe2\x81\xa6",
        b"\xc3\xa9",
        b"\xf0\x9f\x94\xa5",
    ];
    let cases = include_str!("../cases/attachments.tsv").lines();
    let inputs: Vec<_> = cases.map(|line| unescape(columns::<2>(line)[0])).collect();
    let cases = random_inputs(&inputs, &PARTS).filter_map(|name| {
        let name = String::from_utf8(name).ok()?;
        let header = attachment(&name);
        let is_valid = Headers::new().append("content-disposition", &header);
        is_valid.expect("a valid header");
        assert!(header.is_ascii(), "{header}");
        let (name, header) = (escape(name.as_bytes()), escape(header.as_bytes()));
        Some(format!("{name}\t{header}\n"))
    });
    write_lines("attachments.tsv", &cases.collect::<String>());
}
