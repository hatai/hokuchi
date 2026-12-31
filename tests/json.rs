//! Runs `cases/json_*.tsv`, which the Blood tests also run.

mod common;

use common::{
    RANDOM_CASES, Random, block_on, columns, random_inputs, show_on_panic, unescape, write_cases,
};
use hokuchi::{
    App, FromJson, Json, Method, Request, Response, Status, ToJson, from_json, json_object,
    pretty_json, to_json,
};

/// Describes a value as JSON without escapes, or tells where the error is.
fn describe(text: &[u8]) -> Vec<u8> {
    match Json::parse(text) {
        Ok(value) => describe_value(&value).into_bytes(),
        Err(error) => format!("error {}", error.offset()).into_bytes(),
    }
}

fn describe_value(value: &Json) -> String {
    match value {
        Json::Null => "null".into(),
        Json::Bool(value) => value.to_string(),
        Json::Number(number) => number.to_string(),
        Json::String(text) => format!("\"{text}\""),
        Json::Array(items) => {
            let items: Vec<_> = items.iter().map(describe_value).collect();
            format!("[{}]", items.join(","))
        }
        Json::Object(members) => {
            let members = members.iter();
            let members: Vec<_> = members
                .map(|(name, value)| format!("\"{name}\":{}", describe_value(value)))
                .collect();
            format!("{{{}}}", members.join(","))
        }
    }
}

/// Each line has a text, and its value or the offset of the error.
#[test]
fn shared_json_value_cases() {
    for line in include_str!("../cases/json_values.tsv").lines() {
        let [text, expected] = columns(line).map(unescape);
        let found = describe(&text);
        assert_eq!(
            found,
            expected,
            "{line}: {}",
            String::from_utf8_lossy(&found)
        );
    }
}

/// Each line has a value, then the value as an `i64`, as a `u64`, and the bits of the `f64`.
#[test]
fn shared_json_number_cases() {
    for line in include_str!("../cases/json_numbers.tsv").lines() {
        let [text, signed, unsigned, float] = columns(line);
        let value = Json::parse(text).expect("valid JSON");
        let or_dash = |text: Option<String>| text.unwrap_or("-".into());
        let found = [
            or_dash(value.as_i64().map(|value| value.to_string())),
            or_dash(value.as_u64().map(|value| value.to_string())),
            or_dash(
                value
                    .as_f64()
                    .map(|value| format!("{:016x}", value.to_bits())),
            ),
        ];
        assert_eq!(found, [signed, unsigned, float], "{line}");
    }
}

/// Each line has a text, the same value without spaces, and the value with indentation.
#[test]
fn shared_json_encoding_cases() {
    for line in include_str!("../cases/json_encodings.tsv").lines() {
        let [text, compact, indented] = columns(line).map(unescape);
        let value = Json::parse(text).expect("valid JSON");
        let found = value.to_string();
        assert_eq!(found.as_bytes(), compact, "{line}: {found}");
        assert_eq!(Json::parse(&found), Ok(value.clone()), "{line}");
        let found = format!("{value:#}");
        assert_eq!(found.as_bytes(), indented, "{line}: {found}");
        assert_eq!(Json::parse(&found), Ok(value), "{line}");
    }
}

/// Each line has the bits of an `f64`, and its JSON.
#[test]
fn shared_json_float_cases() {
    for line in include_str!("../cases/json_floats.tsv").lines() {
        let [bits, expected] = columns(line);
        let bits = u64::from_str_radix(bits, 16).expect("hex digits");
        let value = Json::from(f64::from_bits(bits));
        assert_eq!(value.to_string(), expected, "{line}");
        let same = Json::parse(expected).expect("valid JSON");
        assert_eq!(same, value, "{line}");
        if let Some(same) = same.as_f64() {
            assert_eq!(same.to_bits(), bits, "{line}");
        }
    }
}

/// The type of `cases/json_objects.tsv`.
#[derive(Debug, PartialEq)]
struct User {
    id: u32,
    name: String,
    admin: bool,
    score: Option<f64>,
    tags: Vec<String>,
    home: Option<Home>,
    extra: Option<Json>,
}

#[derive(Debug, PartialEq)]
struct Home {
    zip: String,
    city: Option<String>,
}

