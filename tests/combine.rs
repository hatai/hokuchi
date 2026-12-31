//! Runs `cases/combine.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns, random_inputs, write_lines};
use hokuchi::{
    App, AppOptions, Context, Error, HttpDate, Method, Next, Remote, Request, Result, Status,
    every, except, server_timing, some,
};
use std::{
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};

type Log = String;
type Answer = Pin<Box<dyn Future<Output = Result> + Send>>;

/// Creates a middleware that does what the query says for its name. By default, it lets the request pass.
fn part(name: &'static str) -> impl Fn(Context<(), Log>, Next<(), Log>) -> Answer + Clone {
    move |mut c, next| {
        Box::pin(async move {
            c.vars += name;
            let action = c.request().query(name).unwrap_or_default().into_owned();
            match &*action {
                "refuse" => {
                    c.status(Status::ACCEPTED);
                    let message = format!("{name} refuses");
                    return Err(Error::http(Status::UNAUTHORIZED, message));
                }
                "answer" => return c.text(format!("{name} answers {}", c.vars)),
                _ => {}
            }
            let mut response = next.run(c).await;
            if action == "fail" {
                return Err(Error::http(Status::FORBIDDEN, format!("{name} fails")));
            }
            response.headers.append("x-after", name)?;
            Ok(response)
        })
    }
}

fn app() -> App<(), Log> {
    let [a, b, c, d] = ["a", "b", "c", "d"].map(|name| move || part(name));
    let mut app = App::with_state((), AppOptions::default());
    app.middleware("/some-a-b/*", some(a(), b()));
    app.middleware("/every-a-b/*", every(a(), b()));
    app.middleware("/some-a-b-c/*", some(a(), some(b(), c())));
    app.middleware("/every-a-b-c/*", every(a(), every(b(), c())));
    app.middleware("/some-a-every-b-c/*", some(a(), every(b(), c())));
    app.middleware("/some-every-a-b-c/*", some(every(a(), b()), c()));
    app.middleware("/every-a-some-b-c/*", every(a(), some(b(), c())));
    app.middleware("/every-some-a-b-c/*", every(some(a(), b()), c()));
    app.middleware("/some-some-a-b-c/*", some(some(a(), b()), c()));
    let three = every(some(a(), b()), c());
    app.middleware("/some-every-some-a-b-c-d/*", some(three, d()));
    let two = every(a(), some(b(), c()));
    app.middleware("/some-every-a-some-b-c-d/*", some(two, d()));
    let public = ["/except-a/public/*", "/except-a/x"];
    app.middleware("/except-a/*", except(&public, a()));
    let private_b = except(&["/some-a-except-b/public/*"], b());
    app.middleware("/some-a-except-b/*", some(a(), private_b));
    let mut inner = App::with_state((), AppOptions::default());
    inner.middleware("*", except(&["/except-a-inside/public"], a()));
    app.route("/except-a-inside", inner);
    app.all("*", async |c| c.text(format!("handler {}", c.vars)));
    app.on_error(async |error, c| c.text(format!("{error} {}", c.vars)));
    app
}

const CASES: &str = include_str!("../cases/combine.tsv");

/// Returns the status, the values of `x-after` and the body, or `None` if the target is not valid.
fn answer(app: &App<(), Log>, target: &str) -> Option<[String; 3]> {
    let request = Request::new(Method::Get, target).ok()?;
    let response = block_on(app.request(request));
    let values = response.headers.get_all("x-after");
    let values: Vec<_> = values.map(String::from_utf8_lossy).collect();
    let values = if values.is_empty() {
        "-".to_owned()
    } else {
        values.join(", ")
    };
    let body = String::from_utf8_lossy(&response.body);
    let status = response.status.code().to_string();
    Some([status, values, body.trim_end().to_owned()])
}

/// Each line has the target with the actions, the status, the header that each part adds after the handler,
/// and the body with the parts that ran. The answers are the ones of Hono 5.0.7, except where a part fails
/// after the next part of `every` has answered. Hono then runs the next part of `some`, but sends that answer.
#[test]
fn shared_combine_cases() {
    let app = app();
    for line in CASES.lines() {
        let [target, status, after, body] = columns(line);
        let found = answer(&app, target).expect("a valid target");
        assert_eq!(found, [status, after, body], "{line}");
    }
}

#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_combine_cases() {
    const PARTS: [&[u8]; 12] = [
        b"&", b"a=", b"b=", b"c=", b"d=", b"refuse", b"answer", b"fail", b"/", b"/public", b"%2F",
        b"?",
    ];
    let targets = CASES.lines().map(|line| columns::<4>(line)[0].into());
    let targets: Vec<_> = targets.collect();
    let app = app();
    let mut text = String::new();
    for target in random_inputs(&targets, &PARTS) {
        let target = str::from_utf8(&target).expect("the parts are ASCII");
        if let Some([status, after, body]) = answer(&app, target) {
            text += &format!("{target}\t{status}\t{after}\t{body}\n");
        }
    }
    write_lines("combine.tsv", &text);
}

