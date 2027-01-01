//! Runs `cases/test_cookies.tsv` and `cases/test_redirects.tsv`, which the Blood tests also run.

mod common;

use common::{Random, block_on, columns, escape, optional, random_inputs, unescape, write_lines};
use hokuchi::{
    App, BodyStream, Cookie, HttpDate, Method, Remote, Request, Response, Status, TestClient,
};

/// Sets the cookies in the headers `x-set`, and answers with the cookies of the request.
fn cookie_app() -> App {
    let mut app = App::new();
    app.all("*", async |c| {
        let mut response = Response::new(Status::OK);
        let headers = &c.request().headers;
        for cookie in headers.get_all("x-set") {
            response.headers.append("set-cookie", cookie)?;
        }
        let cookies: Vec<_> = headers.get_all("cookie").collect();
        response.body = cookies.join(&b'|');
        Ok(response)
    });
    app
}

/// Creates a `GET` request for a host with a target.
fn get(url: &str) -> Request {
    let slash = url.find('/').expect("a target");
    let mut request = Request::new(Method::Get, &url[slash..]).expect(url);
    request.headers.set("host", &url[..slash]).expect(url);
    request
}

/// Returns the cookies that the second request sends after the answer to the first one has set some.
/// It is `None` if a header cannot have such a value.
fn cookies_after(first: &str, set: &[Vec<u8>], second: &str) -> Option<Vec<u8>> {
    let app = cookie_app();
    let mut client = TestClient::new();
    let mut request = get(first);
    for cookie in set {
        request.headers.append("x-set", cookie).ok()?;
    }
    block_on(client.request(&app, request));
    Some(block_on(client.request(&app, get(second))).body)
}

/// Each line has the URL of a request, the `Set-Cookie` headers of its answer with a `|` between them, the
/// URL of a second request, and its `Cookie` header. `-` means none.
const COOKIES: &str = include_str!("../cases/test_cookies.tsv");

#[test]
fn shared_cookie_cases() {
    for line in COOKIES.lines() {
        let [first, set, second, expected] = columns(line);
        let set: Vec<_> = set.split('|').map(unescape).collect();
        let found = cookies_after(first, &set, second).expect(line);
        let found = (!found.is_empty()).then_some(&found[..]);
        assert_eq!(optional(found), expected, "{line}");
    }
}

/// Answers the URL in the header `x-from` with the status and the `Location` of the other headers. Any other
/// request gets a description of itself.
fn redirect_app() -> App {
    let mut app = App::new();
    app.all("*", redirect_handler).not_found(redirect_handler);
    app
}

async fn redirect_handler(mut c: hokuchi::Context) -> hokuchi::Result {
    let target = match c.request().query_string() {
        Some(query) => format!("{}?{query}", c.request().path()),
        None => c.request().path().to_owned(),
    };
    let body = String::from_utf8(c.take_body())?;
    let headers = &c.request().headers;
    let text = |name| str::from_utf8(headers.get(name).unwrap_or(b"-"));
    if text("x-from")? == target {
        let status = Status::new(text("x-status")?.parse()?)?;
        let mut response = Response::new(status);
        if let Some(location) = headers.get("x-location") {
            response.headers.set("location", location)?;
        }
        return Ok(response);
    }
    let body = if body.is_empty() { "-" } else { &body };
    let mut response = Response::new(Status::OK);
    let method = c.request().method.as_str();
    // The answer to a `HEAD` request has no body.
    let seen = format!("{method} {target} {body} {}", text("content-type")?);
    response.headers.set("x-seen", seen)?;
    Ok(response)
}

/// Returns the description of the request after a redirect, or the status if there is none.
fn redirected(line: [&str; 4], location: Option<&[u8]>) -> Option<String> {
    let [method, host, target, status] = line;
    let mut request = Request::new(method.parse().ok()?, target).ok()?;
    for (name, value) in [
        ("host", host),
        ("content-type", "text/plain"),
        ("content-language", "en"),
        ("x-from", target),
        ("x-status", status),
    ] {
        request.headers.set(name, value).ok()?;
    }
    if let Some(location) = location {
        request.headers.set("x-location", location).ok()?;
    }
    request.body = b"body".to_vec();
    let mut client = TestClient::new();
    client.max_redirects = 1;
    let response = block_on(client.request(&redirect_app(), request));
    Some(match response.headers.get("x-seen") {
        Some(seen) => escape(seen),
        None => response.status.code().to_string(),
    })
}

/// Each line has the method, the host and the target of a request, the status and the `Location` of its
/// answer, and the method, the target, the body and the type of the next request. `-` means none. If the
/// client returns the redirect, the last column has its status.
const REDIRECTS: &str = include_str!("../cases/test_redirects.tsv");

#[test]
fn shared_redirect_cases() {
    for line in REDIRECTS.lines() {
        let [method, host, target, status, location, expected] = columns(line);
        let location = (location != "-").then(|| unescape(location));
        let found = redirected([method, host, target, status], location.as_deref());
        assert_eq!(found.as_deref(), Some(expected), "{line}");
    }
}

