//! Runs `cases/csrf.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns, optional, random_inputs, unescape, write_lines};
use hokuchi::{App, Method, Request, csrf};

const HEADERS: [&str; 3] = ["origin", "sec-fetch-site", "host"];

fn app_for(name: &str) -> App {
    let mut app = App::new();
    app.middleware(
        "*",
        match name {
            "list" => csrf(&["https://admin.example.com", "http://localhost:5173"]),
            _ => csrf(&[]),
        },
    );
    app.all("/", async |c| c.text("Done"));
    app
}

/// Returns the status, or `None` if a header cannot have a value.
fn answer(app: &App, method: Method, values: [Option<&[u8]>; 3]) -> Option<u16> {
    let mut request = Request::new(method, "/").expect("a valid target");
    for (name, value) in HEADERS.into_iter().zip(values) {
        if let Some(value) = value {
            request.headers.append(name, value).ok()?;
        }
    }
    Some(block_on(app.request(request)).status.code())
}

/// Each line has the trusted origins, the method, the three headers of the request, and the status. `-`
/// means none.
const CASES: &str = include_str!("../cases/csrf.tsv");

#[test]
fn shared_csrf_cases() {
    for line in CASES.lines() {
        let [name, method, origin, site, host, status] = columns(line);
        let values = [origin, site, host].map(|value| (value != "-").then(|| unescape(value)));
        let method = method.parse().expect("a valid method");
        let status = status.parse().expect("a status");
        let answer = answer(
            &app_for(name),
            method,
            values.each_ref().map(Option::as_deref),
        );
        assert_eq!(answer, Some(status), "{line}");
    }
}

#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_csrf_cases() {
    const PARTS: [&[u8]; 8] = [
        b"https://",
        b"http://",
        b"example.com",
        b"admin.",
        b":443",
        b"null",
        b"/",
        b"\xff",
    ];
    let inputs = CASES.lines().flat_map(|line| {
        let line = columns::<6>(line);
        [unescape(line[2]), unescape(line[3])]
    });
    let inputs: Vec<_> = inputs.collect();
    let apps = ["none", "list"].map(|name| (name, app_for(name)));
    let mut apps = apps.iter().cycle();
    let mut text = String::new();
    for value in random_inputs(&inputs, &PARTS) {
        let (name, app) = apps.next().expect("an app");
        let host = value.strip_prefix(b"https://").unwrap_or(&value);
        for values in [
            [Some(&value[..]), None, Some(&b"example.com"[..])],
            [Some(&value), None, Some(host)],
            [Some(b"https://example.com"), Some(&value), None],
        ] {
            if let Some(status) = answer(app, Method::Post, values) {
                let [origin, site, host] = values.map(optional);
                text += &format!("{name}\tPOST\t{origin}\t{site}\t{host}\t{status}\n");
            }
        }
    }
    write_lines("csrf.tsv", &text);
}

#[test]
fn an_error_handler_can_answer_the_refusal() {
    let mut app: App = app_for("none");
    app.on_error(async |error, c| {
        assert_eq!(c.request().method, Method::Post);
        c.text(format!("Sorry: {error}"))
    });
    let mut request = Request::new(Method::Post, "/").expect("a valid target");
    let site = request.headers.append("sec-fetch-site", "cross-site");
    site.expect("a valid value");
    let response = block_on(app.request(request));
    assert_eq!(response.status.code(), 403);
    assert_eq!(str::from_utf8(&response.body), Ok("Sorry: Forbidden"));
}