#[test]
fn a_part_that_refuses_leaves_the_request_to_the_next_one() {
    let mut app: App = App::new();
    let refuses = async |mut c: Context, _: Next| {
        c.status(Status::ACCEPTED);
        Err(Error::http(Status::FORBIDDEN, "Forbidden"))
    };
    let shows_id = async |c: Context, next: Next| {
        let id = c.param("id").unwrap_or_default().into_owned();
        let mut response = next.run(c).await;
        response.headers.set("x-id", id)?;
        Ok(response)
    };
    app.middleware("/users/:id", some(refuses, every(shows_id, shows_id)));
    app.post("/:kind/7", async |mut c| {
        let kind = c.param("kind").unwrap_or_default().into_owned();
        let body = c.take_body();
        assert_eq!(c.request().remote, Some(Remote::Unix));
        assert_eq!(c.now()?.unix_seconds(), 7);
        c.text(format!("{kind} {}", String::from_utf8_lossy(&body)))
    });
    let mut request = Request::new(Method::Post, "/users/7").expect("a valid target");
    request.body = b"the body".to_vec();
    request.remote = Some(Remote::Unix);
    request.time = HttpDate::from_unix_seconds(7).ok();
    let response = block_on(app.request(request));
    assert_eq!(response.status, Status::OK);
    assert_eq!(response.headers.get("x-id"), Some(&b"7"[..]));
    assert_eq!(str::from_utf8(&response.body), Ok("users the body"));
}

#[test]
fn a_part_sees_the_status_of_the_error_after_it() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let place = Arc::clone(&seen);
    let sees = move |c: Context, next: Next| {
        let place = Arc::clone(&place);
        async move {
            let response = next.run(c).await;
            place.lock().expect("no panic").push(response.status);
            Ok(response)
        }
    };
    let fails = async |c: Context, _: Next| match c.request().path() {
        "/refused" => Err(Error::http(Status::FORBIDDEN, "Forbidden")),
        _ => Err(Error::new("no reason")),
    };
    let mut app: App = App::new();
    app.middleware("*", every(sees, fails));
    for path in ["/refused", "/broken"] {
        block_on(app.request(Request::new(Method::Get, path).expect("a valid target")));
    }
    let expected = [Status::FORBIDDEN, Status::INTERNAL_SERVER_ERROR];
    assert_eq!(*seen.lock().expect("no panic"), expected);
}

#[test]
fn a_part_that_refuses_takes_its_server_timing_with_it() {
    let refuses = async |c: Context, _: Next| {
        c.add_timing("lost", Duration::ZERO);
        Err(Error::http(Status::FORBIDDEN, "Forbidden"))
    };
    let mut app: App = App::new();
    let first = every(server_timing, refuses);
    app.middleware("*", some(first, server_timing));
    app.get("/", async |c| c.text("Hello"));
    app.get("/broken", async |_| Err(Error::new("no reason")));
    app.on_error(async |_, c| {
        c.add_timing("answer", Duration::ZERO);
        c.text("Sorry")
    });
    for (path, start) in [("/", "total;dur="), ("/broken", "answer;dur=0.000, total;")] {
        let request = Request::new(Method::Get, path).expect("a valid target");
        let response = block_on(app.request(request));
        let times = response.headers.get("server-timing").unwrap_or_default();
        let times = String::from_utf8_lossy(times);
        assert!(times.starts_with(start), "{path}: {times}");
    }
}

#[test]
fn except_follows_the_app_about_a_slash_at_the_end() {
    for (strict, status) in [(true, Status::FORBIDDEN), (false, Status::OK)] {
        let refuses = async |_: Context, _: Next| Err(Error::http(Status::FORBIDDEN, "Forbidden"));
        let options = AppOptions {
            strict,
            ..AppOptions::default()
        };
        let mut app: App = App::with_options(options);
        app.middleware("*", except(&["/hook"], refuses));
        app.all("*", async |c| c.text("Hello"));
        for (path, status) in [("/hook", Status::OK), ("/hook/", status)] {
            let request = Request::new(Method::Get, path).expect("a valid target");
            assert_eq!(block_on(app.request(request)).status, status, "{path}");
        }
    }
}

#[test]
fn a_part_that_keeps_the_context_ends_the_choice() {
    let kept = Arc::new(Mutex::new(None));
    let place = Arc::clone(&kept);
    let keeps = move |c: Context, _: Next| {
        *place.lock().expect("no panic") = Some(c);
        async { Err(Error::http(Status::FORBIDDEN, "Forbidden")) }
    };
    let mut app: App = App::new();
    let accepts = async |c: Context, next: Next| Ok(next.run(c).await);
    app.middleware("*", some(keeps, accepts));
    let request = Request::new(Method::Get, "/").expect("a valid target");
    assert_eq!(block_on(app.request(request)).status, Status::FORBIDDEN);
    assert!(kept.lock().expect("no panic").is_some());
}

#[test]
#[should_panic(expected = "invalid pattern \"public\"")]
fn except_refuses_an_invalid_pattern() {
    let _ = except(&["/a", "public"], part("a"));
}
