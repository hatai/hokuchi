//! Runs `cases/trailing_slash.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns, escape, random_inputs, unescape, write_lines};
use hokuchi::{App, Request, Response, Status, append_trailing_slash, trim_trailing_slash};

fn app_for(name: &str) -> App {
    let mut app = App::new();
    match name {
        "trim" => app.middleware("*", trim_trailing_slash),
        _ => app.middleware("*", append_trailing_slash),
    };
    for path in ["/a", "/b/", "/both", "/both/"] {
        app.get(path, async |c| c.text(""));
    }
    app.get("/gone/", async |_| Ok(Response::new(Status::NOT_FOUND)));
    app
}

/// Returns the status and the location of the response, or `None` if the target is invalid.
fn answer(name: &str, method: &str, target: &str) -> Option<String> {
    let request = Request::new(method.parse().expect("a valid method"), target).ok()?;
    let response = block_on(app_for(name).request(request));
    let location = response.headers.get("location");
    let location = location.map_or("-".to_owned(), escape);
    let is_on_this_host = |text: &str| !text.starts_with("//") && !text.starts_with("/\\");
    assert!(is_on_this_host(&location), "{target}");
    Some(format!("{}\t{location}", response.status.code()))
}

/// Each line has the middleware, the method, the target, the status, and the location or `-`.
const CASES: &str = include_str!("../cases/trailing_slash.tsv");

#[test]
fn shared_trailing_slash_cases() {
    for line in CASES.lines() {
        let [name, method, target, status, location] = columns(line);
        let target = String::from_utf8(unescape(target)).expect("UTF-8");
        let answer = answer(name, method, &target).expect("a valid target");
        assert_eq!(answer, format!("{status}\t{location}"), "{line}");
    }
}

#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_trailing_slash_cases() {
    const PARTS: [&[u8]; 7] = [b"/", b"\\", b"?", b"%2F", b"%5C", b"a", b"b"];
    let inputs = CASES.lines().map(|line| unescape(columns::<5>(line)[2]));
    let inputs: Vec<_> = inputs.collect();
    let mut text = String::new();
    for target in random_inputs(&inputs, &PARTS) {
        for name in ["trim", "append"] {
            let answer = str::from_utf8(&target).ok();
            if let Some(answer) = answer.and_then(|target| answer_get(name, target)) {
                text += &format!("{name}\tGET\t{}\t{answer}\n", escape(&target));
            }
        }
    }
    write_lines("trailing_slash.tsv", &text);
}

fn answer_get(name: &str, target: &str) -> Option<String> {
    answer(name, "GET", target)
}
