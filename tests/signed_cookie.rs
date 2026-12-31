//! Runs `cases/signed_cookies.tsv` and `cases/set_signed_cookies.tsv`, which the Blood tests also run.
//! The module `hmac` of Python made the tags in both files.

mod common;

use common::{columns, escape, optional, random_inputs, unescape, write_lines};
use hokuchi::{Cookie, CookieKeys, Method, Request, Response, SameSite, ShortCookieKey, Status};

/// Reads keys with a `|` between them. The first one signs.
fn read_keys(text: &str) -> Result<CookieKeys, ShortCookieKey> {
    let mut keys = text.split('|').map(unescape);
    let mut all = CookieKeys::new(keys.next().expect("a key"))?;
    for key in keys {
        all.accept(key)?;
    }
    Ok(all)
}

fn request(headers: &[Vec<u8>]) -> Option<Request> {
    let mut request = Request::new(Method::Get, "/").expect("a valid target");
    for header in headers {
        request.headers.append("cookie", header).ok()?;
    }
    Some(request)
}

/// Each line has the keys, the `Cookie` headers with a `|` between them, a name, and its value or
/// `ShortKey`. `-` means none.
#[test]
fn shared_signed_cookie_cases() {
    for line in include_str!("../cases/signed_cookies.tsv").lines() {
        let [keys, headers, name, value] = columns(line);
        let headers = headers.split('|').filter(|header| *header != "-");
        let request = request(&headers.map(unescape).collect::<Vec<_>>()).expect(line);
        let found = read_keys(keys).map_or_else(
            |ShortCookieKey| "ShortKey".to_owned(),
            |keys| optional(request.signed_cookie(name, &keys).map(str::as_bytes)),
        );
        assert_eq!(found, value, "{line}");
    }
}

/// Each line has the keys, a name, a value, and the header or the error.
#[test]
fn shared_set_signed_cookie_cases() {
    for line in include_str!("../cases/set_signed_cookies.tsv").lines() {
        let [keys, name, value, expected] = columns(line);
        let [name, value] =
            [name, value].map(|text| String::from_utf8(unescape(text)).expect(line));
        let mut response = Response::new(Status::OK);
        let found = match read_keys(keys) {
            Err(ShortCookieKey) => "ShortKey".to_owned(),
            Ok(keys) => match response.set_signed_cookie(&Cookie::new(name, value), &keys) {
                Err(error) => format!("Invalid{error:?}"),
                Ok(()) => escape(response.headers.get("set-cookie").expect("a header")),
            },
        };
        assert_eq!(found, expected, "{line}");
        assert_eq!(
            response.headers.is_empty(),
            !expected.contains('='),
            "{line}"
        );
    }
}

#[test]
fn a_signed_cookie_keeps_its_attributes() {
    let keys = read_keys("0123456789abcdef0123456789abcdef").expect("a long key");
    let mut cookie = Cookie::new("__Host-user", "42");
    cookie.max_age = Some(60);
    cookie.secure = true;
    cookie.http_only = true;
    cookie.same_site = Some(SameSite::Lax);
    let mut response = Response::new(Status::OK);
    let result = response.set_signed_cookie(&cookie, &keys);
    result.expect("a valid cookie");
    let header = response.headers.get("set-cookie").expect("a header");
    let header = str::from_utf8(header).expect("UTF-8");
    let (value, attributes) = header.split_once("; ").expect("attributes");
    let expected = "Path=/; Max-Age=60; Secure; HttpOnly; SameSite=Lax";
    assert_eq!(attributes, expected);

    let request = request(&[value.into()]).expect("a valid header");
    assert_eq!(request.signed_cookie("__Host-user", &keys), Some("42"));
}

#[test]
fn the_error_names_the_limit_and_not_the_key() {
    let error = CookieKeys::new("secret").err().expect("a short key");
    let expected = "a key for cookies needs at least 32 bytes";
    assert_eq!(error.to_string(), expected);
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "scripts/fuzz-editions.mjs runs it"]
fn write_random_signed_cookie_cases() {
    const PARTS: [&[u8]; 12] = [
        b";",
        b"; ",
        b"=",
        b"\"",
        b".",
        b" ",
        b"A",
        b"_",
        b"user=",
        b"42",
        b"\xc3\xa9",
        b"\xff",
    ];
    let lines = include_str!("../cases/signed_cookies.tsv").lines();
    let lines: Vec<_> = lines.map(columns::<4>).collect();
    let headers: Vec<_> = lines.iter().map(|line| unescape(line[1])).collect();
    let keys = lines[0][0];
    let signer = read_keys(keys).expect("a long key");
    let cookies = random_inputs(&headers, &PARTS).filter_map(|header| {
        // The separator of the headers and the text for no header are not a part of a cookie here.
        if header.contains(&b'|') || header == b"-" {
            return None;
        }
        let request = request(std::slice::from_ref(&header))?;
        let value = optional(request.signed_cookie("user", &signer).map(str::as_bytes));
        Some(format!("{keys}\t{}\tuser\t{value}\n", escape(&header)))
    });
    write_lines("signed_cookies.tsv", &cookies.collect::<String>());
}