json_object!(User {
    id,
    name,
    admin,
    score,
    tags,
    home,
    extra
});
json_object!(Home { zip, city => "cityName" });

/// Reads a user and writes it, or tells the field and the offset of the error.
fn describe_user(text: &[u8]) -> Vec<u8> {
    let user = match from_json::<User>(text) {
        Ok(user) => to_json(&user),
        Err(error) => format!("error {} {}", error.field().unwrap_or("-"), error.offset()),
    };
    user.into_bytes()
}

/// Each line has a text, and what [`describe_user`] returns for it.
#[test]
fn shared_json_object_cases() {
    for line in include_str!("../cases/json_objects.tsv").lines() {
        let [text, expected] = columns(line).map(unescape);
        let found = describe_user(&text);
        assert_eq!(
            found,
            expected,
            "{line}: {}",
            String::from_utf8_lossy(&found)
        );
    }
}

#[test]
fn rust_types_convert_to_json_and_back() {
    fn check<T: FromJson + ToJson + PartialEq + std::fmt::Debug>(value: T, text: &str) {
        assert_eq!(to_json(&value), text);
        assert_eq!(from_json(text), Ok(value));
    }
    check(true, "true");
    check(false, "false");
    check("a\n".to_owned(), r#""a\n""#);
    check(i8::MIN, "-128");
    check(i16::MIN, "-32768");
    check(i32::MIN, "-2147483648");
    check(i64::MIN, "-9223372036854775808");
    check(-1isize, "-1");
    check(u8::MAX, "255");
    check(u16::MAX, "65535");
    check(u32::MAX, "4294967295");
    check(u64::MAX, "18446744073709551615");
    check(1usize, "1");
    check(0.5, "0.5");
    check(vec![Some(1), None], "[1,null]");
    assert_eq!(to_json(&f64::NAN), "null");
}

#[test]
fn a_type_can_have_only_one_direction() {
    struct Page<'a> {
        title: &'a str,
        words: &'a [&'a str],
    }
    struct Query {
        limit: u8,
        r#type: String,
    }
    json_object!(ToJson for Page<'_> { title, words });
    json_object!(FromJson for Query { limit, r#type });
    let page = Page {
        title: "a",
        words: &["b"],
    };
    assert_eq!(to_json(&page), r#"{"title":"a","words":["b"]}"#);
    let query: Query = from_json(r#"{"limit":7,"type":"b"}"#).expect("valid JSON");
    assert_eq!((query.limit, query.r#type.as_str()), (7, "b"));
}

#[test]
fn an_error_names_its_field() {
    let error = from_json::<User>(r#"{"home": {"zip": 7}}"#).expect_err("a wrong type");
    assert_eq!(
        error.to_string(),
        "invalid JSON: field `zip`: expected a string at byte 17"
    );
}

#[test]
fn rust_values_become_json() {
    for (value, text) in [
        (Json::from(true), "true"),
        (Json::from("a"), r#""a""#),
        (Json::from(String::from("a")), r#""a""#),
        (Json::from(-1), "-1"),
        (Json::from(i64::MIN), "-9223372036854775808"),
        (Json::from(7u32), "7"),
        (Json::from(u64::MAX), "18446744073709551615"),
        (Json::from(7usize), "7"),
    ] {
        assert_eq!(value.to_string(), text);
        assert_eq!(Json::parse(text), Ok(value));
    }
}

#[test]
fn values_have_accessors_for_their_type() {
    let value = Json::parse(r#"{"a": 1, "b": true, "c": "x", "a": 2}"#).expect("valid JSON");
    let get = |name| value.get(name).expect("a value");
    assert_eq!(get("a").as_i64(), Some(2), "the last value counts");
    assert_eq!(get("b").as_bool(), Some(true));
    assert_eq!(get("c").as_str(), Some("x"));
    assert_eq!(value.get("d"), None);
    assert_eq!(get("a").get("a"), None);
    assert_eq!(get("a").as_bool(), None);
    assert_eq!(get("a").as_str(), None);
}

#[test]
fn errors_tell_what_is_missing_and_where() {
    let error = Json::parse("[1 2]").expect_err("a missing comma");
    assert_eq!(
        error.to_string(),
        "invalid JSON: expected `,` or `]` at byte 3"
    );
}

#[test]
#[ignore = "scripts/fuzz-editions.mjs runs it"]
fn write_random_json_cases() {
    const PARTS: [&[u8]; 28] = [
        b"{",
        b"}",
        b"[",
        b"]",
        b",",
        b":",
        b"\"",
        b"\\",
        b" ",
        b"\n",
        b"\t",
        b"\0",
        b"\xff",
        b"\xc3\xa9",
        b"-",
        b".",
        b"0",
        b"9",
        b"e",
        b"E+",
        b"\\u",
        b"\\ud83d",
        b"\\ude00",
        b"null",
        b"true",
        b"false",
        b"\"a\":",
        b"{\"b\":[]}",
    ];
    let cases = include_str!("../cases/json_values.tsv").lines();
    let inputs: Vec<_> = cases.map(|line| unescape(columns::<2>(line)[0])).collect();
    let texts: Vec<_> = random_inputs(&inputs, &PARTS).collect();
    let values = show_on_panic(texts.iter()).map(|text| [text.clone(), describe(text)]);
    write_cases("json_values.tsv", values);

    // The members of the objects are parts too, so that more of the texts have the right fields.
    let cases = include_str!("../cases/json_objects.tsv").lines();
    let inputs: Vec<_> = cases.map(|line| unescape(columns::<2>(line)[0])).collect();
    let mut members = [&PARTS[..], &[b",", br#""id":1,"#, br#""zip":"a","#]].concat();
    members.extend([
        &br#""score":0.5,"#[..],
        br#","tags":["b"]"#,
        br#","home":{"zip":"c"}"#,
    ]);
    let users = random_inputs(&inputs, &members).map(|text| {
        let user = describe_user(&text);
        [text, user]
    });
    write_cases("json_objects.tsv", users);

    let encodings = show_on_panic(texts.iter()).filter_map(|text| {
        let value = Json::parse(text).ok()?;
        let texts = [value.to_string(), format!("{value:#}")];
        let [compact, indented] = texts.map(String::into_bytes);
        Some([text.clone(), compact, indented])
    });
    write_cases("json_encodings.tsv", encodings);

    let app = json_app();
    let target = "/type?pretty&is=application/json";
    let bodies = show_on_panic(texts.iter()).map(|text| {
        let body = post(&app, target, text.clone()).body;
        let [request, status, content_type] =
            [&format!("POST {target}"), "200", "application/json"]
                .map(|column| column.as_bytes().to_vec());
        [request, text.clone(), status, content_type, body]
    });
    write_cases("json_bodies.tsv", bodies);

    let mut random = Random::from_env();
    let floats = (0..RANDOM_CASES).map(|_| {
        // Random bits are mostly very large or very small, so the others are decimals such as prices,
        // and powers of two, whose neighbors have different distances.
        let value = match random.below(3) {
            0 => f64::from_bits(random.bits()),
            1 => f64::from_bits(random.bits() & 0xfff << 52),
            _ => random.below(1 << 30) as f64 / -10f64.powi(random.below(16) as i32),
        };
        let bits = format!("{:016x}", value.to_bits()).into_bytes();
        [bits, Json::from(value).to_string().into_bytes()]
    });
    write_cases("json_floats.tsv", floats);
}

fn json_app() -> App {
    let mut app = App::new();
    app.middleware("*", pretty_json)
        .post("/user", async |mut c| match c.request().json::<User>() {
            Ok(user) => {
                c.status(Status::CREATED);
                c.json(&user)
            }
            Err(error) => {
                c.status(Status::BAD_REQUEST);
                c.text(error.field().unwrap_or("-"))
            }
        })
        .post("/value", async |c| c.json(&c.request().json::<Json>()?))
        .post("/text", async |mut c| {
            let body = String::from_utf8(c.take_body())?;
            c.json_text(body)
        })
        .post("/type", async |mut c| {
            let mut response = Response::new(Status::OK);
            let content_type = c.request().query("is").unwrap_or_default().into_owned();
            response.headers.set("content-type", content_type)?;
            response.body = c.take_body();
            Ok(response)
        })
        .post("/none", async |mut c| {
            let mut response = Response::new(Status::OK);
            response.body = c.take_body();
            Ok(response)
        });
    app
}

fn post(app: &App, target: &str, body: Vec<u8>) -> Response {
    let mut request = Request::new(Method::Post, target).expect("a valid target");
    request.body = body;
    block_on(app.request(request))
}

/// Each line has a request, its body, and the status, the content type and the body of the response.
#[test]
fn shared_json_body_cases() {
    let app = json_app();
    for line in include_str!("../cases/json_bodies.tsv").lines() {
        let [request, body, status, content_type, expected] = columns(line);
        let target = request.strip_prefix("POST ").expect("a POST request");
        let response = post(&app, target, unescape(body));
        assert_eq!(response.status.code().to_string(), status, "{line}");
        let found = response.headers.get("content-type").unwrap_or_default();
        assert_eq!(found, unescape(content_type), "{line}");
        let found = String::from_utf8_lossy(&response.body);
        assert_eq!(found.as_bytes(), unescape(expected), "{line}: {found}");
    }
}

/// The text has `items` zeros and a string of `letters` in 128 arrays, and `blanks` after them.
fn nested_json(items: usize, letters: usize, blanks: usize) -> Vec<u8> {
    let [open, close] = ["[", "]"].map(|bracket| bracket.repeat(128));
    let string = "a".repeat(letters);
    let items = ",0".repeat(items);
    format!("{open}\"{string}\"{items}{close}{}", " ".repeat(blanks)).into_bytes()
}

#[test]
fn a_body_that_would_become_much_longer_is_not_indented() {
    let app = json_app();
    let text = nested_json(300, 26, 537);
    let limit = text.len() * 32 + 65_536;
    assert_eq!(post(&app, "/text?pretty", text).body.len(), limit);
    let too_long = nested_json(300, 27, 536);
    let response = post(&app, "/text?pretty", too_long.clone());
    assert_eq!(response.body, too_long);
}

#[test]
fn a_body_with_indentation_loses_the_headers_of_the_old_one() {
    let mut app = App::new();
    app.middleware("*", pretty_json).get("/", async |c| {
        let mut response = c.json_text("[1]")?;
        response.headers.set("content-length", "3")?;
        for name in ["content-digest", "repr-digest", "etag"] {
            response.headers.set(name, "old")?;
        }
        Ok(response)
    });
    for (target, length, digest) in [("/", "3", Some(&b"old"[..])), ("/?pretty", "7", None)] {
        let request = Request::new(Method::Head, target).expect("a valid target");
        let response = block_on(app.request(request));
        assert_eq!(
            response.headers.get("content-length"),
            Some(length.as_bytes())
        );
        assert_eq!(response.headers.get("content-digest"), digest);
        assert_eq!(response.headers.get("repr-digest"), digest);
        assert_eq!(response.headers.get("etag"), Some(&b"old"[..]));
    }
}

#[test]
fn a_part_of_a_body_gets_no_indentation() {
    let mut app = App::new();
    app.middleware("*", pretty_json).get("/", async |c| {
        let mut response = c.json_text("[1]")?;
        response.headers.set("content-range", "bytes 0-2/3")?;
        Ok(response)
    });
    let request = Request::new(Method::Get, "/?pretty").expect("a valid target");
    assert_eq!(block_on(app.request(request)).body, b"[1]");
}

#[test]
fn a_client_cannot_join_parts_of_a_body_with_its_indented_text() {
    let mut app = App::new();
    app.middleware("*", pretty_json).get("/", async |c| {
        let is_part = c.request().headers.get("range").is_some();
        let mut response = c.json(&is_part)?;
        response.headers.set("accept-ranges", "bytes")?;
        Ok(response)
    });
    for (target, body, accept_ranges) in [("/", "true", Some("bytes")), ("/?pretty", "false", None)]
    {
        let mut request = Request::new(Method::Get, target).expect("a valid target");
        let is_set = request.headers.set("range", "bytes=1-");
        is_set.expect("a valid value");
        let response = block_on(app.request(request));
        assert_eq!(response.body, body.as_bytes(), "{target}");
        let header = response.headers.get("accept-ranges");
        assert_eq!(header, accept_ranges.map(str::as_bytes), "{target}");
    }
}
