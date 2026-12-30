//! Runs `cases/errors.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns};
use hokuchi::{App, Error, Method, Problem, Request, Response, Status, problem_details};
use std::{fmt, num::ParseIntError, process::Command};

fn sign_in() -> Response {
    let mut response = Response::html("<p>Sign in</p>");
    let result = response.headers.set("www-authenticate", "basic");
    result.expect("a valid header");
    response
}

/// An error with a reason of its own.
#[derive(Debug)]
struct InvalidPort(ParseIntError);

impl fmt::Display for InvalidPort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("no port")
    }
}

impl std::error::Error for InvalidPort {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

fn failing_app() -> App {
    let mut app = App::new();
    app.get("/chain", async |_| {
        Err("x".parse::<u16>().map_err(InvalidPort).unwrap_err().into())
    });
    app.get("/other", async |_| Err(Error::new("secret")))
        .get("/lines", async |_| {
            Err(Error::new("a\r\nb\u{1b}\u{7f}\u{85}\u{a0}é"))
        })
        .get("/http", async |_| {
            Err(Error::http(Status::NOT_FOUND, "no such user"))
        })
        .get("/cause", async |_| {
            Err(Error::http(Status::SERVICE_UNAVAILABLE, "Try again").with_cause("secret"))
        })
        .get("/response", async |_| {
            Err(Error::http(Status::UNAUTHORIZED, "unused").with_response(sign_in()))
        })
        .get("/late-cause", async |_| {
            Err(Error::new("first").with_cause("second"))
        })
        .get("/late-response", async |_| {
            Err(Error::new("secret").with_response(sign_in()))
        })
        .get("/problem", async |_| {
            let problem = Problem::new(Status::FORBIDDEN, "It costs 50.")
                .with("type", "/balance")
                .with("balance", &30)
                .with("title", "Not \"enough\"");
            Err(problem.into_error())
        })
        .get("/unknown", async |_| {
            Ok(Problem::new(Status::new(418)?, "tea").into_response())
        });
    app
}

/// Each line has the app, a path, the status, the header `www-authenticate`, the body, and the line on
/// stderr. `-` means none.
const CASES: &str = include_str!("../cases/errors.tsv");

#[test]
fn shared_error_cases() {
    let plain = failing_app();
    let mut problem = failing_app();
    problem.on_error(problem_details);
    let mut handled = failing_app();
    handled.on_error(async |error, c| match error.cause() {
        Some(cause) => c.text(format!("{error} ({cause})")),
        None => c.text(error.to_string()),
    });
    // The outer handler does not get an error that the inner one has answered.
    let mut inner = failing_app();
    inner.on_error(problem_details);
    let mut mounted = App::new();
    mounted.route("/in", inner);
    mounted.on_error(async |_, c| c.text("outer"));
    for line in CASES.lines() {
        let [app, path, status, sign_in, body, _] = columns(line);
        let app = match app {
            "plain" => &plain,
            "problem" => &problem,
            "mounted" => &mounted,
            _ => &handled,
        };
        let request = Request::new(Method::Get, path).expect("a valid target");
        let response = block_on(app.request(request));
        assert_eq!(response.status.code().to_string(), status, "{line}");
        let header = response.headers.get("www-authenticate");
        let header = header.map_or("-", |value| str::from_utf8(value).unwrap());
        assert_eq!(header, sign_in, "{line}");
        assert_eq!(str::from_utf8(&response.body), Ok(body), "{line}");
        let is_problem = response.headers.get("content-type") == Some(b"application/problem+json");
        assert_eq!(is_problem, body.starts_with('{'), "{line}");
    }
}

/// Runs the test above in a process of its own, to read its stderr.
#[test]
fn the_reason_for_an_error_goes_to_stderr() {
    let program = std::env::current_exe().expect("the path of this program");
    let output = Command::new(program)
        .args(["--exact", "shared_error_cases", "--nocapture"])
        .output()
        .expect("the tests run");
    let output = String::from_utf8(output.stderr).expect("UTF-8");
    let lines = output
        .lines()
        .filter_map(|line| line.strip_prefix("hokuchi: "));
    let expected = CASES.lines().map(|line| columns::<6>(line)[5]);
    let expected = expected.filter(|line| *line != "-");
    assert_eq!(lines.collect::<Vec<_>>(), expected.collect::<Vec<_>>());
}

#[test]
fn an_http_error_keeps_its_cause() {
    let cause = "x".parse::<u8>().unwrap_err();
    let error = Error::http(Status::BAD_REQUEST, "Not a number").with_cause(cause.clone());
    assert_eq!(error.status(), Some(Status::BAD_REQUEST));
    assert_eq!(error.downcast_ref(), Some(&cause));
    assert_eq!(error.to_string(), "Not a number");
    let text = format!("{error:?}");
    assert!(
        text.contains("Not a number") && text.contains("InvalidDigit"),
        "{text}"
    );

    let error = Error::http(Status::BAD_REQUEST, "Not a number");
    assert!(error.cause().is_none());
    assert!(error.downcast_ref::<ParseIntError>().is_none());

    let error = Problem::new(Status::FORBIDDEN, "It costs 50.").into_error();
    assert_eq!(error.to_string(), "It costs 50.");

    let error = Error::from(cause);
    assert_eq!(error.status(), None);
    assert!(error.cause().is_none());
}

#[test]
fn an_error_that_cannot_describe_itself_still_gets_an_answer() {
    #[derive(Debug)]
    struct Silent;
    impl fmt::Display for Silent {
        fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
            Err(fmt::Error)
        }
    }
    impl std::error::Error for Silent {}
    let mut app = App::new();
    app.get("/", async |_| Err(Silent.into()));
    let request = Request::new(Method::Get, "/").expect("a valid target");
    assert_eq!(
        block_on(app.request(request)).status,
        Status::INTERNAL_SERVER_ERROR
    );
}
