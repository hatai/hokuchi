//! Tests the limits for a body and for the time of a handler. The Blood tests also run the cases.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

mod common;

use common::{block_on, columns};
use hokuchi::{App, Method, Request, Status, body_limit, problem_details, timeout};
use hokuchi_runtime::sleep;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// Each line has the length of a body and the status, for a limit of 10 bytes.
#[test]
fn shared_body_limit_cases() {
    let mut app = App::new();
    app.middleware("*", body_limit(10));
    app.post("/", async |c| c.text(c.request().body.len().to_string()));
    app.on_error(problem_details);
    for line in include_str!("../cases/body_limits.tsv").lines() {
        let [len, status] = columns(line);
        let mut request = Request::new(Method::Post, "/").expect("a valid target");
        request.body = vec![b'x'; len.parse().expect("a number")];
        let response = block_on(app.request(request));
        assert_eq!(response.status.code().to_string(), status, "{line}");
        let expected = match status {
            "200" => len,
            _ => r#"{"title":"Content Too Large","status":413,"detail":"Content Too Large"}"#,
        };
        assert_eq!(str::from_utf8(&response.body), Ok(expected), "{line}");
    }
}

/// Tells when a handler ends, whether it finished or was stopped.
struct End(Arc<AtomicBool>);

impl Drop for End {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// `/slow` waits for a minute, and `/fast` for no time.
fn timed_app(limit: Duration, has_ended: &Arc<AtomicBool>) -> App {
    let mut app = App::new();
    app.middleware("*", timeout(limit));
    let has_ended = Arc::clone(has_ended);
    app.get("/slow", move |c| {
        let end = End(Arc::clone(&has_ended));
        async move {
            sleep(Duration::from_secs(60)).await;
            drop(end);
            c.text("too late")
        }
    });
    app.get("/fast", async |c| {
        sleep(Duration::ZERO).await;
        c.text("in time")
    });
    app
}

fn get(app: &App, path: &str) -> (Status, String) {
    let request = Request::new(Method::Get, path).expect("a valid target");
    let response = hokuchi_runtime::block_on(app.request(request)).expect("a runtime");
    let body = String::from_utf8(response.body).expect("UTF-8");
    (response.status, body)
}

#[test]
fn a_timeout_stops_the_handler() {
    let has_ended = Arc::default();
    let app = timed_app(Duration::from_secs(30), &has_ended);
    assert_eq!(get(&app, "/fast"), (Status::OK, "in time".into()));
    assert!(!has_ended.load(Ordering::Relaxed));

    let mut app = timed_app(Duration::from_millis(20), &has_ended);
    let expected = (Status::GATEWAY_TIMEOUT, "Gateway Timeout".into());
    assert_eq!(get(&app, "/slow"), expected);
    assert!(has_ended.load(Ordering::Relaxed));

    app.on_error(async |error, mut c| {
        c.status(Status::SERVICE_UNAVAILABLE);
        c.text(format!("own answer for {:?}", error.status()))
    });
    let expected = "own answer for Some(Status(504))".into();
    assert_eq!(get(&app, "/slow"), (Status::SERVICE_UNAVAILABLE, expected));
}
