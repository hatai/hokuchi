//! Runs `cases/client_addresses.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns, escape, headers, random_inputs, unescape, write_lines};
use hokuchi::{
    App, AppOptions, Context, Method, ProxyHeaders, Remote, Request, Response, TrustedProxies,
};
use std::net::SocketAddr;

fn app_for(name: &str) -> App {
    let headers = match name {
        "forwarded" | "unix-forwarded" => ProxyHeaders::Forwarded,
        name => ProxyHeaders::XForwarded {
            proto: name != "for",
            host: name != "for",
        },
    };
    let ranges = ["10.0.0.0/8", "2001:db8::/32"].map(|range| range.parse().expect("valid"));
    let proxies = TrustedProxies {
        ranges: ranges.to_vec(),
        unix: name.starts_with("unix"),
        headers,
    };
    let mut app = App::with_options(AppOptions {
        trusted_proxies: (name != "none").then_some(proxies),
        ..AppOptions::default()
    });
    app.get("/", show);
    app
}

/// Shows the address, the protocol and the host.
async fn show(c: Context) -> hokuchi::Result {
    let request = c.request();
    let client = request.client_ip();
    let client = client.map_or("-".into(), |client| client.to_string());
    let protocol = if request.is_https() { "https" } else { "http" };
    let host = request.headers.get("host").unwrap_or(b"-");
    let mut response = Response::text(format!("{client} {protocol} "));
    response.body.extend_from_slice(host);
    Ok(response)
}

fn request(remote: &str, headers: hokuchi::Headers) -> Request {
    request_to("/", remote, headers)
}

fn request_to(target: &str, remote: &str, headers: hokuchi::Headers) -> Request {
    let mut request = Request::new(Method::Get, target).expect("a valid target");
    request.headers = headers;
    request.remote = match remote {
        "-" => None,
        "unix" => Some(Remote::Unix),
        ip => Some(Remote::Tcp(SocketAddr::new(
            ip.parse().expect("an address"),
            50000,
        ))),
    };
    request
}

fn answer(app: &App, request: Request) -> String {
    escape(&block_on(app.request(request)).body)
}

/// Each line has the app, the other side of the connection, the headers, and what the handler sees: the
/// address of the client, the protocol, and the host. `-` means none.
const CASES: &str = include_str!("../cases/client_addresses.tsv");

#[test]
fn shared_client_address_cases() {
    for line in CASES.lines() {
        let [name, remote, fields, expected] = columns(line);
        let request = request(remote, headers(fields));
        let expected = escape(&unescape(expected));
        assert_eq!(answer(&app_for(name), request), expected, "{line}");
    }
}

#[test]
fn the_new_host_decides_the_route() {
    let mut inner = App::new();
    inner.get("/", async |c| c.text("inside"));
    let proxies = TrustedProxies {
        ranges: vec!["10.0.0.1".parse().expect("a valid range")],
        unix: false,
        headers: ProxyHeaders::Forwarded,
    };
    let mut app = App::with_options(AppOptions {
        allowed_hosts: vec!["a.test".into()],
        trusted_proxies: Some(proxies),
        ..AppOptions::default()
    });
    app.host("a.test", inner);
    let fields = "host: b.test|forwarded: for=192.0.2.7;host=a.test";
    assert_eq!(answer(&app, request("10.0.0.1", headers(fields))), "inside");
    let other = answer(&app, request("10.0.0.2", headers(fields)));
    assert_eq!(other, "400 Bad Request");
}

#[test]
fn the_outer_app_decides_for_a_mounted_one() {
    for (outer, inner, expected) in [
        ("for", "none", "192.0.2.7 http -"),
        ("none", "for", "10.0.0.1 http -"),
    ] {
        let mut app = app_for(outer);
        app.route("/inner", app_for(inner));
        let fields = headers("x-forwarded-for: 192.0.2.7");
        let inner = request_to("/inner", "10.0.0.1", fields);
        assert_eq!(answer(&app, inner), expected);
    }
}

/// An error handler gets a copy of the request.
#[test]
fn an_error_handler_sees_the_same_client() {
    let mut app = app_for("for");
    app.get("/fail", async |_| Err(hokuchi::Error::new("failed")));
    app.on_error(async |_, c| show(c).await);
    let request = request_to("/fail", "10.0.0.1", headers("x-forwarded-for: 192.0.2.7"));
    assert_eq!(answer(&app, request), "192.0.2.7 http -");
}

#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_client_address_cases() {
    const PARTS: [&[u8]; 24] = [
        b",",
        b";",
        b"=",
        b"\"",
        b"\\",
        b" ",
        b"\t",
        b":",
        b"[",
        b"]",
        b"for=",
        b"proto=https",
        b"host=a.test",
        b"10.0.0.2",
        b"192.0.2.7",
        b"::ffff:",
        b"2001:db8::1",
        b"[2001:db9::1]:80",
        b":80",
        b"0",
        b"%",
        b"x=",
        b"\xff",
        b"unknown",
    ];
    let mut text = String::new();
    for (name, header) in [("x", "x-forwarded-for"), ("forwarded", "forwarded")] {
        let app = app_for(name);
        let values = CASES.lines().filter_map(|line| {
            let [_, _, fields, _] = columns(line);
            let mut fields = fields.split('|').filter_map(|field| field.split_once(": "));
            let (_, value) = fields.find(|(name, _)| *name == header)?;
            Some(unescape(value))
        });
        let values: Vec<_> = values.collect();
        for (i, value) in random_inputs(&values, &PARTS).enumerate() {
            // Most random hosts are refused, which hides what the other headers do.
            let fields = match name {
                "x" if i % 2 == 0 => vec![header, "x-forwarded-proto"],
                "x" => vec![header, "x-forwarded-proto", "x-forwarded-host"],
                _ => vec![header],
            };
            let mut headers = hokuchi::Headers::new();
            let mut fields = fields.iter();
            if value.contains(&b'|') || !fields.all(|field| headers.append(field, &value).is_ok()) {
                continue;
            }
            let shown: Vec<_> = headers
                .iter()
                .map(|(name, value)| format!("{name}: {}", escape(value)))
                .collect();
            let shown = shown.join("|");
            let answer = answer(&app, request("10.0.0.1", headers));
            text += &format!("{name}\t10.0.0.1\t{shown}\t{answer}\n");
        }
    }
    write_lines("client_addresses.tsv", &text);
}
