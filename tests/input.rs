//! Runs `cases/input.tsv`, `cases/input_bodies.tsv` and `cases/input_values.tsv`, which the Blood tests also run.

mod common;

use common::{Random, block_on, columns, escape, optional, random_inputs, unescape, write_lines};
use hokuchi::{
    App, Error, FromJson, FromText, Input, InputSource, InvalidInput, InvalidJson, JsonReader,
    Method, Request, Response, Status, ToJson, to_json,
};

struct Item {
    id: u32,
    slug: Option<String>,
    page: Option<u8>,
    is_strict: bool,
    rate: f64,
}

fn read_item(input: &mut Input<'_>) -> Option<Item> {
    let id = input.param("id");
    let slug = input.param("slug");
    let page = input.query("page");
    let is_strict = input.query("strict");
    let rate = input.header("x-rate");
    Some(Item {
        id: id?,
        slug: slug?,
        page: page?,
        is_strict: is_strict?,
        rate: rate?,
    })
}

fn not_found(errors: &[InvalidInput]) -> Error {
    let source = if errors[0].source == InputSource::Path {
        "path"
    } else {
        "other"
    };
    let message = format!("{} wrong: {source} {}", errors.len(), errors[0].name);
    Error::http(Status::NOT_FOUND, message)
}

fn app() -> App {
    let mut app = App::new();
    app.get("/items/:id/:slug?", async |c| {
        let item = c.valid(read_item)?;
        let slug = item.slug.unwrap_or("none".into());
        let page = item.page.map_or("none".into(), |page| page.to_string());
        let rate = to_json(&item.rate);
        c.text(format!(
            "{} {slug} {page} {} {rate}",
            item.id, item.is_strict
        ))
    });
    app.get("/limit", async |c| {
        let limit = c.valid(|input| {
            let limit = input.query::<i16>("limit")?;
            if limit > 100 {
                input.refuse(InputSource::Query, "limit", "at most 100");
            }
            Some(limit)
        })?;
        c.text(limit.to_string())
    });
    app.get("/nothing", async |c| c.text(c.valid(|_| None::<String>)?));
    app.get("/own/:id", async |c| {
        let id = c.valid_or(|input| input.param::<u8>("id"), |errors| not_found(&errors))?;
        c.text(format!(
            "{id} of {} ({})",
            c.request().path(),
            c.param("id").unwrap_or_default()
        ))
    });
    app
}

/// A type with a value of its own for a request that does not have it.
struct Size(u8);

impl FromText for Size {
    fn expected() -> String {
        u8::expected()
    }

    fn from_text(text: &str) -> Option<Self> {
        u8::from_text(text).map(Self)
    }

    fn missing() -> Option<Self> {
        Some(Self(20))
    }
}

impl FromJson for Size {
    fn read_json(reader: &mut JsonReader<'_>) -> Result<Self, InvalidJson> {
        u8::read_json(reader).map(Self)
    }
}

fn body_app() -> App {
    let mut app = App::new();
    app.post("/size", async |c| {
        let (Size(size), names) = c.valid(|input| {
            let size = input.json("size");
            let names = input.json_as::<Option<Vec<String>>>("names", "a list of texts");
            Some((size?, names?))
        })?;
        c.text(format!("{size} {}", names.map_or(0, |names| names.len())))
    });
    app.post("/form", async |c| {
        let (name, age) = c.valid(|input| {
            let name = input.form::<String>("name");
            let age = input.form::<Option<u8>>("age");
            Some((name?, age?))
        })?;
        c.text(format!(
            "{name} {}",
            age.map_or("none".into(), |age| age.to_string())
        ))
    });
    app.post("/json", async |c| {
        let (name, age, tags) = c.valid(|input| {
            let name = input.json::<String>("name");
            let age = input.json::<Option<u8>>("age");
            let tags = input.json_as::<Vec<String>>("tags", "a list of texts");
            Some((name?, age?, tags?))
        })?;
        let age = age.map_or("none".into(), |age| age.to_string());
        c.text(format!("{name} {age} {}", tags.len()))
    });
    app
}

