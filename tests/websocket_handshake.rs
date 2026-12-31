//! Runs `cases/websocket_handshakes.tsv`, which the Blood tests also run.

mod common;

use common::{columns, escape, headers};
use hokuchi::{Error, Request, websocket_handshake};

/// Each line has the method and the headers of a request, the subprotocols of the app, and the status, the
/// headers and the body of the response. `-` means none.
#[test]
fn shared_websocket_handshake_cases() {
    for line in include_str!("../cases/websocket_handshakes.tsv").lines() {
        let [method, sent, protocols, status, expected, body] = columns(line);
        let method = method.parse().expect("a method");
        let mut request = Request::new(method, "/").expect("a valid target");
        request.headers = headers(sent);
        let protocols: Vec<_> = protocols.split(',').filter(|name| *name != "-").collect();
        let response =
            websocket_handshake(&request, &protocols).unwrap_or_else(Error::into_response);
        assert_eq!(response.status.code().to_string(), status, "{line}");
        assert_eq!(response.headers, headers(expected), "{line}");
        assert_eq!(escape(&response.body), body, "{line}");
    }
}

#[test]
fn the_error_of_a_refused_handshake_has_the_status() {
    let request = Request::new(hokuchi::Method::Get, "/").expect("a valid target");
    let error = websocket_handshake(&request, &[]).expect_err("no WebSocket");
    assert_eq!(error.status().map(|status| status.code()), Some(426));
    assert_eq!(error.to_string(), "this address needs a WebSocket");
}
