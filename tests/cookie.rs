//! Runs `cases/cookies.tsv` and `cases/set_cookies.tsv`, which the Blood tests also run.

mod common;

use common::{columns, unescape};
use hokuchi::{Cookie, HttpDate, InvalidCookie, Method, Request, Response, SameSite, Status};

/// Each line has the `Cookie` headers with a `|` between them, a name, and its value. `-` means none.
#[test]
fn shared_cookie_cases() {
    for line in include_str!("../cases/cookies.tsv").lines() {
        let [headers, name, value] = columns(line);
        let mut request = Request::new(Method::Get, "/").expect("a valid target");
        let other = request.headers.append("x-cookie", "a=other; c=other");
        other.expect("a valid header");
        for header in headers.split('|').filter(|header| *header != "-") {
            let header = unescape(header);
            request.headers.append("cookie", header).expect(line);
        }
        let value = (value != "-").then(|| text(value));
        assert_eq!(request.cookie(&text(name)), value.as_deref(), "{line}");
    }
}

/// Each line has a name, a value, attributes with a `|` between them, the header or the error, and the
/// same for deleting the cookie. `-` means no attributes.
#[test]
fn shared_set_cookie_cases() {
    for line in include_str!("../cases/set_cookies.tsv").lines() {
        let [name, value, attributes, set, deleted] = columns(line);
        let mut cookie = Cookie::new(text(name), text(value));
        for attribute in attributes.split('|').filter(|attribute| *attribute != "-") {
            set_attribute(&mut cookie, attribute);
        }
        check(set, line, |response| response.set_cookie(&cookie));
        check(deleted, line, |response| response.delete_cookie(&cookie));
    }
}

fn check(expected: &str, line: &str, change: impl Fn(&mut Response) -> Result<(), InvalidCookie>) {
    let mut response = Response::new(Status::OK);
    let result = change(&mut response);
    let error = match expected {
        "InvalidName" => InvalidCookie::Name,
        "InvalidValue" => InvalidCookie::Value,
        "InvalidPath" => InvalidCookie::Path,
        "InvalidDomain" => InvalidCookie::Domain,
        "InvalidExpires" => InvalidCookie::Expires,
        "InvalidSecure" => InvalidCookie::Secure,
        _ => {
            assert_eq!(result, Ok(()), "{line}");
            let header = response.headers.get("set-cookie").expect(line);
            assert_eq!(String::from_utf8_lossy(header), expected, "{line}");
            return;
        }
    };
    assert_eq!(result, Err(error), "{line}");
    assert!(response.headers.is_empty(), "{line}");
}

#[test]
fn each_cookie_gets_its_own_header() {
    let mut response = Response::new(Status::OK);
    for name in ["a", "b"] {
        response.set_cookie(&Cookie::new(name, "1")).expect(name);
    }
    let headers: Vec<_> = response.headers.get_all("set-cookie").collect();
    assert_eq!(headers, [b"a=1; Path=/", b"b=1; Path=/"]);
}

#[test]
fn errors_name_the_invalid_part() {
    assert_eq!(InvalidCookie::Name.to_string(), "invalid cookie name");
    assert_eq!(InvalidCookie::Value.to_string(), "invalid cookie value");
    assert_eq!(InvalidCookie::Path.to_string(), "invalid cookie path");
    assert_eq!(InvalidCookie::Domain.to_string(), "invalid cookie domain");
    let expires = InvalidCookie::Expires.to_string();
    assert_eq!(expires, "cookie date before 1601");
    let secure = InvalidCookie::Secure.to_string();
    assert_eq!(secure, "cookie without the Secure attribute that it needs");
}

fn set_attribute(cookie: &mut Cookie, attribute: &str) {
    let (name, value) = attribute.split_once('=').unwrap_or((attribute, ""));
    match name {
        "no-path" => cookie.path = None,
        "path" => cookie.path = Some(text(value)),
        "domain" => cookie.domain = Some(text(value)),
        "max-age" => cookie.max_age = Some(value.parse().expect("a number")),
        "expires" => {
            let date = HttpDate::from_unix_seconds(value.parse().expect("a number"));
            cookie.expires = Some(date.expect("a valid date"));
        }
        "secure" => cookie.secure = true,
        "http-only" => cookie.http_only = true,
        "same-site" => {
            cookie.same_site = Some(match value {
                "strict" => SameSite::Strict,
                "lax" => SameSite::Lax,
                "none" => SameSite::None,
                _ => panic!("unknown value {value:?}"),
            });
        }
        "partitioned" => cookie.partitioned = true,
        _ => panic!("unknown attribute {name:?}"),
    }
}

fn text(escaped: &str) -> String {
    String::from_utf8(unescape(escaped)).expect("UTF-8")
}