/// `None` as the type means no header `Content-Type`.
fn answer_body(path: &str, content_type: Option<&[u8]>, body: Vec<u8>) -> Response {
    let mut request = Request::new(Method::Post, path).expect("a valid target");
    if let Some(content_type) = content_type {
        let header = request.headers.append("content-type", content_type);
        header.expect("a valid header");
    }
    request.body = body;
    block_on(body_app().request(request))
}

/// Each line has a path, the `Content-Type`, a body, the status, and the body of the response. `-` means no
/// `Content-Type`.
#[test]
fn shared_input_body_cases() {
    for line in include_str!("../cases/input_bodies.tsv").lines() {
        let [path, content_type, sent, status, body] = columns(line);
        let content_type = Some(content_type.as_bytes()).filter(|name| name != b"-");
        let response = answer_body(path, content_type, unescape(sent));
        assert_eq!(response.status.code().to_string(), status, "{line}");
        assert_eq!(escape(&response.body), body, "{line}");
    }
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "scripts/fuzz-editions.mjs runs it"]
fn write_random_input_body_cases() {
    const PARTS: [&[u8]; 24] = [
        b"{",
        b"}",
        b"[",
        b"]",
        b",",
        b":",
        b"\"",
        b"\\",
        b"\\u0061",
        b"null",
        b"\"name\"",
        b"\"age\":",
        b"\"tags\":[]",
        b"1",
        b"-",
        b"\"a\"",
        b" ",
        b"\n",
        b"\xff",
        b"&",
        b"=",
        b"%41",
        b"age=",
        b"name=a",
    ];
    let lines = include_str!("../cases/input_bodies.tsv")
        .lines()
        .map(columns::<5>);
    let (forms, objects): (Vec<_>, Vec<_>) = lines.partition(|line| line[0] == "/form");
    let mut text = String::new();
    for (path, lines) in [("/form", forms), ("/json", objects)] {
        let content_type = "application/x-www-form-urlencoded";
        let bodies: Vec<_> = lines.iter().map(|line| unescape(line[2])).collect();
        for body in random_inputs(&bodies, &PARTS) {
            let sent = escape(&body);
            let response = answer_body(path, Some(content_type.as_bytes()), body);
            let status = response.status.code();
            let answer = escape(&response.body);
            text += &format!("{path}\t{content_type}\t{sent}\t{status}\t{answer}\n");
        }
    }
    write_lines("input_bodies.tsv", &text);
}

/// Returns `None` if the target or a header is invalid.
fn answer(target: &[u8], headers: &[&[u8]]) -> Option<Response> {
    let target = String::from_utf8(target.into()).ok()?;
    let mut request = Request::new(Method::Get, target).ok()?;
    for header in headers {
        let name_len = header.windows(2).position(|part| part == b": ")?;
        let name = str::from_utf8(&header[..name_len]).ok()?;
        request.headers.append(name, &header[name_len + 2..]).ok()?;
    }
    Some(block_on(app().request(request)))
}

/// Each line has a target, the headers with a `|` between them, the status, and the body.
#[test]
fn shared_input_cases() {
    for line in include_str!("../cases/input.tsv").lines() {
        let [target, sent, status, body] = columns(line);
        let sent: Vec<_> = sent
            .split('|')
            .filter(|header| *header != "-")
            .map(unescape)
            .collect();
        let sent: Vec<_> = sent.iter().map(Vec::as_slice).collect();
        let response = answer(&unescape(target), &sent).expect("a valid request");
        assert_eq!(response.status.code().to_string(), status, "{line}");
        assert_eq!(escape(&response.body), body, "{line}");
    }
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "scripts/fuzz-editions.mjs runs it"]
fn write_random_input_cases() {
    const PARTS: [&[u8]; 20] = [
        b"/",
        b"?",
        b"&",
        b"=",
        b"%",
        b"%31",
        b"+",
        b"-",
        b"1",
        b"256",
        b"page=",
        b"page=2",
        b"strict=true",
        b"strict=",
        b"limit=9",
        b"x-rate: 1.5",
        b"x-rate: ",
        b"|",
        b" ",
        b"\xff",
    ];
    let lines = include_str!("../cases/input.tsv").lines().map(columns::<4>);
    let requests: Vec<_> = lines
        .map(|line| unescape(&format!("{}\t{}", line[0], line[1])))
        .collect();
    let mut text = String::new();
    for request in random_inputs(&requests, &PARTS) {
        let mut columns = request.splitn(2, |byte| *byte == b'\t');
        let (Some(target), Some(sent)) = (columns.next(), columns.next()) else {
            continue;
        };
        let sent: Vec<_> = sent
            .split(|byte| *byte == b'|')
            .filter(|header| *header != b"-")
            .collect();
        let Some(response) = answer(target, &sent) else {
            continue;
        };
        let sent: Vec<_> = sent.into_iter().map(escape).collect();
        let sent = if sent.is_empty() {
            "-".into()
        } else {
            sent.join("|")
        };
        let status = response.status.code();
        text += &format!(
            "{}\t{sent}\t{status}\t{}\n",
            escape(target),
            escape(&response.body)
        );
    }
    write_lines("input.tsv", &text);
}

