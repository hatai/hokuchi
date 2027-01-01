//! Runs `cases/csrf.tsv` and `cases/csrf_proxies.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns, headers, optional, random_inputs, unescape, write_lines};
use hokuchi::{App, AppOptions, Method, ProxyHeaders, Remote, Request, TrustedProxies, csrf};
use std::net::SocketAddr;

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

fn proxy_app(name: &str) -> App {
    let headers = match name {
        "forwarded" => ProxyHeaders::Forwarded,
        _ => ProxyHeaders::XForwarded {
            proto: false,
            host: true,
        },
    };
    let mut app = App::with_options(AppOptions {
        trusted_proxies: Some(TrustedProxies {
            ranges: vec!["10.0.0.0/8".parse().expect("a valid range")],
            unix: false,
            headers,
        }),
        ..AppOptions::default()
    });
    app.middleware("*", csrf(&[]));
    app.all("/", async |c| c.text("Done"));
    app
}

fn proxy_request(remote: &str, fields: &str) -> Request {
    let mut request = Request::new(Method::Post, "/").expect("a valid target");
    request.headers = headers(fields);
    request.remote = Some(Remote::Tcp(SocketAddr::new(
        remote.parse().expect("an address"),
        50000,
    )));
    request
}

/// Each line has the headers of the proxies, the other side of the connection, the headers of the
/// request, and the status. CSRF compares `Origin` with the host after a trusted proxy replaces it.
const PROXY_CASES: &str = include_str!("../cases/csrf_proxies.tsv");

#[test]
fn shared_csrf_proxy_cases() {
    for line in PROXY_CASES.lines() {
        let [name, remote, fields, status] = columns(line);
        let status = status.parse().expect("a status");
        let response = block_on(proxy_app(name).request(proxy_request(remote, fields)));
        assert_eq!(response.status.code(), status, "{line}");
    }
}

#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_csrf_proxy_cases() {
    const PARTS: [&[u8]; 8] = [
        b"https://",
        b"http://",
        b"example.com",
        b"evil.test",
        b"internal",
        b":443",
        b"null",
        b"/",
    ];
    let inputs: Vec<_> = PROXY_CASES
        .lines()
        .flat_map(|line| {
            let [_, _, fields, _] = columns(line);
            fields
                .split('|')
                .filter_map(|field| field.split_once(": "))
                .map(|(_, value)| unescape(value))
                .collect::<Vec<_>>()
        })
        .collect();
    let mut text = String::new();
    for (i, value) in random_inputs(&inputs, &PARTS).enumerate() {
        if value.contains(&b'|') {
            continue;
        }
        let name = if i % 2 == 0 { "x" } else { "forwarded" };
        let remote = if i % 3 == 0 { "192.0.2.9" } else { "10.0.0.1" };
        let host = if i % 5 == 0 {
            "internal"
        } else {
            "example.com"
        };
        let origin = [b"https://".as_slice(), &value].concat();
        let forwarded = if name == "x" {
            value.clone()
        } else {
            [b"host=".as_slice(), &value].concat()
        };
        let header = if name == "x" {
            "x-forwarded-host"
        } else {
            "forwarded"
        };
        let mut request = Request::new(Method::Post, "/").expect("a valid target");
        if request.headers.append("origin", &origin).is_err()
            || request.headers.append("host", host).is_err()
            || request.headers.append(header, &forwarded).is_err()
        {
            continue;
        }
        request.remote = Some(Remote::Tcp(SocketAddr::new(
            remote.parse().expect("an address"),
            50000,
        )));
        let fields = format!(
            "origin: {}|host: {host}|{header}: {}",
            common::escape(&origin),
            common::escape(&forwarded)
        );
        let status = block_on(proxy_app(name).request(request)).status.code();
        text += &format!("{name}\t{remote}\t{fields}\t{status}\n");
    }
    write_lines("csrf_proxies.tsv", &text);
}
