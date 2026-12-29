//! Runs `cases/hosts.tsv` and `cases/host_patterns.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns, escape, random_inputs, unescape, wrap, write_lines};
use raden::{App, AppOptions, Method, Request};
use std::panic::catch_unwind;

fn example_app(allowed_hosts: &[&str]) -> App {
    let mut admin = App::new();
    admin
        .middleware("*", async |c, next| Ok(wrap("n", next.run(c).await)))
        .get("/", async |c| c.text("admin"))
        .get("/:id", async |c| {
            c.text(format!("admin {}", c.param("id").unwrap_or_default()))
        })
        .get("/items/:id", async |c| {
            c.text(format!("admin {}", c.param("id").unwrap_or_default()))
        });

    let mut shop = App::new();
    shop.get("/", async |c| {
        c.text(format!("shop {}", c.param("tenant").unwrap_or_default()))
    })
    .get("/items/:id", async |c| {
        let tenant = c.param("tenant").unwrap_or_default();
        c.text(format!("{tenant} {}", c.param("id").unwrap_or_default()))
    });

    let mut any = App::new();
    any.get("/", async |c| c.text("any"));
    let mut local = App::new();
    local.get("/", async |c| c.text("local"));
    let mut mapped = App::new();
    mapped.get("/", async |c| c.text("mapped"));
    let mut inner = App::new();
    inner.get("/", async |c| c.text("nested"));
    let mut nested = App::new();
    nested.host("nested.test", inner);

    let mut app = App::with_options(AppOptions {
        allowed_hosts: allowed_hosts.iter().map(|&host| host.to_owned()).collect(),
        ..AppOptions::default()
    });
    app.middleware("*", async |c, next| Ok(wrap("m", next.run(c).await)))
        .host("admin.Example.com", admin)
        .host(":tenant.example.com", shop)
        .host("*.*.test", any)
        .host("[::1]", local)
        .host("[::ffff:1.2.3.4]", mapped)
        .route("/nested", nested)
        .get("/", async |c| c.text("all"))
        .get("/items/:id", async |c| {
            c.text(format!("item {}", c.param("id").unwrap_or_default()))
        });
    app
}

/// Each line has the app, the header `Host`, a path, the status, and the body. `-` means no header.
#[test]
fn shared_host_cases() {
    let open = example_app(&[]);
    let limited = example_app(&["example.com", "*.example.com", "[::1]"]);
    for line in include_str!("../cases/hosts.tsv").lines() {
        let [app, host, path, status, body] = columns(line);
        let app = if app == "open" { &open } else { &limited };
        let expected = Some(format!("{status}\t{body}"));
        assert_eq!(answer(app, host, path), expected, "{line}");
    }
}

/// Returns the status and the body, or `None` if the header is invalid.
fn answer(app: &App, host: &str, path: &str) -> Option<String> {
    let mut request = Request::new(Method::Get, path).expect("a valid path");
    if host != "-" {
        request.headers.set("host", unescape(host)).ok()?;
    }
    let response = block_on(app.request(request));
    let body = String::from_utf8(response.body).expect("UTF-8");
    Some(format!("{}\t{body}", response.status.code()))
}

fn panic_message(run: impl FnOnce() + std::panic::UnwindSafe) -> String {
    let error = catch_unwind(run).err();
    let message = error.and_then(|error| error.downcast::<String>().ok());
    message.map_or("ok".to_owned(), |message| *message)
}

/// Each line has a host name, and the error for an app with the route `/:id`, or `ok`.
#[test]
fn shared_host_pattern_cases() {
    for line in include_str!("../cases/host_patterns.tsv").lines() {
        let [host, expected] = columns(line);
        let host = if host == "\"\"" { "" } else { host };
        assert_eq!(host_error(host), expected, "{line}");
    }
}

fn host_error(host: &str) -> &'static str {
    let message = panic_message(|| {
        let mut other = App::new();
        other.get("/:id", async |c| c.text(""));
        App::new().host(host, other);
    });
    let errors = [
        ("a host name must have only labels", "Host"),
        ("two parameters with the same name", "DuplicateParam"),
    ];
    let error = errors.iter().find(|(text, _)| message.contains(text));
    error.map_or("ok", |(_, name)| name)
}

