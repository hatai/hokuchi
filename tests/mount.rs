//! Runs `cases/mounts.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns, wrap};
use hokuchi::{App, Error, Method, Request, Status};

fn admin() -> App {
    let mut admin = App::new();
    admin
        .get("/first", async |c| c.text("first"))
        .middleware("*", async |c, next| Ok(wrap("n", next.run(c).await)))
        .get("/", async |c| c.text("admin"))
        .get("/fail", async |_| Err(Error::new("admin")));
    admin
}

/// Its error handler fails too.
fn picky() -> App {
    let mut picky = App::new();
    picky
        .get("/", async |_| Err(Error::new("first")))
        .on_error(async |error, _| Err(Error::new(format!("{error} second"))));
    picky
}

/// Has an error handler, but no middleware.
fn bare() -> App {
    let mut bare = App::new();
    bare.get("/", async |_| Err(Error::new("bare")))
        .on_error(async |error, c| c.text(format!("{error} error")));
    bare
}

fn api() -> App {
    let mut api = App::new();
    api.middleware("*", async |c, next| Ok(wrap("m", next.run(c).await)))
        .get("/", async |c| c.text("index"))
        .get("/users/:id", async |c| {
            c.text(format!("user {}", c.param("id").unwrap_or_default()))
        })
        .get("/fail/:id", async |_| Err(Error::new("fail")))
        .middleware("/broken/:id", async |_, _| Err(Error::new("broken")))
        .route("/admin/", admin())
        .route("/picky", picky())
        .get("/pass", async |_| Err(Error::new("pass")))
        .not_found(async |c| c.text("unused"))
        .on_error(async |error, c| {
            if error.to_string() == "pass" {
                return Err(error);
            }
            let path = c.request().path();
            let id = c.param("id").unwrap_or("-".into());
            c.text(format!("api error {error} {path} {id}"))
        });
    api
}

fn example_app() -> App {
    let mut posts = App::new();
    posts
        .get("/posts/fail", async |_| Err(Error::new("post")))
        .get("/posts/:id", async |c| {
            let person = c.param("person").unwrap_or_default();
            c.text(format!("{person} {}", c.param("id").unwrap_or_default()))
        });
    let mut teams = App::new();
    teams.get("/members/:id{[0-9]+}", async |c| {
        let team = c.param("team").unwrap_or_default();
        c.text(format!("{team} {}", c.param("id").unwrap_or_default()))
    });
    let mut root = App::new();
    root.get("/", async |c| c.text("home"))
        .get("/root", async |c| c.text("root"));

    let mut app = App::new();
    app.middleware("*", async |c, next| Ok(wrap("a", next.run(c).await)))
        .get("/api/early", async |c| c.text("early"))
        .route("/api", api())
        .get("/api/late", async |c| c.text("late"))
        .get("/apiary", async |c| c.text("apiary"))
        .route("/people/:person", posts)
        .route("/teams/:team{[a-z]+}", teams)
        .route("/", root)
        .route("/bare", bare())
        .get("/fail", async |_| Err(Error::new("app")));
    app
}

/// Each line has the app, a request, the status, and the body. `-` means none.
#[test]
fn shared_mount_cases() {
    let plain = example_app();
    let mut handled = example_app();
    handled.on_error(async |_, c| c.text("app error"));
    for line in include_str!("../cases/mounts.tsv").lines() {
        let [app, request, status, body] = columns(line);
        let app = if app == "plain" { &plain } else { &handled };
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let request = Request::new(method.parse().expect("a method"), path);
        let response = block_on(app.request(request.expect("a valid path")));
        assert_eq!(response.status.code().to_string(), status, "{line}");
        let body = if body == "-" { "" } else { body };
        assert_eq!(str::from_utf8(&response.body), Ok(body), "{line}");
    }
}

#[test]
#[should_panic(expected = "invalid route pattern \"api\": a route pattern must start with `/`")]
fn an_invalid_prefix_panics() {
    App::new().route("api", App::new());
}

#[test]
#[should_panic(expected = "\"/:id/x/:id\": a route pattern has two parameters with the same name")]
fn a_repeated_parameter_panics() {
    let mut posts = App::new();
    posts.get("/x/:id", async |c| c.text(""));
    App::new().route("/:id", posts);
}

#[test]
#[should_panic(expected = "\"/api/:version?/posts\": only optional parameters")]
fn an_optional_parameter_before_a_mounted_route_panics() {
    let mut posts = App::new();
    posts.get("/posts", async |c| c.text(""));
    App::new().route("/api/:version?", posts);
}

#[test]
#[should_panic(expected = "invalid route pattern \"/:id{[}\"")]
fn an_invalid_expression_in_a_prefix_panics() {
    App::new().route("/:id{[}", App::new());
}

#[test]
#[should_panic(expected = "\"/files/*\": the path for a mounted app must not end with a `*`")]
fn a_prefix_that_matches_everything_panics() {
    App::new().route("/files/*", App::new());
}

#[test]
fn a_panic_changes_nothing() {
    let mut guarded = App::new();
    guarded.get("/ok", async |c| c.text("ok"));
    guarded.middleware("/:id/*", async |c, next| Ok(next.run(c).await));
    let mut app = App::new();
    let mount = std::panic::AssertUnwindSafe(|| {
        app.route("/:id", guarded);
    });
    assert!(std::panic::catch_unwind(mount).is_err());
    let response = block_on(app.request(Request::new(Method::Get, "/1/ok").unwrap()));
    assert_eq!(response.status, Status::NOT_FOUND);
}
