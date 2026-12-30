//! Runs `cases/allow.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns, wrap};
use hokuchi::{App, Method, Request, Response, method_not_allowed};

fn example_app(name: &str) -> App {
    let mut items = App::new();
    if name == "only" {
        items.middleware("*", method_not_allowed);
    }
    items.get("/items", async |c| c.text("items"));
    let mut admin = App::new();
    admin.delete("/posts", async |c| c.text("deleted"));

    let mut app = App::new();
    if name == "allow" {
        app.middleware("*", async |c, next| Ok(wrap("m", next.run(c).await)));
        app.middleware("*", method_not_allowed);
        app.middleware("*", async |c, next| {
            let headers = &c.request().headers;
            if headers.get("access-control-request-method").is_some() {
                return c.text("preflight");
            }
            Ok(next.run(c).await)
        });
    }
    let purge: Method = "PURGE".parse().expect("a method");
    app.get("/posts", async |c| c.text("posts"))
        .on([Method::Put, purge], ["/users/:id{[0-9]+}"], async |c| {
            c.text("user")
        })
        .on([Method::Head, Method::Put], ["/both"], async |c| {
            c.text("both")
        })
        .on([Method::Get, Method::Head], ["/head"], async |c| {
            c.text("head")
        })
        .on([Method::Options, Method::Delete], ["/own"], async |c| {
            c.text("own")
        })
        .all("/all", async |c| c.text("all"))
        .route("/api", items)
        .host("admin.test", admin);
    app
}

/// Each line has the app, a request, one of its headers, the status, the header `allow`, and the body.
/// `-` means none.
#[test]
fn shared_allow_cases() {
    let apps = ["plain", "allow", "only"].map(|name| (name, example_app(name)));
    for line in include_str!("../cases/allow.tsv").lines() {
        let [name, request, header, status, allow, body] = columns(line);
        let (_, app) = apps.iter().find(|app| app.0 == name).expect("an app");
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let method = method.parse().expect("a method");
        let mut request = Request::new(method, path).expect("a valid path");
        if let Some((name, value)) = header.split_once(": ") {
            request.headers.set(name, value).expect("a valid header");
        }
        let response: Response = block_on(app.request(request));
        assert_eq!(response.status.code().to_string(), status, "{line}");
        let found = response.headers.get("allow").unwrap_or(b"-");
        assert_eq!(String::from_utf8_lossy(found), allow, "{line}");
        assert_eq!(String::from_utf8_lossy(&response.body), body, "{line}");
    }
}
