//! Runs `cases/auth.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns, escape, optional, random_inputs, unescape, write_lines};
use hokuchi::{
    App, AppOptions, BasicCredentials, Context, Error, Method, Request, Response, Status,
    basic_auth, basic_auth_with, bearer_auth, bearer_auth_with, insufficient_scope, some,
};

const RULES: [&str; 4] = ["basic", "basic-check", "bearer", "bearer-check"];

fn app() -> App<(), String> {
    let mut app = App::with_state((), AppOptions::default());
    let users = [
        ("mio", "secret"),
        ("zoe", "a:b"),
        ("渚", "ひみつ"),
        ("", "empty name"),
        ("nopass", ""),
        // A user can be in the list twice.
        ("mio", "secret"),
    ];
    app.middleware("/basic", basic_auth("Notes", &users));
    app.get("/basic", async |c| {
        let login = c.request().basic_credentials().expect("credentials");
        let is_empty = login.username.is_empty();
        c.text(if is_empty { "nobody" } else { &login.username })
    });
    let check = async |mut c: Context<(), String>, login: BasicCredentials| {
        if login.username == "broken" {
            return Err(Error::new("no database"));
        }
        c.vars = login.username;
        Ok((login.password.len() > 8).then_some(c))
    };
    app.middleware("/basic-check", basic_auth_with("Notes", check));
    app.get("/basic-check", async |c| c.text(&c.vars));

    let realm = "a \"b\" \\";
    let tokens = ["abc.DEF-1", "_~+/9==", "abc.DEF-1"];
    app.middleware("/bearer", bearer_auth(realm, &tokens));
    app.get("/bearer", async |c| c.text("welcome"));
    let check = async |mut c: Context<(), String>, token: String| match &*token {
        "mio" => {
            c.vars = token;
            Ok(Some(c))
        }
        "reader" => Err(insufficient_scope("a \"b\" \\", "write \"all\"")),
        "broken" => Err(Error::new("no database")),
        _ => Ok(None),
    };
    app.middleware("/bearer-check", bearer_auth_with(realm, check));
    app.get("/bearer-check", async |c| c.text(&c.vars));
    app
}

/// Returns the response, or `None` if a header cannot have the value.
fn ask(app: &App<(), String>, rule: &str, authorization: Option<&[u8]>) -> Option<Response> {
    let mut request = Request::new(Method::Get, format!("/{rule}")).expect("a valid target");
    if let Some(value) = authorization {
        request.headers.append("authorization", value).ok()?;
    }
    Some(block_on(app.request(request)))
}

fn challenge_of(response: &Response) -> &str {
    let challenge = response.headers.get("www-authenticate").unwrap_or(b"-");
    str::from_utf8(challenge).expect("UTF-8")
}

/// Each line has the rule, the header `Authorization`, the status, the header `WWW-Authenticate`, and the
/// body. `-` means no header.
const CASES: &str = include_str!("../cases/auth.tsv");

#[test]
fn shared_auth_cases() {
    let app = app();
    for line in CASES.lines() {
        let [rule, authorization, status, challenge, body] = columns(line);
        let authorization = (authorization != "-").then(|| unescape(authorization));
        let response = ask(&app, rule, authorization.as_deref()).expect("a valid value");
        assert_eq!(response.status.code().to_string(), status, "{line}");
        assert_eq!(challenge_of(&response), challenge, "{line}");
        assert_eq!(response.body, unescape(body), "{line}");
    }
}

#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_auth_cases() {
    const PARTS: [&[u8]; 9] = [
        b"Basic ", b"Bearer ", b" ", b"=", b"==", b"Og", b"/", b"~", b"\xff",
    ];
    let inputs: Vec<_> = CASES
        .lines()
        .map(|line| unescape(columns::<5>(line)[1]))
        .collect();
    let app = app();
    let mut rules = RULES.iter().cycle();
    let mut text = String::new();
    for value in random_inputs(&inputs, &PARTS) {
        let rule = rules.next().expect("a rule");
        if let Some(response) = ask(&app, rule, Some(&value)) {
            let (value, body) = (optional(Some(&value)), escape(&response.body));
            let (status, challenge) = (response.status.code(), challenge_of(&response));
            text += &format!("{rule}\t{value}\t{status}\t{challenge}\t{body}\n");
        }
    }
    write_lines("auth.tsv", &text);
}

#[test]
fn an_invalid_realm_is_an_error() {
    let mut app: App = App::new();
    app.middleware("/basic", basic_auth("a\nb", &[("mio", "secret")]));
    app.middleware("/bearer", bearer_auth("a\nb", &["token"]));
    for path in ["/basic", "/bearer"] {
        let request = Request::new(Method::Get, path).expect("a valid target");
        let response = block_on(app.request(request));
        assert_eq!(response.status, Status::INTERNAL_SERVER_ERROR);
    }
}

#[test]
fn two_headers_are_no_login() {
    let app = app();
    for (rule, value) in [
        ("basic", "Basic bWlvOnNlY3JldA=="),
        ("bearer", "Bearer abc.DEF-1"),
    ] {
        let mut request = Request::new(Method::Get, format!("/{rule}")).expect("a valid target");
        request
            .headers
            .append("authorization", value)
            .expect("a valid value");
        assert_eq!(block_on(app.request(request.clone())).status, Status::OK);
        request
            .headers
            .append("authorization", value)
            .expect("a valid value");
        assert_eq!(block_on(app.request(request)).status, Status::UNAUTHORIZED);
    }
}

#[test]
fn an_error_handler_can_answer_the_refusal() {
    let mut app: App = App::new();
    app.middleware("*", bearer_auth("Notes", &["token"]));
    app.on_error(async |error, c| {
        let text = format!("Sorry: {error}");
        let mut response = error.into_response();
        response.body = c.text(text)?.body;
        Ok(response)
    });
    let request = Request::new(Method::Get, "/").expect("a valid target");
    let response = block_on(app.request(request));
    assert_eq!(response.status, Status::UNAUTHORIZED);
    let challenge = response.headers.get("www-authenticate");
    assert_eq!(challenge, Some(&b"Bearer realm=\"Notes\""[..]));
    assert_eq!(str::from_utf8(&response.body), Ok("Sorry: Unauthorized"));
}

#[test]
fn a_client_can_choose_how_it_signs_in() {
    let mut app: App = App::new();
    let basic = basic_auth("Notes", &[("mio", "secret")]);
    app.middleware("*", some(bearer_auth("Notes", &["token"]), basic));
    app.get("/", async |c| c.text("Hello"));
    // A refusal has the header of the last part.
    let basic = "Basic realm=\"Notes\", charset=\"UTF-8\"";
    for (value, status, challenge) in [
        ("Bearer token", Status::OK, "-"),
        ("Basic bWlvOnNlY3JldA==", Status::OK, "-"),
        ("Bearer other", Status::UNAUTHORIZED, basic),
    ] {
        let mut request = Request::new(Method::Get, "/").expect("a valid target");
        request
            .headers
            .append("authorization", value)
            .expect("valid");
        let response = block_on(app.request(request));
        assert_eq!(response.status, status, "{value}");
        assert_eq!(challenge_of(&response), challenge, "{value}");
    }
}

#[test]
fn the_debug_format_hides_the_password() {
    let login = BasicCredentials {
        username: "mio".into(),
        password: "secret".into(),
    };
    let text = format!("{login:?}");
    assert_eq!(text, "BasicCredentials { username: \"mio\", .. }");
}
