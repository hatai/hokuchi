//! Runs `cases/secure_headers.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns, headers};
use hokuchi::{App, Error, Method, Request, Response, SecureHeaders, Status, secure_headers};

fn no_headers() -> SecureHeaders {
    SecureHeaders {
        cross_origin_embedder_policy: None,
        cross_origin_resource_policy: None,
        cross_origin_opener_policy: None,
        origin_agent_cluster: None,
        referrer_policy: None,
        strict_transport_security: None,
        x_content_type_options: None,
        x_dns_prefetch_control: None,
        x_download_options: None,
        x_frame_options: None,
        x_permitted_cross_domain_policies: None,
        x_xss_protection: None,
        permissions_policy: None,
        overwrite: true,
        remove_powered_by: true,
    }
}

fn options(name: &str) -> SecureHeaders {
    let value = |value: &str| Some(value.to_owned());
    match name {
        "default" => SecureHeaders::default(),
        "keep" => SecureHeaders {
            overwrite: false,
            remove_powered_by: false,
            ..SecureHeaders::default()
        },
        "none" => no_headers(),
        "spaces" => SecureHeaders {
            x_frame_options: value(" DENY\t"),
            ..no_headers()
        },
        _ => SecureHeaders {
            cross_origin_embedder_policy: value("require-corp"),
            cross_origin_resource_policy: value("cross-origin"),
            cross_origin_opener_policy: value("same-origin-allow-popups"),
            origin_agent_cluster: value("?0"),
            referrer_policy: value("same-origin"),
            strict_transport_security: value("max-age=60"),
            x_content_type_options: value("a"),
            x_dns_prefetch_control: value("on"),
            x_download_options: value("b"),
            x_frame_options: value("DENY"),
            x_permitted_cross_domain_policies: value("all"),
            x_xss_protection: value("1"),
            permissions_policy: value("camera=(), geolocation=(self)"),
            overwrite: true,
            remove_powered_by: true,
        },
    }
}

/// The handler answers with the headers of the request.
fn app_for(options: SecureHeaders) -> App {
    let mut app = App::new();
    app.middleware("*", secure_headers(options));
    app.get("/", async |c| {
        let mut response = Response::new(Status::OK);
        response.headers = c.request().headers.clone();
        Ok(response)
    });
    app.get("/error", async |_| Err(Error::new("an example")));
    app
}

/// Each line has the options, the headers of the handler, and the headers of the response. `-` means none.
#[test]
fn shared_secure_headers_cases() {
    for line in include_str!("../cases/secure_headers.tsv").lines() {
        let [name, given, expected] = columns(line);
        let mut request = Request::new(Method::Get, "/").expect("a valid target");
        request.headers = headers(given);
        let response = block_on(app_for(options(name)).request(request));
        assert_eq!(response.headers, headers(expected), "{line}");
    }
}

#[test]
fn an_error_gets_the_headers_too() {
    let app = app_for(SecureHeaders::default());
    for (path, status) in [
        ("/error", Status::INTERNAL_SERVER_ERROR),
        ("/missing", Status::NOT_FOUND),
    ] {
        let request = Request::new(Method::Get, path).expect("a valid target");
        let response = block_on(app.request(request));
        assert_eq!(response.status, status);
        let value = response.headers.get("x-content-type-options");
        assert_eq!(value, Some(&b"nosniff"[..]));
    }
}

#[test]
fn an_invalid_value_is_an_error() {
    let mut app = app_for(SecureHeaders {
        permissions_policy: Some("camera=()\nset-cookie: a=1".into()),
        ..SecureHeaders::default()
    });
    app.on_error(async |error, c| c.text(error.to_string()));
    let request = Request::new(Method::Get, "/").expect("a valid target");
    let response = block_on(app.request(request));
    assert_eq!(response.status, Status::INTERNAL_SERVER_ERROR);
    let expected = "invalid value of the header \"permissions-policy\"";
    assert_eq!(str::from_utf8(&response.body), Ok(expected));
}

#[test]
fn the_middleware_that_was_added_first_wins() {
    let mut app: App = App::new();
    app.middleware("/images/*", secure_headers(options("changed")));
    app.middleware("*", secure_headers(SecureHeaders::default()));
    app.get("/images/a", async |c| c.text("An image"));
    let request = Request::new(Method::Get, "/images/a").expect("a valid target");
    let response = block_on(app.request(request));
    let values: Vec<_> = response
        .headers
        .get_all("cross-origin-resource-policy")
        .collect();
    assert_eq!(values, [b"cross-origin"]);
}
