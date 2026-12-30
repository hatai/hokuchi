//! Runs `cases/cookies.tsv` and `cases/set_cookies.tsv`, which the Blood tests also run.

mod common;

use common::{
    RANDOM_CASES, Random, columns, escape, optional, random_inputs, show_on_panic, unescape,
    write_lines,
};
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
        let cookie = read_cookie([name, value, attributes]);
        let found = describe(|response| response.set_cookie(&cookie));
        assert_eq!(found, set, "{line}");
        let found = describe(|response| response.delete_cookie(&cookie));
        assert_eq!(found, deleted, "{line}");
    }
}

fn read_cookie([name, value, attributes]: [&str; 3]) -> Cookie {
    let mut cookie = Cookie::new(text(name), text(value));
    for attribute in attributes.split('|').filter(|attribute| *attribute != "-") {
        set_attribute(&mut cookie, attribute);
    }
    cookie
}

/// Returns the header that a change of a response adds, or the error.
fn describe(change: impl Fn(&mut Response) -> Result<(), InvalidCookie>) -> String {
    let mut response = Response::new(Status::OK);
    if let Err(error) = change(&mut response) {
        assert!(response.headers.is_empty());
        return format!("Invalid{error:?}");
    }
    let header = response.headers.get("set-cookie").expect("a header");
    String::from_utf8(header.to_vec()).expect("UTF-8")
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

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "scripts/fuzz-editions.mjs runs it"]
fn write_random_cookie_cases() {
    const PARTS: [&[u8]; 20] = [
        b";",
        b"; ",
        b"=",
        b"\"",
        b",",
        b" ",
        b"\t",
        b"\x0c",
        b"\r\n",
        b"\\",
        b"/",
        b"|",
        b"a",
        b"a=1",
        b"__Host-",
        b"__secure-",
        b"%41",
        b"\x7f",
        b"\xc3\xa9",
        b"\xff",
    ];
    let mut random = Random::from_env();
    let headers = include_str!("../cases/cookies.tsv").lines();
    let headers: Vec<_> = headers
        .map(|line| unescape(columns::<3>(line)[0]))
        .collect();
    let cookies = random_inputs(&headers, &PARTS).filter_map(|headers| {
        let headers = headers.split(|byte| *byte == b'|');
        let headers: Vec<_> = headers.filter(|header| *header != b"-").collect();
        let mut request = Request::new(Method::Get, "/").expect("a valid target");
        for header in &headers {
            request.headers.append("cookie", header).ok()?;
        }
        let name = random.pick(&["a", "b", "", " a", "a=b", "__Host-id", "\"", "\u{e9}"]);
        let value = optional(request.cookie(name).map(str::as_bytes));
        let headers: Vec<_> = headers.iter().map(|header| escape(header)).collect();
        let headers = if headers.is_empty() {
            "-".to_owned()
        } else {
            headers.join("|")
        };
        Some(format!("{headers}\t{}\t{value}\n", escape(name.as_bytes())))
    });
    write_lines("cookies.tsv", &cookies.collect::<String>());

    let [names, values, paths, domains] = [
        &["a", "__Host-id", "__host-id", "__Secure-id", "__SECURE-"][..],
        &["1", "", "a=b", "0123456789abcdef"],
        &["/", "/admin", "/a%20b,c", "admin"],
        &["example.com", ".example.com", ""],
    ]
    .map(|texts| {
        texts
            .iter()
            .map(|text| text.as_bytes().to_vec())
            .collect::<Vec<_>>()
    });
    // Most changes make a text invalid, so half of the texts stay as they are.
    let text = |random: &mut Random, inputs: &[Vec<u8>]| match random.below(2) {
        0 => escape(&inputs[random.below(inputs.len())]),
        _ => loop {
            let text = random.change(inputs, &PARTS);
            if str::from_utf8(&text).is_ok() && !text.contains(&b'|') {
                break escape(&text);
            }
        },
    };
    let mut line = || {
        let mut attributes = Vec::new();
        for attribute in 0..9 {
            if random.below(3) != 0 {
                continue;
            }
            attributes.push(match attribute {
                0 => "no-path".to_owned(),
                1 => format!("path={}", text(&mut random, &paths)),
                2 => format!("domain={}", text(&mut random, &domains)),
                3 => format!("max-age={}", random.bits() >> random.below(64)),
                4 => format!(
                    "expires={}",
                    random.below(20_000_000_000) as i64 - 12_000_000_000
                ),
                5 => "secure".to_owned(),
                6 => "http-only".to_owned(),
                7 => format!("same-site={}", random.pick(&["strict", "lax", "none"])),
                _ => "partitioned".to_owned(),
            });
        }
        let attributes = if attributes.is_empty() {
            "-".to_owned()
        } else {
            attributes.join("|")
        };
        let name = text(&mut random, &names);
        format!("{name}\t{}\t{attributes}", text(&mut random, &values))
    };
    let cookies = show_on_panic((0..RANDOM_CASES).map(|_| line())).map(|line| {
        let cookie = read_cookie(columns(&line));
        let set = describe(|response| response.set_cookie(&cookie));
        let deleted = describe(|response| response.delete_cookie(&cookie));
        format!("{line}\t{set}\t{deleted}\n")
    });
    write_lines("set_cookies.tsv", &cookies.collect::<String>());
}
