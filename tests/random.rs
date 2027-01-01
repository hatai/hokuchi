//! Checks that a handler can use `random_bytes`.

mod common;

use common::block_on;
use hokuchi::{App, Base64, Method, Request, Status, random_bytes};

#[test]
fn a_handler_makes_a_new_token_for_each_request() {
    let mut app = App::new();
    app.get("/", async |c| {
        c.text(Base64::UrlNoPad.encode(random_bytes::<32>()?))
    });
    let answer = || {
        let request = Request::new(Method::Get, "/").expect("a request");
        block_on(app.request(request))
    };
    let (first, second) = (answer(), answer());
    assert_eq!(first.status, Status::OK);
    assert_eq!(first.body.len(), 43);
    assert_ne!(first.body, second.body);
}