#[test]
fn a_login_works_across_requests() {
    let mut app = App::new();
    app.get("/", async |c| {
        let user = c.request().cookie("__Host-user").unwrap_or("nobody");
        c.text(format!("{user} at {}", c.request().headers.len()))
    });
    app.post("/login", async |c| {
        let mut cookie = Cookie::new("__Host-user", "mio");
        cookie.secure = true;
        cookie.max_age = Some(3600);
        let mut response = c.redirect("/welcome")?;
        response.set_cookie(&cookie)?;
        Ok(response)
    });
    app.get("/welcome", async |c| c.redirect("/"));
    app.post("/logout", async |c| {
        let mut cookie = Cookie::new("__Host-user", "");
        cookie.secure = true;
        let mut response = c.text("Bye")?;
        response.delete_cookie(&cookie)?;
        Ok(response)
    });
    let request = |method, target| Request::new(method, target).expect("a valid target");

    // Without a limit on redirects, the client returns the first one.
    let mut client = TestClient::new();
    let response = block_on(client.request(&app, request(Method::Post, "/login")));
    assert_eq!(response.status, Status::FOUND);
    assert_eq!(response.headers.get("location"), Some(&b"/welcome"[..]));
    assert_eq!(client.cookie("__Host-user"), Some("mio"));
    assert_eq!(client.cookie("user"), None);
    let response = block_on(client.request(&app, request(Method::Get, "/")));
    assert_eq!(response.body, b"mio at 2");

    let mut other = TestClient::new();
    let response = block_on(other.request(&app, request(Method::Get, "/")));
    assert_eq!(response.body, b"nobody at 1");

    other.max_redirects = 1;
    let response = block_on(other.request(&app, request(Method::Post, "/login")));
    assert_eq!(response.headers.get("location"), Some(&b"/"[..]));
    other.max_redirects = 2;
    let response = block_on(other.request(&app, request(Method::Post, "/login")));
    assert_eq!(response.body, b"mio at 2");

    block_on(client.request(&app, request(Method::Post, "/logout")));
    assert_eq!(client.cookie("__Host-user"), None);
    assert_eq!(other.cookie("__Host-user"), Some("mio"));
}

#[test]
fn a_cookie_expires() {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = now.expect("after 1970").as_secs() as i64;
    let date = |seconds| HttpDate::from_unix_seconds(now + seconds).expect("a valid date");
    for (expires, expected) in [(date(-2), &b""[..]), (date(60), b"a=1")] {
        let set = [format!("a=1; Expires={expires}").into_bytes()];
        let found = cookies_after("localhost/", &set, "localhost/");
        assert_eq!(found.as_deref(), Some(expected), "{expires}");
    }
}

#[test]
fn a_cookie_has_at_most_4096_bytes() {
    for (length, is_kept) in [(4095, true), (4096, false)] {
        let set = [format!("a={}", "x".repeat(length)).into_bytes()];
        let found = cookies_after("localhost/", &set, "localhost/").expect("a valid header");
        assert_eq!(!found.is_empty(), is_kept, "{length}");
    }
}

/// The app gets the cookies of the test before the kept ones, also after a redirect, and the address.
#[test]
fn a_request_keeps_its_own_cookies() {
    let mut app = App::new();
    app.get("/", async |c| {
        let mut response = c.redirect("/next")?;
        response.set_cookie(&Cookie::new("a", "kept"))?;
        Ok(response)
    });
    app.get("/next", async |c| {
        assert_eq!(c.request().remote, Some(Remote::Unix));
        let cookies: Vec<_> = c.request().headers.get_all("cookie").collect();
        c.text(String::from_utf8(cookies.join(&b'|'))?)
    });
    let mut client = TestClient::new();
    client.max_redirects = 1;
    let mut request = Request::new(Method::Get, "/").expect("a valid target");
    request.headers.append("cookie", "a=own").expect("valid");
    request.remote = Some(Remote::Unix);
    let response = block_on(client.request(&app, request));
    assert_eq!(response.body, b"a=own|a=kept");
}

