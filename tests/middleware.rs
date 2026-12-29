//! Runs `cases/middleware.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns, yield_now};
use raden::{App, Error, Headers, Method, Request, Response, Status};
use std::{
    num::ParseIntError,
    sync::{Arc, Mutex},
};

/// Puts the name of a middleware around the body.
fn wrap(name: &str, mut response: Response) -> Response {
    let body = String::from_utf8(response.body).expect("UTF-8");
    response.body = format!("{name}({body})").into_bytes();
    response
}

fn example_app() -> App {
    let mut app = App::new();
    app.middleware("*", async |c, next| Ok(wrap("a", next.run(c).await)))
        .get("/", async |c| c.text("home"))
        .get("/early", async |c| c.text("early"))
        .middleware("/early", async |c, next| {
            Ok(wrap("late", next.run(c).await))
        })
        .middleware("/in/*", async |c, next| Ok(wrap("b", next.run(c).await)))
        .get("/in/none", async |c| c.text("unused"))
        .middleware("/in/:id", async |c, next| {
            let id = c.param("id").unwrap_or_default().into_owned();
            Ok(wrap(&id, next.run(c).await))
        })
        .get("/in/:name", async |c| {
            assert_eq!(c.param("id"), None);
            c.text(format!("name {}", c.param("name").unwrap_or_default()))
        })
        .middleware("/stop/*", async |mut c, _| {
            c.status(Status::UNAUTHORIZED);
            c.text("stop")
        })
        .get("/stop/x", async |c| c.text("unused"))
        .middleware("/status/*", async |mut c, next| {
            c.status(Status::CREATED);
            Ok(next.run(c).await)
        })
        .get("/status", async |c| c.text("created"))
        .all("/fail/:id", async |_| Err(Error::new("secret")))
        .middleware("/broken/:id", async |c, next| {
            assert_eq!(format!("{next:?}"), "Next { .. }");
            next.run(c).await;
            Err(Error::new("broken"))
        })
        .get("/double", async |_| Err(Error::new("double")))
        .post("/body", async |mut c| {
            let body = c.take_body();
            c.text(String::from_utf8(body)?)
        });
    app
}

/// Each line has the app, a request, the status, and the body. `-` means none.
#[test]
fn shared_middleware_cases() {
    let plain = example_app();
    let mut handled = example_app();
    handled.on_error(async |error, mut c| {
        if error.to_string() == "double" {
            return Err(error);
        }
        if c.request().method == Method::Post {
            assert_eq!(c.request().headers.get("x-test"), Some(&b"q"[..]));
            assert!(c.request().body.is_empty());
            return c.text("empty");
        }
        c.status(Status::new(418)?);
        let method = c.request().method.as_str();
        let path = c.request().path();
        let id = c.param("id").unwrap_or("-".into());
        let query = c.request().query("q").unwrap_or_default();
        c.text(format!("error {error} {method} {path} {id} {query}"))
    });
    for line in include_str!("../cases/middleware.tsv").lines() {
        let [app, request, status, body] = columns(line);
        let app = if app == "plain" { &plain } else { &handled };
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let method = method.parse().expect("a method");
        let mut request = Request::new(method, format!("{path}?q=q")).expect("a valid target");
        request.headers.set("x-test", "q").expect("a valid header");
        request.body = b"body".to_vec();
        let response = block_on(app.request(request));
        assert_eq!(response.status.code().to_string(), status, "{line}");
        let body = if body == "-" { "" } else { body };
        assert_eq!(str::from_utf8(&response.body), Ok(body), "{line}");
    }
}

#[test]
fn middleware_unwinds_in_reverse_and_can_wait() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut app = App::new();
    for name in ["first", "second"] {
        let log = Arc::clone(&log);
        app.middleware("*", move |c, next| {
            let log = Arc::clone(&log);
            async move {
                log.lock().unwrap().push(format!("{name} in"));
                yield_now().await;
                let response = next.run(c).await;
                log.lock().unwrap().push(format!("{name} out"));
                Ok(response)
            }
        });
    }
    app.get("/", async |c| c.text(""));
    block_on(app.request(Request::new(Method::Get, "/").unwrap()));
    let expected = ["first in", "second in", "second out", "first out"];
    assert_eq!(*log.lock().unwrap(), expected);
}

#[test]
fn an_error_handler_sees_the_original_error() {
    let mut app = App::new();
    app.get("/", async |c| c.text("x".parse::<u8>()?.to_string()));
    app.on_error(async |error, c| {
        assert!(error.downcast_ref::<std::fmt::Error>().is_none());
        let error = error.downcast_ref::<ParseIntError>().expect("the type");
        assert_eq!(c.request().headers, Headers::default());
        c.text(error.to_string())
    });
    let response = block_on(app.request(Request::new(Method::Get, "/").unwrap()));
    assert_eq!(response.status, Status::INTERNAL_SERVER_ERROR);
    assert_eq!(response.body, b"invalid digit found in string");
}

#[test]
#[should_panic(expected = "invalid route pattern \"x\": a route pattern must start with `/`")]
fn a_middleware_with_an_invalid_pattern_panics() {
    App::new().middleware("x", async |c, next| Ok(next.run(c).await));
}