#[test]
#[ignore = "scripts/fuzz-editions.sh runs it"]
fn write_random_host_cases() {
    const PARTS: [&[u8]; 21] = [
        b".",
        b"..",
        b":",
        b":80",
        b":a",
        b"*",
        b"[",
        b"]",
        b"::1",
        b"::ffff:",
        b"1.2.3.4",
        b"-",
        b"_",
        b"@",
        b"/",
        b" ",
        b"A",
        b"example.com",
        b"\xc3\xa9",
        b"\xff",
        b":id.",
    ];
    let lines: Vec<_> = include_str!("../cases/hosts.tsv")
        .lines()
        .map(columns::<5>)
        .collect();
    let hosts: Vec<_> = lines.iter().map(|line| unescape(line[1])).collect();
    let apps = [
        ("open", example_app(&[])),
        (
            "limited",
            example_app(&["*.example.com", "[::1]", "example.com"]),
        ),
    ];
    let mut text = String::new();
    for (index, host) in random_inputs(&hosts, &PARTS).iter().enumerate() {
        let [name, _, path, ..] = lines[index % lines.len()];
        let (_, app) = apps.iter().find(|app| app.0 == name).expect("an app");
        let host = escape(host);
        if let Some(answer) = answer(app, &host, path) {
            text += &format!("{name}\t{host}\t{path}\t{answer}\n");
        }
    }
    write_lines("hosts.tsv", &text);

    let patterns = include_str!("../cases/host_patterns.tsv").lines();
    let patterns: Vec<_> = patterns.map(|line| columns::<2>(line)[0].into()).collect();
    std::panic::set_hook(Box::new(|_| {}));
    let patterns = random_inputs(&patterns, &PARTS)
        .into_iter()
        .filter_map(|host| {
            let host = String::from_utf8(host)
                .ok()
                .filter(|host| !host.is_empty())?;
            Some(format!("{host}\t{}\n", host_error(&host)))
        });
    let text: String = patterns.collect();
    drop(std::panic::take_hook());
    write_lines("host_patterns.tsv", &text);
}

#[test]
#[should_panic(
    expected = "invalid route pattern \"a.test\": an app for a host name must not contain"
)]
fn a_nested_host_panics() {
    let mut inner = App::new();
    let mut other = App::new();
    other.get("/", async |c| c.text(""));
    inner.host("b.test", other);
    App::new().host("a.test", inner);
}

#[test]
#[should_panic(expected = "\"example.com:80\": a host name must have")]
fn an_invalid_allowed_host_panics() {
    example_app(&["example.com:80"]);
}

#[test]
#[should_panic(expected = "\"/:id\": a route pattern has two parameters")]
fn a_middleware_with_the_parameter_of_the_host_panics() {
    let mut other = App::new();
    other.middleware("/:id", async |c, next| Ok(next.run(c).await));
    App::new().host(":id.test", other);
}

#[test]
fn a_refused_head_request_has_no_body() {
    let app = example_app(&["example.com"]);
    let request = Request::new(Method::Head, "/").expect("a valid path");
    let response = block_on(app.request(request));
    assert_eq!(response.body, b"");
    assert_eq!(response.headers.get("content-length"), Some(&b"15"[..]));
}

#[test]
fn the_list_of_routes_has_the_hosts() {
    let mut other = App::new();
    other
        .middleware("*", async |c, next| Ok(next.run(c).await))
        .get("/", async |c| c.text(""));
    let mut app = App::new();
    let mut local = App::new();
    local.get("/", async |c| c.text(""));
    app.host(":a.test", other)
        .host("[::A]", local)
        .get("/", async |c| c.text(""));
    let hosts: Vec<_> = app.routes().iter().map(|route| route.host).collect();
    assert_eq!(
        hosts,
        [Some(":a.test"), Some(":a.test"), Some("[::A]"), None]
    );
}
