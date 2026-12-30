//! Runs `cases/etags.tsv` and `cases/etag_app.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns, escape, headers, unescape};
use hokuchi::{App, Context, Error, Method, Request, Response, Status, etag};

/// Each line has a body and its tag.
#[test]
fn shared_etag_cases() {
    let mut app = App::new();
    app.middleware("*", etag);
    app.get("/", async |mut c: Context| {
        let mut response = Response::new(Status::OK);
        response.body = c.take_body();
        Ok(response)
    });
    for line in include_str!("../cases/etags.tsv").lines() {
        let [body, expected] = columns(line);
        let mut request = Request::new(Method::Get, "/").expect("a valid target");
        request.body = unescape(body);
        let response = block_on(app.request(request));
        let found = response.headers.get("etag").expect("a tag");
        assert_eq!(str::from_utf8(found), Ok(expected), "{line}");
    }
}

fn example_app() -> App {
    let mut app = App::new();
    app.middleware("*", etag)
        .get("/", async |c| c.text("home"))
        .post("/", async |c| c.text("posted"))
        .get("/tagged", async |c| {
            let mut response = c.text("tagged")?;
            response.headers.append("etag", "\"v1\"")?;
            Ok(response)
        })
        .get("/created", async |mut c| {
            c.status(Status::CREATED);
            c.text("created")
        })
        .get("/empty", async |c| c.text(""))
        .get("/failing", async |_| Err(Error::new("secret")));
    app
}

/// Each line has a request, a header, and the status, the tag and the body of the response.
/// `-` means none.
#[test]
fn shared_etag_app_cases() {
    let app = example_app();
    for line in include_str!("../cases/etag_app.tsv").lines() {
        let [request, header, status, expected, body] = columns(line);
        let (method, target) = request.split_once(' ').expect("a method and a target");
        let method = method.parse().expect("a method");
        let mut request = Request::new(method, target).expect("a valid target");
        request.headers = headers(header);
        let response = block_on(app.request(request));
        assert_eq!(response.status.code().to_string(), status, "{line}");
        let tags: Vec<_> = response.headers.get_all("etag").collect();
        let expected = if expected == "-" { "" } else { expected };
        assert_eq!(tags.join(&b' '), expected.as_bytes(), "{line}");
        assert_eq!(escape(&response.body), body, "{line}");
    }
}
