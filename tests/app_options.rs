//! Runs `cases/app_options.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns, wrap};
use hokuchi::{App, AppOptions, Method, Request};

fn example_app(strict: bool, base_path: &str) -> App {
    let mut admin = App::new();
    admin
        .middleware("*", async |c, next| Ok(wrap("n", next.run(c).await)))
        .get("/", async |c| c.text("admin"))
        .get("/users/", async |c| c.text("users"));

    // The outer app decides whether the `/` at the end of these paths counts.
    let mut inner = App::with_options(AppOptions {
        strict: !strict,
        ..AppOptions::default()
    });
    inner
        .get("/a", async |c| c.text("a"))
        .get("/b/", async |c| c.text("b"));

    let mut app = App::with_options(AppOptions {
        strict,
        base_path: base_path.to_owned(),
        ..AppOptions::default()
    });
    app.middleware("*", async |c, next| Ok(wrap("m", next.run(c).await)))
        .post("/", async |c| c.text("home"))
        .get("/hello", async |c| c.text("hello"))
        .get("/slash/", async |c| c.text("slash"))
        .get("/tenant", async |c| {
            c.text(c.param("tenant").unwrap_or_default())
        })
        .get("/posts/:id?", async |c| {
            c.text(format!("post {}", c.param("id").unwrap_or("-".into())))
        })
        .get("/files/*/", async |c| c.text("file"))
        .get("/number/:id{[0-9]+}?", async |c| {
            c.text(format!("number {}", c.param("id").unwrap_or("-".into())))
        })
        .route("/admin", admin)
        .route("/inner", inner)
        .get("/:page{[0-9]+}?", async |c| {
            c.text(format!("page {}", c.param("page").unwrap_or("-".into())))
        });
    app
}

/// Each line has the options, a request, the status, and the body.
#[test]
fn shared_app_option_cases() {
    for line in include_str!("../cases/app_options.tsv").lines() {
        let [options, request, status, body] = columns(line);
        let app = match options {
            "strict" => example_app(true, ""),
            "loose" => example_app(false, ""),
            "base" => example_app(true, "/api"),
            _ => example_app(false, "/:tenant/"),
        };
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let request = Request::new(method.parse().expect("a method"), path);
        let response = block_on(app.request(request.expect("a valid path")));
        assert_eq!(response.status.code().to_string(), status, "{line}");
        assert_eq!(str::from_utf8(&response.body), Ok(body), "{line}");
    }
}

#[test]
fn the_default_options_change_nothing() {
    let options = AppOptions::default();
    assert!(options.strict);
    assert_eq!(options.base_path, "");
    assert!(options.allowed_hosts.is_empty());
}

#[test]
fn a_handler_sees_the_whole_path() {
    let mut app = App::with_options(AppOptions {
        strict: false,
        base_path: "/api".to_owned(),
        ..AppOptions::default()
    });
    app.get("/hello", async |c| c.text(c.request().path().to_owned()));
    let request = Request::new(Method::Get, "/api/hello/").expect("a valid path");
    assert_eq!(block_on(app.request(request)).body, b"/api/hello/");
}

fn app_at(base_path: &str) -> App {
    App::with_options(AppOptions {
        base_path: base_path.to_owned(),
        ..AppOptions::default()
    })
}

#[test]
#[should_panic(expected = "invalid route pattern \"api\": a route pattern must start with `/`")]
fn an_invalid_base_path_panics() {
    app_at("api");
}

#[test]
#[should_panic(expected = "\"/api/*\": the path for a mounted app must not end with a `*`")]
fn a_base_path_that_matches_everything_panics() {
    app_at("/api/*");
}

#[test]
#[should_panic(expected = "\"/apihello\": a route pattern must start with `/`")]
fn a_pattern_without_a_slash_panics() {
    app_at("/api").get("hello", async |c| c.text(""));
}

#[test]
#[should_panic(expected = "\"/:id/posts/:id\": a route pattern has two parameters")]
fn a_parameter_of_the_base_path_cannot_be_repeated() {
    app_at("/:id").get("/posts/:id", async |c| c.text(""));
}
