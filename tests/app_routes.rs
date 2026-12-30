//! Reads `cases/app_routes.tsv`, which the Blood tests also read.

use hokuchi::{App, AppOptions, Context, Method, Next, Result};

async fn pass(c: Context, next: Next) -> Result {
    Ok(next.run(c).await)
}

/// The file has the routes of the app in matching order.
#[test]
fn shared_app_route_cases() {
    let mut users = App::new();
    users
        .middleware("*", pass)
        .get("/", async |c| c.text(""))
        .middleware("/:id/*", pass)
        .post("/:id", async |c| c.text(""));

    let mut app = App::with_options(AppOptions {
        base_path: "/v1".to_owned(),
        ..AppOptions::default()
    });
    app.middleware("*", pass)
        .get("/", async |c| c.text(""))
        .route("/users", users)
        .all("/last/", async |c| c.text(""))
        .middleware("/after", pass)
        .middleware("/after/:id?", pass)
        .get("/one", async |c| c.text(""))
        .get("/two", async |c| c.text(""));

    let mut lines = String::new();
    for route in app.routes() {
        let method = route.method.as_ref().map_or("ALL", Method::as_str);
        let kind = ["route", "middleware"][usize::from(route.is_middleware)];
        lines += &format!("{method} {}\t{kind}\n", route.pattern);
    }
    assert_eq!(lines, include_str!("../cases/app_routes.tsv"));
}

#[test]
fn an_empty_app_has_no_routes() {
    assert_eq!(App::new().routes(), []);
}
