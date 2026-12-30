//! Tests the logger, the request ID and `Server-Timing`. The Blood tests also run the cases.

mod common;

use common::{block_on, columns, random_inputs, unescape, write_cases};
use hokuchi::{App, Context, Error, Method, Request, Response, logger, request_id, server_timing};
use std::{process::Command, thread, time::Duration};

fn get(app: &App, path: &str) -> Response {
    block_on(app.request(Request::new(Method::Get, path).expect("a valid target")))
}

fn header<'a>(response: &'a Response, name: &str) -> &'a str {
    str::from_utf8(response.headers.get(name).unwrap_or_default()).expect("UTF-8")
}

/// Whether the text is a UUID of version 4 in small letters.
fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(at, c)| match at {
            8 | 13 | 18 | 23 => c == '-',
            14 => c == '4',
            19 => "89ab".contains(c),
            _ => c.is_ascii_digit() || ('a'..='f').contains(&c),
        })
}

/// Answers with the ID that the handler gets.
fn show_id(c: &Context) -> hokuchi::Result {
    let id = c.request().headers.get("x-request-id");
    c.text(str::from_utf8(id.unwrap_or_default())?)
}

/// Each line has the header `x-request-id` of a request, or `-` for none, and whether the ID is `kept`
/// or `new`.
const REQUEST_IDS: &str = include_str!("../cases/request_ids.tsv");

fn request_id_app() -> App {
    let mut app = App::new();
    app.middleware("*", request_id);
    app.get("/", async |c| show_id(&c));
    app.get("/error", async |_| Err(Error::new("an example")));
    app.on_error(async |_, c| show_id(&c));
    app
}

/// Returns the header `x-request-id` of the response to a request with the ID, or `None` if a header
/// cannot have it.
fn answered_id(app: &App, path: &str, id: Option<&[u8]>) -> Option<String> {
    let mut request = Request::new(Method::Get, path).expect("a valid target");
    if let Some(id) = id {
        request.headers.append("x-request-id", id).ok()?;
    }
    let response = block_on(app.request(request));
    let id = header(&response, "x-request-id");
    assert_eq!(str::from_utf8(&response.body), Ok(id));
    Some(id.to_owned())
}

#[test]
fn shared_request_id_cases() {
    let app = request_id_app();
    for line in REQUEST_IDS.lines() {
        let [id, expected] = columns(line);
        let bytes = (id != "-").then(|| unescape(id));
        for path in ["/", "/error"] {
            let answer = answered_id(&app, path, bytes.as_deref()).expect("a valid header");
            if expected == "kept" {
                assert_eq!(answer, id);
            } else {
                assert!(is_uuid(&answer), "{line}: {answer}");
            }
        }
    }
    assert_ne!(answered_id(&app, "/", None), answered_id(&app, "/", None));
}

#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_request_id_cases() {
    const PARTS: [&[u8]; 8] = [b"a", b"Z", b"9", b"-", b"_", b"=", b" ", b"\xc3\xa9"];
    let app = request_id_app();
    let lines = REQUEST_IDS.lines();
    let inputs: Vec<_> = lines.map(|line| unescape(columns::<2>(line)[0])).collect();
    let cases = random_inputs(&inputs, &PARTS).filter_map(|id| {
        // The tests read `-` as no header, and a header loses the spaces around its value.
        let id = Some(id).filter(|id| id != b"-" && id.trim_ascii() == id)?;
        let is_kept = answered_id(&app, "/", Some(&id))?.as_bytes() == id;
        let expected = if is_kept { "kept" } else { "new" };
        Some([id, expected.into()])
    });
    write_cases("request_ids.tsv", cases);
}

/// Each line has the name of a step, its nanoseconds, and its text in the header.
const TIMINGS: &str = include_str!("../cases/timings.tsv");

#[test]
fn shared_timing_cases() {
    let mut app = App::new();
    app.middleware("/timed/*", server_timing);
    app.middleware("/timed/twice/*", server_timing);
    for path in ["/timed/:line", "/timed/twice/:line", "/:line"] {
        app.get(path, async |c| {
            let line: usize = c.param("line").unwrap().parse()?;
            let [name, time, _] = columns(TIMINGS.lines().nth(line).unwrap());
            let name = String::from_utf8(unescape(name))?;
            c.add_timing(&name, Duration::from_nanos(time.parse()?));
            c.text("")
        });
    }
    for (index, line) in TIMINGS.lines().enumerate() {
        let [_, _, expected] = columns(line);
        for path in ["timed", "timed/twice"] {
            let response = get(&app, &format!("/{path}/{index}"));
            let value = header(&response, "server-timing");
            let total = value.strip_prefix(expected).expect(value);
            let total = total.strip_prefix(", total;dur=").expect(value);
            assert!(is_time(total) && total.len() < 11, "{value}");
            assert_eq!(response.headers.get_all("server-timing").count(), 1);
        }
        assert_eq!(
            header(&get(&app, &format!("/{index}")), "server-timing"),
            ""
        );
    }
}

/// Whether the text is a number with three digits after the point.
fn is_time(text: &str) -> bool {
    text.parse::<f64>().is_ok() && text.split_once('.').is_some_and(|(_, end)| end.len() == 3)
}

#[test]
fn an_error_handler_can_add_a_timing() {
    let mut app = App::new();
    app.middleware("*", server_timing);
    app.get("/", async |c| {
        c.add_timing("a", Duration::ZERO);
        Err(Error::new("an example"))
    });
    app.on_error(async |_, c| {
        c.add_timing("b", Duration::ZERO);
        c.text("failed")
    });
    let response = get(&app, "/");
    let value = header(&response, "server-timing");
    assert!(
        value.starts_with("a;dur=0.000, b;dur=0.000, total;dur="),
        "{value}"
    );
}

#[test]
fn the_outer_server_timing_keeps_the_steps_between_the_two() {
    let mut app = App::new();
    app.middleware("*", server_timing);
    app.middleware("*", async |c, next| {
        c.add_timing("a", Duration::ZERO);
        Ok(next.run(c).await)
    });
    app.middleware("*", server_timing);
    app.get("/", async |c| c.text(""));
    let response = get(&app, "/");
    let value = header(&response, "server-timing");
    assert!(value.starts_with("a;dur=0.000, total;dur="), "{value}");
}

#[test]
fn a_line_for_each_request() {
    let mut app = App::new();
    app.middleware("*", logger);
    app.get("/slow", async |c| {
        thread::sleep(Duration::from_millis(20));
        c.text("")
    });
    get(&app, "/slow?token=secret");
    get(&app, "/missing");
}

/// Runs the test above in a process of its own, to read its stderr.
#[test]
fn the_logger_writes_to_stderr() {
    let program = std::env::current_exe().expect("the path of this program");
    let output = Command::new(program)
        .args(["--exact", "a_line_for_each_request", "--nocapture"])
        .output()
        .expect("the tests run");
    let output = String::from_utf8(output.stderr).expect("UTF-8");
    let mut lines = output
        .lines()
        .filter_map(|line| line.strip_prefix("hokuchi: "));
    let mut time = |start: &str| {
        let line = lines.next().expect("a line");
        let time = line
            .strip_prefix(start)
            .and_then(|rest| rest.strip_suffix("ms"));
        let time = time.unwrap_or_else(|| panic!("{line}"));
        assert!(is_time(time), "{line}");
        time.parse::<f64>().expect("a number")
    };
    assert!((20.0..10_000.0).contains(&time("GET /slow 200 ")));
    assert!(time("GET /missing 404 ") < 10_000.0);
    assert_eq!(lines.next(), None);
}
