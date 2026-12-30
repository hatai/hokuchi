//! Runs `cases/cors.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns, escape, optional, random_inputs, unescape, write_lines};
use hokuchi::{App, Cors, Error, Method, Request, Response, cors};

fn app_for(name: &str) -> App {
    let options = match name {
        "any" => Cors::any_origin(),
        "list" => Cors::origins(["https://example.com", "http://localhost:5173"]),
        "empty" => Cors::origins::<&str>([]),
        _ => {
            let mut options = Cors::origins_with_credentials(["https://example.com"]);
            options.methods = vec![Method::Get, "PURGE".parse().expect("a valid method")];
            options.headers = vec!["content-type".into(), "x-a".into()];
            options.exposed_headers = vec!["x-b".into(), "x-c".into()];
            options.max_age = Some(600);
            options
        }
    };
    let mut app = App::new();
    app.middleware("*", cors(options));
    app.all("/", async |_| Ok(Response::new(hokuchi::Status::OK)));
    app.get("/error", async |_| Err(Error::new("an example")));
    app
}

const HEADERS: [&str; 3] = [
    "origin",
    "access-control-request-method",
    "access-control-request-headers",
];

/// Returns the status and the headers of the response, or `None` if a header cannot have a value.
fn answer(app: &App, method: Method, values: [Option<&[u8]>; 3]) -> Option<String> {
    let mut request = Request::new(method, "/").expect("a valid target");
    for (name, value) in HEADERS.into_iter().zip(values) {
        if let Some(value) = value {
            request.headers.append(name, value).ok()?;
        }
    }
    let response = block_on(app.request(request));
    let headers = response.headers.iter();
    let headers = headers.map(|(name, value)| match value {
        b"" => format!("{name}: "),
        _ => format!("{name}: {}", escape(value)),
    });
    let headers = headers.collect::<Vec<_>>().join("|");
    let headers = if headers.is_empty() { "-" } else { &headers };
    Some(format!("{}\t{headers}", response.status.code()))
}

/// Each line has the options, the method, the three headers of the request, the status, and the headers
/// of the response. `-` means none.
const CASES: &str = include_str!("../cases/cors.tsv");

#[test]
fn shared_cors_cases() {
    for line in CASES.lines() {
        let [
            options,
            method,
            origin,
            asked_method,
            asked_headers,
            status,
            headers,
        ] = columns(line);
        let values = [origin, asked_method, asked_headers]
            .map(|value| (value != "-").then(|| unescape(value)));
        let method = method.parse().expect("a valid method");
        let values = values.each_ref().map(Option::as_deref);
        let answer = answer(&app_for(options), method, values).expect("valid headers");
        assert_eq!(answer, format!("{status}\t{headers}"), "{line}");
    }
}

#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_cors_cases() {
    const PARTS: [&[u8]; 9] = [
        b"https://example.com",
        b"http://localhost:5173",
        b",",
        b" ",
        b"/",
        b"*",
        b"x-a",
        b"\t",
        b"\xff",
    ];
    let inputs = CASES.lines().flat_map(|line| {
        let line = columns::<7>(line);
        [unescape(line[2]), unescape(line[4])]
    });
    let inputs: Vec<_> = inputs.collect();
    let apps = ["any", "list", "full"].map(|name| (name, app_for(name)));
    let mut apps = apps.iter().cycle();
    let mut text = String::new();
    for value in random_inputs(&inputs, &PARTS) {
        let (name, app) = apps.next().expect("an app");
        let parts = value.split_at(value.len() / 2);
        for [origin, asked] in [
            [&value[..], b"x-a"],
            [parts.0, parts.1],
            [b"https://example.com", &value],
        ] {
            let values = [Some(origin), Some(&b"PUT"[..]), Some(asked)];
            if let Some(answer) = answer(app, Method::Options, values) {
                let [origin, _, asked] = values.map(optional);
                text += &format!("{name}\tOPTIONS\t{origin}\tPUT\t{asked}\t{answer}\n");
            }
        }
    }
    write_lines("cors.tsv", &text);
}

#[test]
fn an_error_gets_the_headers_too() {
    let request = Request::new(Method::Get, "/error").expect("a valid target");
    let response = block_on(app_for("any").request(request));
    assert_eq!(response.status.code(), 500);
    let origin = response.headers.get("access-control-allow-origin");
    assert_eq!(origin, Some(&b"*"[..]));
}

#[test]
fn an_invalid_header_name_is_an_error() {
    for is_exposed in [false, true] {
        let mut options = Cors::any_origin();
        let names = if is_exposed {
            &mut options.exposed_headers
        } else {
            &mut options.headers
        };
        *names = vec!["x-a".into(), "x\"a".into()];
        let mut app: App = App::new();
        app.middleware("*", cors(options));
        app.get("/", async |c| c.text("not reached"));
        let get = || Request::new(Method::Get, "/").expect("a valid target");
        assert_eq!(block_on(app.request(get())).status.code(), 500);
        app.on_error(async |error, c| c.text(error.to_string()));
        let body = block_on(app.request(get())).body;
        assert_eq!(str::from_utf8(&body), Ok("invalid header name \"x\"a\""));
    }
}
