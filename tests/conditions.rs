//! Runs `cases/conditions.tsv` and `cases/conditional_responses.tsv`, which the Blood tests also run.

mod common;

use common::{columns, escape, headers};
use hokuchi::{Conditions, HttpDate, Method, Request, Response, Status};

fn request(method: &str, header_lines: &str) -> Request {
    let method: Method = method.parse().expect("a method");
    let mut request = Request::new(method, "/").expect("a valid target");
    request.headers = headers(header_lines);
    request
}

/// Each line has a method, the request headers, the tag and the date of the resource, and the status.
/// `-` means none. The tag `missing` means that the resource does not exist.
#[test]
fn shared_condition_cases() {
    for line in include_str!("../cases/conditions.tsv").lines() {
        let [method, headers, etag, last_modified, expected] = columns(line);
        let conditions = Conditions::of(&request(method, headers));
        let last_modified =
            (last_modified != "-").then(|| HttpDate::parse(last_modified).expect("a valid date"));
        let found = match etag {
            "missing" => conditions.check_missing(),
            _ => conditions.check((etag != "-").then_some(etag), last_modified),
        };
        let found = found.map_or("-".to_owned(), |status| status.code().to_string());
        assert_eq!(found, expected, "{line}");
    }
}

/// Each line has a method, the request headers, the status and the headers of a response with the
/// body `body`, and the status, the headers and the body of the answer.
#[test]
fn shared_conditional_response_cases() {
    for line in include_str!("../cases/conditional_responses.tsv").lines() {
        let [
            method,
            request_headers,
            status,
            before,
            expected_status,
            after,
            body,
        ] = columns(line);
        let status = Status::new(status.parse().expect("a number")).expect("a status");
        let mut response = Response::new(status);
        response.headers = headers(before);
        response.body = b"body".to_vec();

        let conditions = Conditions::of(&request(method, request_headers));
        let found = conditions.apply(response);
        assert_eq!(found.status.code().to_string(), expected_status, "{line}");
        assert_eq!(found.headers, headers(after), "{line}");
        assert_eq!(escape(&found.body), body, "{line}");
    }
}