/// A `POST` request becomes `GET` after the status 302 and leaves its body behind, but not after 307.
#[test]
fn a_body_in_pieces_is_sent_once() {
    let mut app = App::new();
    app.stream_requests("/*");
    app.all("/next", async |mut c| {
        let piece = c.read().await?;
        c.text(format!("{piece:?}"))
    });
    app.post("/:status", async |mut c| {
        assert_eq!(c.read().await?.as_deref(), Some(&b"piece"[..]));
        let status = c.param("status").unwrap_or_default().parse()?;
        Ok(Response::redirect("/next")?.with_status(Status::new(status)?))
    });
    let mut client = TestClient::new();
    client.max_redirects = 1;
    for (target, status, body) in [("/302", 200, &b"None"[..]), ("/307", 307, b"")] {
        let mut request = Request::new(Method::Post, target).expect("a valid target");
        request.stream = Some(BodyStream::new(async |mut out| out.write("piece").await));
        let response = block_on(client.request(&app, request));
        assert_eq!(response.status.code(), status);
        assert_eq!(response.body, body);
    }
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "scripts/fuzz-editions.mjs runs it"]
fn write_random_test_client_cases() {
    const COOKIE_PARTS: [&[u8]; 25] = [
        b";",
        b"; ",
        b"=",
        b" ",
        b"\t",
        b"/",
        b".",
        b"-",
        b"a=1",
        b"a=2; Path=/",
        b"; Path=/admin",
        b"; Path=/admin/",
        b"; Domain=example.com",
        b"; Domain=.www.example.com",
        b"; Max-Age=0",
        b"; Max-Age=99999999999999999999",
        b"; Expires=Thu, 01 Jan 1970 00:00:00 GMT",
        b"; Expires=1 Jan 71 0:0:0",
        b"-1971 ",
        b"feb",
        b"; SameSite=None",
        b"; Secure",
        b"__Host-",
        b"\xc3\xa9",
        b"\xff",
    ];
    const URLS: [&str; 8] = [
        "localhost/",
        "localhost/admin",
        "localhost/admin/users",
        "example.com/admin/",
        "www.example.com/",
        "www.example.com:8080/admin/users",
        "127.0.0.1/",
        "127.0.0.1/administrators",
    ];
    let mut random = Random::from_env();
    let inputs = COOKIES.lines().map(|line| columns::<4>(line)[1]);
    let inputs: Vec<_> = inputs.map(unescape).collect();
    let lines = random_inputs(&inputs, &COOKIE_PARTS).filter_map(|set| {
        let set: Vec<_> = set
            .split(|byte| *byte == b'|')
            .map(<[u8]>::to_vec)
            .collect();
        let first = random.pick(&URLS);
        // Two different hosts share few cookies.
        let second = if random.below(2) == 0 {
            first
        } else {
            random.pick(&URLS)
        };
        let cookies = cookies_after(first, &set, second)?;
        let cookies = (!cookies.is_empty()).then_some(&cookies[..]);
        let set: Vec<_> = set.iter().map(|cookie| escape(cookie)).collect();
        let set = set.join("|");
        Some(format!("{first}\t{set}\t{second}\t{}\n", optional(cookies)))
    });
    write_lines("test_cookies.tsv", &lines.collect::<String>());

    const LOCATION_PARTS: [&[u8]; 20] = [
        b"/",
        b"//",
        b"\\",
        b".",
        b"..",
        b"%2e",
        b"%2E%2e",
        b"/../",
        b"?",
        b"#",
        b":",
        b"@",
        b"http://",
        b"https:",
        b"localhost",
        b"localhost:443",
        b":80",
        b" ",
        b"\xc3\xa9",
        b"\xff",
    ];
    let mut random = Random::from_env();
    let inputs = REDIRECTS.lines().map(|line| columns::<6>(line)[4]);
    let inputs: Vec<_> = inputs.map(unescape).collect();
    let lines = random_inputs(&inputs, &LOCATION_PARTS).filter_map(|location| {
        let start = [
            random.pick(&["GET", "HEAD", "POST", "PUT", "OPTIONS"]),
            random.pick(&["localhost", "LOCALHOST:443", "localhost:80", "example.com"]),
            random.pick(&["/", "/a/b", "/a/b?c=1", "/a/", "/a//b"]),
            random.pick(&["301", "302", "303", "307", "308"]),
        ];
        let found = redirected(start, Some(&location))?;
        let start = start.join("\t");
        Some(format!("{start}\t{}\t{found}\n", optional(Some(&location))))
    });
    write_lines("test_redirects.tsv", &lines.collect::<String>());
}

#[test]
fn a_request_without_a_host_goes_to_localhost() {
    let mut app = App::new();
    app.get("/", async |c| {
        let hosts: Vec<_> = c.request().headers.get_all("host").collect();
        c.text(String::from_utf8(hosts.join(&b'|'))?)
    });
    let mut client = TestClient::new();
    let request = Request::new(Method::Get, "/").expect("a valid target");
    let mut other = request.clone();
    let response = block_on(client.request(&app, request));
    assert_eq!(response.body, b"localhost");
    other.headers.append("host", "example.com").expect("valid");
    let response = block_on(client.request(&app, other));
    assert_eq!(response.body, b"example.com");
}

#[test]
fn a_host_that_is_not_text_sets_no_cookie() {
    let mut client = TestClient::new();
    let mut request = Request::new(Method::Get, "/").expect("a valid target");
    request.headers.append("host", b"\xff").expect("valid");
    request.headers.append("x-set", "a=1").expect("valid");
    let response = block_on(client.request(&cookie_app(), request));
    assert_eq!(response.headers.get("set-cookie"), Some(&b"a=1"[..]));
    assert_eq!(client.cookie("a"), None);
}
