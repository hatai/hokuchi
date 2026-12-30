//! Runs `cases/conditions.tsv` and `cases/conditional_responses.tsv`, which the Blood tests also run.

mod common;

use common::{RANDOM_CASES, Random, columns, escape, headers, show_on_panic, write_lines};
use hokuchi::{Conditions, Headers, HttpDate, Method, Request, Response, Status};

fn request(method: &str, header_lines: &str) -> Request {
    let method: Method = method.parse().expect("a method");
    let mut request = Request::new(method, "/").expect("a valid target");
    request.headers = headers(header_lines);
    request
}

/// Returns the status of the answer for the first columns of `conditions.tsv`, or `-`.
fn check([method, headers, etag, last_modified]: [&str; 4]) -> String {
    let conditions = Conditions::of(&request(method, headers));
    let last_modified =
        (last_modified != "-").then(|| HttpDate::parse(last_modified).expect("a valid date"));
    let found = match etag {
        "missing" => conditions.check_missing(),
        _ => conditions.check((etag != "-").then_some(etag), last_modified),
    };
    found.map_or("-".to_owned(), |status| status.code().to_string())
}

/// Each line has a method, the request headers, the tag and the date of the resource, and the status.
/// `-` means none. The tag `missing` means that the resource does not exist.
#[test]
fn shared_condition_cases() {
    for line in include_str!("../cases/conditions.tsv").lines() {
        let [method, headers, etag, last_modified, expected] = columns(line);
        let found = check([method, headers, etag, last_modified]);
        assert_eq!(found, expected, "{line}");
    }
}

/// Applies the conditions to a response with the body `body`.
fn apply([method, request_headers, status, response_headers]: [&str; 4]) -> Response {
    let status = Status::new(status.parse().expect("a number")).expect("a status");
    let mut response = Response::new(status);
    response.headers = headers(response_headers);
    response.body = b"body".to_vec();
    Conditions::of(&request(method, request_headers)).apply(response)
}

/// Each line has a method, the request headers, the status and the headers of a response with the
/// body `body`, and the status, the headers and the body of the answer.
#[test]
fn shared_conditional_response_cases() {
    for line in include_str!("../cases/conditional_responses.tsv").lines() {
        let [
            method,
            request_headers,
            before,
            headers_before,
            status,
            after,
            body,
        ] = columns(line);
        let found = apply([method, request_headers, before, headers_before]);
        assert_eq!(found.status.code().to_string(), status, "{line}");
        assert_eq!(found.headers, headers(after), "{line}");
        assert_eq!(escape(&found.body), body, "{line}");
    }
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "scripts/fuzz-editions.mjs runs it"]
fn write_random_condition_cases() {
    const PARTS: [&[u8]; 14] = [
        b"\"", b"W/", b"w/", b",", b", ", b" ", b"\t", b"*", b"a", b"\\", b"\x80", b"\xff", b"0",
        b"GMT",
    ];
    const DATES: [&str; 5] = [
        "Sun, 06 Nov 1994 08:49:36 GMT",
        "Sun, 06 Nov 1994 08:49:37 GMT",
        "Sun, 06 Nov 1994 08:49:38 GMT",
        "Sunday, 06-Nov-94 08:49:37 GMT",
        "Sun Nov  6 08:49:37 1994",
    ];
    const TAGS: [&str; 7] = [
        "\"a\"",
        "W/\"a\"",
        "\"b\"",
        "\"a,b\"",
        "\"\"",
        "*",
        "\"a\", W/\"b\"",
    ];
    let [dates, tags] = [&DATES[..], &TAGS]
        .map(|texts| texts.iter().map(|text| text.as_bytes().to_vec()).collect());
    let mut random = Random::from_env();
    // Most changes make a value invalid, so most values stay as they are.
    let value = |random: &mut Random, inputs: &Vec<Vec<u8>>| loop {
        let value = match random.below(4) {
            0 => random.change(inputs, &PARTS),
            _ => inputs[random.below(inputs.len())].clone(),
        };
        // The tests split the headers at each `|`.
        let is_valid = Headers::new().append("a", &value).is_ok();
        if is_valid && !value.contains(&b'|') {
            break escape(&value);
        }
    };
    let list = |random: &mut Random, names: &[(&str, &Vec<Vec<u8>>)]| {
        let headers = (0..random.below(4)).map(|_| {
            let (name, inputs) = names[random.below(names.len())];
            format!("{name}: {}", value(random, inputs))
        });
        let headers: Vec<_> = headers.collect();
        if headers.is_empty() {
            "-".to_owned()
        } else {
            headers.join("|")
        }
    };
    let request_names = [
        ("if-match", &tags),
        ("if-none-match", &tags),
        ("if-modified-since", &dates),
        ("if-unmodified-since", &dates),
    ];
    let response_names = [
        ("etag", &tags),
        ("last-modified", &dates),
        ("content-type", &tags),
        ("content-length", &tags),
        ("vary", &tags),
    ];

    let mut line = || {
        let method = random.pick(&["GET", "HEAD", "PUT", "POST", "OPTIONS"]);
        let headers = list(&mut random, &request_names);
        let etag = random.pick(&[
            "-", "missing", "\"a\"", "W/\"a\"", "\"b\"", "\"\"", "a", "W/",
        ]);
        let last_modified = random.pick(&["-", DATES[0], DATES[1], DATES[2]]);
        format!("{method}\t{headers}\t{etag}\t{last_modified}")
    };
    let lines = show_on_panic((0..RANDOM_CASES).map(|_| line()));
    let lines = lines.map(|line| format!("{line}\t{}\n", check(columns(&line))));
    write_lines("conditions.tsv", &lines.collect::<String>());

    let mut line = || {
        let method = random.pick(&["GET", "HEAD", "PUT"]);
        let request_headers = list(&mut random, &request_names);
        let status = random.pick(&["200", "200", "206", "299", "300", "404"]);
        let response_headers = list(&mut random, &response_names);
        format!("{method}\t{request_headers}\t{status}\t{response_headers}")
    };
    let lines = show_on_panic((0..RANDOM_CASES).map(|_| line())).map(|line| {
        let found = apply(columns(&line));
        let headers = found.headers.iter();
        let headers: Vec<_> = headers
            .map(|(name, value)| format!("{name}: {}", escape(value)))
            .collect();
        let headers = if headers.is_empty() {
            "-".to_owned()
        } else {
            headers.join("|")
        };
        let (status, body) = (found.status.code(), escape(&found.body));
        format!("{line}\t{status}\t{headers}\t{body}\n")
    });
    write_lines("conditional_responses.tsv", &lines.collect::<String>());
}
