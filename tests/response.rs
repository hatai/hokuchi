//! Runs `cases/responses.tsv` and `cases/statuses.tsv`, which the Blood tests also run.

mod common;

use common::{columns, unescape};
use hokuchi::{InvalidHeader, InvalidStatus, Response, Status};

/// Each line has a helper, its input, the status or the error, the header, and the body.
/// `-` means none.
#[test]
fn shared_response_cases() {
    for line in include_str!("../cases/responses.tsv").lines() {
        let [helper, input, status, header, body] = columns(line);
        let input = String::from_utf8(unescape(input)).expect("UTF-8");
        let response = match helper {
            "text" => Response::text(input),
            "html" => Response::html(input),
            "json" => Response::json_text(input),
            "redirect" => match Response::redirect(&input) {
                Ok(response) => response,
                Err(error) => {
                    assert_eq!(error, InvalidHeader::Value, "{line}");
                    assert_eq!(status, "InvalidValue", "{line}");
                    continue;
                }
            },
            _ => panic!("unknown helper {helper:?}"),
        };

        assert_eq!(response.status.code().to_string(), status, "{line}");
        assert_eq!(response.headers.len(), 1, "{line}");
        let (name, value) = response.headers.iter().next().expect("one header");
        let stored = [name.as_bytes(), b": ", value].concat();
        assert_eq!(stored, header.as_bytes(), "{line}");
        let body = if body == "-" { "" } else { body };
        assert_eq!(response.body, body.as_bytes(), "{line}");
    }
}

/// Each line has a number, and `ok` or the error.
#[test]
fn shared_status_cases() {
    for line in include_str!("../cases/statuses.tsv").lines() {
        let [code, expected] = columns(line);
        let code = code.parse().expect("a number");
        match expected {
            "ok" => assert_eq!(Status::new(code).map(Status::code), Ok(code)),
            _ => assert_eq!(Status::new(code), Err(InvalidStatus), "{line}"),
        }
    }
}

/// Each line has the name of a constant and its number.
#[test]
fn shared_status_name_cases() {
    for line in include_str!("../cases/status_names.tsv").lines() {
        let [name, code] = columns(line);
        let status = match name {
            "SWITCHING_PROTOCOLS" => Status::SWITCHING_PROTOCOLS,
            "OK" => Status::OK,
            "CREATED" => Status::CREATED,
            "ACCEPTED" => Status::ACCEPTED,
            "NO_CONTENT" => Status::NO_CONTENT,
            "PARTIAL_CONTENT" => Status::PARTIAL_CONTENT,
            "MOVED_PERMANENTLY" => Status::MOVED_PERMANENTLY,
            "FOUND" => Status::FOUND,
            "SEE_OTHER" => Status::SEE_OTHER,
            "NOT_MODIFIED" => Status::NOT_MODIFIED,
            "TEMPORARY_REDIRECT" => Status::TEMPORARY_REDIRECT,
            "PERMANENT_REDIRECT" => Status::PERMANENT_REDIRECT,
            "BAD_REQUEST" => Status::BAD_REQUEST,
            "UNAUTHORIZED" => Status::UNAUTHORIZED,
            "FORBIDDEN" => Status::FORBIDDEN,
            "NOT_FOUND" => Status::NOT_FOUND,
            "METHOD_NOT_ALLOWED" => Status::METHOD_NOT_ALLOWED,
            "REQUEST_TIMEOUT" => Status::REQUEST_TIMEOUT,
            "CONFLICT" => Status::CONFLICT,
            "PRECONDITION_FAILED" => Status::PRECONDITION_FAILED,
            "CONTENT_TOO_LARGE" => Status::CONTENT_TOO_LARGE,
            "UNSUPPORTED_MEDIA_TYPE" => Status::UNSUPPORTED_MEDIA_TYPE,
            "RANGE_NOT_SATISFIABLE" => Status::RANGE_NOT_SATISFIABLE,
            "UNPROCESSABLE_CONTENT" => Status::UNPROCESSABLE_CONTENT,
            "UPGRADE_REQUIRED" => Status::UPGRADE_REQUIRED,
            "TOO_MANY_REQUESTS" => Status::TOO_MANY_REQUESTS,
            "INTERNAL_SERVER_ERROR" => Status::INTERNAL_SERVER_ERROR,
            "NOT_IMPLEMENTED" => Status::NOT_IMPLEMENTED,
            "SERVICE_UNAVAILABLE" => Status::SERVICE_UNAVAILABLE,
            "GATEWAY_TIMEOUT" => Status::GATEWAY_TIMEOUT,
            _ => panic!("unknown status {name:?}"),
        };
        assert_eq!(status.code().to_string(), code, "{line}");
    }
}

#[test]
fn with_status_keeps_the_rest() {
    let response = Response::text("gone").with_status(Status::NOT_FOUND);
    assert_eq!(response.status, Status::NOT_FOUND);
    assert_eq!(response.headers, Response::text("").headers);
    assert_eq!(response.body, b"gone");
}

#[test]
fn a_new_response_is_empty() {
    let response = Response::new(Status::NO_CONTENT);
    assert_eq!(response.status.code(), 204);
    assert!(response.headers.is_empty() && response.body.is_empty());
}

#[test]
fn the_error_names_the_status() {
    assert_eq!(InvalidStatus.to_string(), "invalid status code");
}
