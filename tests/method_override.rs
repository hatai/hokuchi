//! Runs `cases/method_override.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns, optional, random_inputs, unescape, write_lines};
use hokuchi::{App, AppOptions, Context, MethodOverride, Request};

fn app_for(name: &str) -> App {
    let method_override = match name {
        "form" => Some(MethodOverride::Form("_method".into())),
        "header" => Some(MethodOverride::Header("x-method".into())),
        "query" => Some(MethodOverride::Query("_method".into())),
        _ => None,
    };
    let options = AppOptions {
        method_override,
        ..AppOptions::default()
    };
    let mut app = App::with_options(options);
    let show = async |c: Context| c.text(c.request().method.as_str());
    app.put("/", async move |c| {
        c.text(format!("route {}", c.request().method.as_str()))
    });
    app.all("/", show);
    app
}

/// Returns the method that the handler sees, or `None` if a header cannot have a value.
fn answer(
    name: &str,
    method: &str,
    target: &str,
    header: Option<&[u8]>,
    content_type: Option<&[u8]>,
    body: &[u8],
) -> Option<String> {
    let method = method.parse().expect("a valid method");
    let mut request = Request::new(method, target).expect("a valid target");
    for (name, value) in [("x-method", header), ("content-type", content_type)] {
        if let Some(value) = value {
            request.headers.append(name, value).ok()?;
        }
    }
    request.body = body.to_vec();
    let response = block_on(app_for(name).request(request));
    let method = String::from_utf8(response.body).expect("UTF-8");
    // The router must see the new method too.
    let route = method.strip_prefix("route ");
    assert_eq!(route.is_some(), method.ends_with("PUT"));
    Some(route.unwrap_or(&method).to_owned())
}

/// Each line has the option, the method, the target, the header `x-method`, the content type, the body,
/// and the method that the handler sees. `-` means none.
const CASES: &str = include_str!("../cases/method_override.tsv");

#[test]
fn shared_method_override_cases() {
    for line in CASES.lines() {
        let [name, method, target, header, content_type, body, expected] = columns(line);
        let value = |text: &str| (text != "-").then(|| unescape(text));
        let (header, content_type) = (value(header), value(content_type));
        let answer = answer(
            name,
            method,
            target,
            header.as_deref(),
            content_type.as_deref(),
            &unescape(body),
        );
        assert_eq!(answer.as_deref(), Some(expected), "{line}");
    }
}

#[test]
fn the_outer_app_decides_for_a_mounted_one() {
    for (outer, inner, expected) in [("query", "none", "DELETE"), ("none", "query", "POST")] {
        let mut app = app_for(outer);
        app.route("/inner", app_for(inner));
        let request = Request::new(hokuchi::Method::Post, "/inner?_method=DELETE");
        let response = block_on(app.request(request.expect("a valid target")));
        assert_eq!(str::from_utf8(&response.body), Ok(expected));
    }
}

#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_method_override_cases() {
    const PARTS: [&[u8]; 9] = [
        b"_method=",
        b"&",
        b"DELETE",
        b"put",
        b"PATCH",
        b"%50",
        b"+",
        b" ",
        b"a",
    ];
    const TYPE: &str = "application/x-www-form-urlencoded";
    let inputs = CASES.lines().map(columns::<7>);
    let inputs = inputs.flat_map(|line| [unescape(line[3]), unescape(line[5])]);
    let inputs: Vec<_> = inputs.collect();
    let mut text = String::new();
    for value in random_inputs(&inputs, &PARTS) {
        if let Some(method) = answer("header", "POST", "/", Some(&value), None, b"") {
            text += &format!(
                "header\tPOST\t/\t{}\t-\t\"\"\t{method}\n",
                optional(Some(&value))
            );
        }
        let method =
            answer("form", "POST", "/", None, Some(TYPE.as_bytes()), &value).expect("valid");
        text += &format!(
            "form\tPOST\t/\t-\t{TYPE}\t{}\t{method}\n",
            common::escape(&value)
        );
    }
    write_lines("method_override.tsv", &text);
}
