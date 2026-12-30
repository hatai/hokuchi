//! Runs `cases/app.tsv` and `cases/head.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns};
use hokuchi::{App, Error, Method, Request, Response, Status};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn example_app() -> App {
    let mut app = App::new();
    app.get("/", async |c| c.text("home"))
        .get("/users/:id", async |c| {
            c.text(format!("user {}", c.param("id").unwrap_or_default()))
        })
        .post("/users/:id", async |mut c| {
            c.status(Status::CREATED);
            c.json_text(r#"{"id":42}"#)
        })
        .put("/users/:id", async |c| c.html("<p>put</p>"))
        .patch("/users/:id", async |c| c.text("patch"))
        .delete("/users/:id", async |c| c.text("delete"))
        .options("/users/:id", async |c| c.text("options"))
        .all("/all", async |c| c.text(c.request().method.as_str()))
        .get("/search", async |c| {
            c.text(c.request().query("q").unwrap_or_default())
        })
        .get("/fail", async |_| Err(Error::new("secret")))
        .get("/old", async |c| c.redirect("/"))
        .get("/bad-redirect", async |c| c.redirect("/\r\n"))
        .on([Method::Head], ["/head"], async |mut c| {
            c.status(Status::ACCEPTED);
            c.text("head")
        })
        .get("/head", async |c| c.text("get"))
        .on([Method::Head], ["/length"], async |c| {
            let mut response = c.text("")?;
            response.headers.set("content-length", "12345")?;
            Ok(response)
        })
        .get("/empty", async |mut c| {
            c.status(Status::NO_CONTENT);
            c.text("")
        })
        .get("/unchanged", async |mut c| {
            c.status(Status::NOT_MODIFIED);
            c.text("")
        })
        .all("/files/*", async |c| c.text("all"))
        .get("/files/a", async |c| c.text("get"))
        .get("/late/a", async |c| c.text("get"))
        .all("/late/*", async |c| c.text("fallback"))
        .query("/find", async |mut c| {
            let body = String::from_utf8(c.take_body())?;
            c.text(body + "found")
        })
        .on(
            [Method::Put, purge(), Method::Head],
            ["/cache", "/cache/:key"],
            async |c| {
                let method = c.request().method;
                c.text(format!(
                    "{} {}",
                    method.as_str(),
                    c.param("key").unwrap_or("-".into())
                ))
            },
        );
    app
}

fn purge() -> Method {
    "PURGE".parse().expect("a method")
}

fn send(app: &App, method: Method, target: &str) -> Response {
    let request = Request::new(method, target).expect("a valid target");
    block_on(app.request(request))
}

/// Each line has a request, the status, the content type, and the body. `-` means none.
#[test]
fn shared_app_cases() {
    let app = example_app();
    for line in include_str!("../cases/app.tsv").lines() {
        let [request, status, content_type, body] = columns(line);
        let (method, target) = request.split_once(' ').expect("a method and a target");
        let response = send(&app, method.parse().expect("a method"), target);
        assert_eq!(response.status.code().to_string(), status, "{line}");
        let found = response.headers.get("content-type").unwrap_or(b"-");
        assert_eq!(found, content_type.as_bytes(), "{line}");
        let body = if body == "-" { "" } else { body };
        assert_eq!(response.body, body.as_bytes(), "{line}");
    }
}

/// Each line has the target of a `HEAD` request, and the length in the response. `-` means none.
#[test]
fn shared_head_cases() {
    let app = example_app();
    for line in include_str!("../cases/head.tsv").lines() {
        let [target, length] = columns(line);
        let response = send(&app, Method::Head, target);
        assert!(response.body.is_empty(), "{line}");
        let found: Vec<_> = response.headers.get_all("content-length").collect();
        let found = String::from_utf8(found.join(&b"|"[..])).expect("UTF-8");
        assert_eq!(
            if found.is_empty() { "-" } else { &found },
            length,
            "{line}"
        );
    }
    let get = send(&app, Method::Get, "/");
    assert_eq!(get.headers.get("content-length"), None);
}

#[test]
fn not_found_can_be_replaced() {
    let mut app = App::default();
    app.not_found(async |c| c.text(format!("no {}", c.request().path())));
    let response = send(&app, Method::Get, "/x");
    assert_eq!(response.status, Status::NOT_FOUND);
    assert_eq!(response.body, b"no /x");

    app.not_found(async |mut c| {
        c.status(Status::OK);
        c.text("")
    });
    assert_eq!(send(&app, Method::Get, "/x").status, Status::OK);
}

#[test]
fn a_handler_can_wait_and_share_state() {
    let count = Arc::new(AtomicUsize::new(0));
    let state = Arc::clone(&count);
    let mut app = App::new();
    app.post("/count", move |c| {
        let state = Arc::clone(&state);
        async move {
            common::yield_now().await;
            c.text((state.fetch_add(1, Ordering::Relaxed) + 1).to_string())
        }
    });
    send(&app, Method::Post, "/count");
    assert_eq!(send(&app, Method::Post, "/count").body, b"2");
    assert_eq!(count.load(Ordering::Relaxed), 2);
}

#[test]
fn a_context_reads_the_request() {
    let mut app = App::new();
    app.post("/", async |mut c| {
        let body = String::from_utf8(c.take_body())?;
        assert!(c.request().body.is_empty());
        c.text(body)
    });
    let mut request = Request::new(Method::Post, "/").expect("a valid target");
    request.body = b"hi".to_vec();
    assert_eq!(block_on(app.request(request)).body, b"hi");
}

#[test]
#[should_panic(expected = "invalid route pattern \"users\": a route pattern must start with `/`")]
fn an_invalid_pattern_panics() {
    App::new().get("users", async |c| c.text(""));
}

#[test]
fn an_error_keeps_its_message() {
    let error = Error::new("no luck");
    assert_eq!(error.to_string(), "no luck");
    assert!(format!("{error:?}").contains("no luck"));
    assert_eq!(
        Error::from(std::fmt::Error).to_string(),
        std::fmt::Error.to_string()
    );
}

#[test]
fn an_app_and_its_requests_can_move_between_threads() {
    fn check(_: impl Send) {}
    let app = example_app();
    check(app.request(Request::new(Method::Get, "/").expect("a valid target")));
    assert!(format!("{app:?}").starts_with("App"));
    check(app);
}

#[test]
fn an_invalid_pattern_in_a_list_adds_no_route() {
    let mut app = App::new();
    let add = std::panic::AssertUnwindSafe(|| {
        app.on([Method::Get, Method::Put], ["/a", "b"], async |c| {
            c.text("")
        });
    });
    assert!(std::panic::catch_unwind(add).is_err());
    assert_eq!(app.routes(), []);
}
