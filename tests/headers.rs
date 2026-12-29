//! Runs `cases/header_fields.tsv` and `cases/header_ops.tsv`, which the Blood tests also run.

use raden::{Headers, InvalidHeader};

/// Each line has a name, a value, and the stored header or the error.
#[test]
fn shared_header_field_cases() {
    for line in include_str!("../cases/header_fields.tsv").lines() {
        let [name, value, expected] = columns(line);
        // A Rust name is a `str`, so a byte above 0x7f stands for the character with that number.
        let name: String = unescape(name).into_iter().map(char::from).collect();
        let mut headers = Headers::new();
        let result = headers.append(&name, unescape(value));

        match expected {
            "InvalidName" => assert_eq!(result, Err(InvalidHeader::Name), "{line}"),
            "InvalidValue" => assert_eq!(result, Err(InvalidHeader::Value), "{line}"),
            _ => {
                assert_eq!(result, Ok(()), "{line}");
                let (name, value) = headers.iter().next().expect("one header");
                let stored = [name.as_bytes(), b": ", value].concat();
                assert_eq!(stored, unescape(expected), "{line}");
            }
        }
        assert_eq!(headers.len(), usize::from(result.is_ok()), "{line}");
        assert_eq!(headers.is_empty(), result.is_err(), "{line}");
    }
}

/// Each line has commands, a name to look up, its values, and all headers. `-` means none.
#[test]
fn shared_header_op_cases() {
    for line in include_str!("../cases/header_ops.tsv").lines() {
        let [commands, name, values, all] = columns(line);
        let mut headers = Headers::new();
        for command in commands.split("; ").filter(|command| !command.is_empty()) {
            let (verb, rest) = command.split_once(' ').expect("a verb");
            let (key, value) = rest.split_once('=').unwrap_or((rest, ""));
            match verb {
                "append" => headers.append(key, value).expect("a valid header"),
                "set" => headers.set(key, value).expect("a valid header"),
                "remove" => headers.remove(key),
                _ => panic!("unknown command {verb:?}"),
            }
        }

        let found: Vec<_> = headers.get_all(name).map(text).collect();
        let first = headers.get(name).map(text);
        assert_eq!(first, found.first().cloned(), "{line}");
        assert_eq!(
            first.map_or("-".into(), |_| found.join("|")),
            values,
            "{line}"
        );
        let stored: Vec<_> = headers
            .iter()
            .map(|(name, value)| format!("{name}={}", text(value)))
            .collect();
        let stored = if headers.is_empty() {
            "-".into()
        } else {
            stored.join(", ")
        };
        assert_eq!(stored, all, "{line}");
    }
}

#[test]
fn an_invalid_set_changes_nothing() {
    let mut headers = Headers::new();
    headers.append("a", "1").expect("a valid header");
    assert_eq!(headers.set("a", "\n"), Err(InvalidHeader::Value));
    assert_eq!(headers.get("a"), Some(&b"1"[..]));
}

#[test]
fn a_failed_append_changes_nothing() {
    let mut headers = Headers::new();
    headers.append("a", "1").expect("a valid header");
    let before = headers.clone();
    assert_eq!(headers.append("b c", "2"), Err(InvalidHeader::Name));
    assert_eq!(headers.append("b", "\n"), Err(InvalidHeader::Value));
    assert!(headers == before);
}

#[test]
fn debug_output_shows_each_header() {
    let mut headers = Headers::new();
    headers.append("A", "1").expect("a valid header");
    headers.append("b", "2").expect("a valid header");
    assert_eq!(format!("{headers:?}"), r#"[("a", "1"), ("b", "2")]"#);
}

#[test]
fn errors_name_the_invalid_part() {
    assert_eq!(InvalidHeader::Name.to_string(), "invalid header name");
    assert_eq!(InvalidHeader::Value.to_string(), "invalid header value");
}

fn columns<const N: usize>(line: &str) -> [&str; N] {
    let columns: Vec<_> = line.split('\t').collect();
    columns.try_into().expect("the right number of columns")
}

fn text(value: &[u8]) -> String {
    String::from_utf8(value.to_vec()).expect("UTF-8")
}

/// Replaces each `\xHH` with the byte that it names.
fn unescape(text: &str) -> Vec<u8> {
    let mut parts = text.split("\\x");
    let mut bytes = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        let (hex, rest) = part.split_at(2);
        bytes.push(u8::from_str_radix(hex, 16).expect("two hex digits"));
        bytes.extend_from_slice(rest.as_bytes());
    }
    bytes
}