/// Returns the value as JSON or text, `none` for a missing one, and what the type expects for a wrong one.
fn read(kind: &str, text: Option<&[u8]>) -> String {
    fn refused<T: FromText>() -> String {
        format!("expected {}", T::expected())
    }
    fn json<T: FromText + ToJson>(text: Option<&str>) -> String {
        let value = text.map_or_else(T::missing, T::from_text);
        value.map_or_else(refused::<T>, |value| match to_json(&value) {
            json if json == "null" => "none".into(),
            json => json,
        })
    }
    fn plain(value: Option<String>) -> String {
        value.map_or_else(refused::<String>, |value| optional(Some(value.as_bytes())))
    }

    let text = text.map(|text| str::from_utf8(text).expect("UTF-8"));
    match kind {
        "bool" => json::<bool>(text),
        "u8" => json::<u8>(text),
        "u16" => json::<u16>(text),
        "u32" => json::<u32>(text),
        "u64" => json::<u64>(text),
        "i8" => json::<i8>(text),
        "i16" => json::<i16>(text),
        "i32" => json::<i32>(text),
        "i64" => json::<i64>(text),
        "f64" => json::<f64>(text),
        "u8?" => json::<Option<u8>>(text),
        "bool?" => json::<Option<bool>>(text),
        "text" => plain(text.map_or_else(<String as FromText>::missing, String::from_text)),
        "text?" => match text.map_or_else(<Option<String> as FromText>::missing, Option::from_text)
        {
            Some(None) => "none".into(),
            value => plain(value.flatten()),
        },
        _ => panic!("unknown type {kind:?}"),
    }
}

/// Each line has a type, a text, and its value, or what the type expects. `-` means no text, and `none` is
/// the empty value of an optional type, whose name ends with a `?`.
#[test]
fn shared_input_value_cases() {
    for line in include_str!("../cases/input_values.tsv").lines() {
        let [kind, text, expected] = columns(line);
        let text = (text != "-").then(|| unescape(text));
        assert_eq!(read(kind, text.as_deref()), expected, "{line}");
    }
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "scripts/fuzz-editions.mjs runs it"]
fn write_random_input_value_cases() {
    const PARTS: [&[u8]; 20] = [
        b"-",
        b"+",
        b".",
        b"e",
        b"E",
        b"0",
        b"1",
        b"9",
        b"255",
        b"65535",
        b"32768",
        b"4294967295",
        b"9223372036854775807",
        b" ",
        b"\t",
        b"\n",
        b"_",
        b"true",
        b"\"",
        b"\xc3\xa9",
    ];
    let lines = include_str!("../cases/input_values.tsv").lines();
    let lines: Vec<[&str; 3]> = lines.map(columns).collect();
    let texts: Vec<_> = lines.iter().map(|line| unescape(line[1])).collect();
    let mut random = Random::from_env();
    let mut text = String::new();
    for input in random_inputs(&texts, &PARTS) {
        if str::from_utf8(&input).is_err() {
            continue;
        }
        let kind = lines[random.below(lines.len())][0];
        let value = read(kind, Some(&input));
        text += &format!("{kind}\t{}\t{value}\n", optional(Some(&input)));
    }
    write_lines("input_values.tsv", &text);
}
