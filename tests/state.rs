//! Runs `cases/state.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns};
use hokuchi::{App, AppOptions, Context, Error, Method, Request, Result, Server};
use std::sync::atomic::{AtomicU32, Ordering};

fn get(path: &str) -> Request {
    Request::new(Method::Get, path).expect("a valid target")
}

struct State {
    name: String,
    visits: AtomicU32,
}

#[derive(Default)]
struct Vars {
    user: String,
    /// One letter for each step that ran.
    steps: String,
}

fn state() -> State {
    State {
        name: "tinder".into(),
        visits: AtomicU32::new(0),
    }
}

fn describe(c: &Context<State, Vars>) -> String {
    format!("{} {} {}", c.state().name, c.vars.user, c.vars.steps)
}

fn mounted() -> App<State, Vars> {
    let mut app: App<State, Vars> = App::without_state(AppOptions::default());
    app.middleware("*", async |mut c, next| {
        c.vars.steps.push('c');
        Ok(next.run(c).await)
    })
    .get("/", async |c| c.text(describe(&c)))
    .get("/:error", async |mut c| {
        c.vars.steps.push('d');
        Err(Error::new(c.param("error").unwrap_or_default()))
    })
    .on_error(async |error, mut c| {
        if error.to_string() == "twice" {
            c.vars.steps.push('e');
            return Err(Error::new("second"));
        }
        c.text(format!("inner {}", describe(&c)))
    });
    app
}

fn example_app() -> App<State, Vars> {
    let mut app: App<State, Vars> = App::with_state(state(), AppOptions::default());
    app.middleware("*", async |mut c, next| {
        c.vars.steps.push('a');
        Ok(next.run(c).await)
    })
    .middleware("/user/:name", async |mut c, next| {
        c.vars.user = c.param("name").unwrap_or_default().into_owned();
        c.vars.steps.push('b');
        Ok(next.run(c).await)
    })
    .middleware("/early", async |mut c, _| {
        c.vars.user = "early".into();
        c.text(describe(&c))
    })
    .middleware("/late", async |c, next| {
        next.run(c).await;
        Err(Error::new("late"))
    })
    .get("/", async |c| c.text(describe(&c)))
    .get("/user/:name", async |c| c.text(describe(&c)))
    .get("/fail", async |mut c| {
        c.vars.steps.push('d');
        Err(Error::new("first"))
    })
    .get("/late", async |mut c| {
        c.vars.steps.push('d');
        c.text("unused")
    })
    .route("/in", mounted())
    .not_found(async |c| c.text(format!("missing {}", describe(&c))))
    .on_error(async |error, c| c.text(format!("outer {error} {}", describe(&c))));
    app
}

/// Each line has a request, the status, and the body. `-` means none.
#[test]
fn shared_state_cases() {
    let app = example_app();
    for line in include_str!("../cases/state.tsv").lines() {
        let [request, status, body] = columns(line);
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let method = method.parse().expect("a method");
        let request = Request::new(method, path).expect("a valid target");
        let response = block_on(app.request(request));
        assert_eq!(response.status.code().to_string(), status, "{line}");
        let body = if body == "-" { "" } else { body };
        assert_eq!(str::from_utf8(&response.body), Ok(body), "{line}");
    }
}

#[test]
fn a_state_with_an_atomic_number_counts_the_requests() {
    let mut app: App<State> = App::with_state(state(), AppOptions::default());
    app.get("/", async |c| {
        let before = c.state().visits.fetch_add(1, Ordering::Relaxed);
        c.text(format!("{before}"))
    });
    for expected in ["0", "1"] {
        assert_eq!(block_on(app.request(get("/"))).body, expected.as_bytes());
    }
}

/// A handler can give its context to a task that runs longer than the handler.
#[test]
fn an_error_handler_gets_default_values_while_the_context_lives_on() {
    let kept = std::sync::Arc::new(std::sync::Mutex::new(None));
    let mut app: App<(), Vars> = App::with_state((), AppOptions::default());
    let place = std::sync::Arc::clone(&kept);
    app.get("/", move |mut c: Context<(), Vars>| {
        c.vars.user = "mio".into();
        *place.lock().unwrap() = Some(c);
        async { Err::<_, _>(Error::new("failed")) }
    });
    app.on_error(async |_, c| c.text(format!("{:?} {}", c.vars.user, c.request().path())));
    assert_eq!(block_on(app.request(get("/"))).body, br#""" /"#);
    assert_eq!(kept.lock().unwrap().take().unwrap().vars.user, "mio");
}

#[test]
fn a_context_can_be_printed() {
    let mut app = App::new();
    app.get("/", async |c| -> Result {
        let text = format!("{c:?}");
        assert!(text.starts_with("Context { request: Request {"), "{text}");
        assert!(text.ends_with(", .. }"), "{text}");
        c.text("")
    });
    block_on(app.request(get("/")));
}

#[test]
#[should_panic(expected = "must be mounted in one that has a state")]
fn an_app_without_a_state_cannot_answer() {
    let app: App<State> = App::without_state(AppOptions::default());
    block_on(app.request(get("/")));
}

#[test]
#[should_panic(expected = "must be mounted in one that has a state")]
fn a_server_refuses_an_app_without_a_state() {
    let app: App<State> = App::without_state(AppOptions::default());
    let _ = Server::bind(app, "127.0.0.1:0");
}
