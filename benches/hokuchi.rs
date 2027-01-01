//! The benchmarks of the Rust edition. `blood/bench_tests.blood` has the same ones for Blood.
//!
//! `scripts/bench.mjs` runs both and compares them. This program prints one line for each
//! benchmark: its name, a tab, and the median time of one iteration in nanoseconds. An argument
//! selects the benchmarks whose name contains it.

use hokuchi::{
    Accept, App, Base64, Conditions, Cookie, CookieKeys, FieldLimits, Headers, HmacSha256,
    HttpDate, Json, Limits, LogFormat, LogLevel, LogRecord, Method, Multipart, MultipartEvent,
    MultipartLimits, Request, RequestParser, Response, Router, SameSite, Sha256, SseEvent, Status,
    etag, gzip,
};
use hokuchi_runtime::{Broadcast, channel};
use std::{
    hint::black_box,
    pin::pin,
    task::{Context, Poll, Waker},
    time::{Duration, Instant, SystemTime},
};

/// The members of the article that `valid_json` reads, and two that it does not know.
const ARTICLE: &str = r#"{"id":"a1b2c3","title":"Hello from hokuchi","likes":42,"published":true,"tags":["rust","blood","web"],"author":{"name":"Mio","id":7}}"#;

const SAMPLES: usize = 5;
const MIN_SAMPLE: Duration = Duration::from_millis(20);

const BROWSER_REQUEST: &[u8] = b"GET /search?q=blood HTTP/1.1\r\nHost: example.com\r\nUser-Agent: Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36\r\nAccept: text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8\r\nAccept-Language: ja,en-US;q=0.9,en;q=0.8\r\nAccept-Encoding: gzip, deflate, br, zstd\r\nConnection: keep-alive\r\nCookie: session=0123456789abcdef0123456789abcdef\r\nReferer: https://example.com/\r\n\r\n";

const JSON_BODY: &str = r#"{"id": 48213, "title": "Mother of pearl", "draft": false, "score": 4.75, "author": {"id": 77, "name": "Hanako", "email": "hanako@example.com"}, "tags": ["craft", "lacquer", "inlay"], "summary": "How a thin layer of shell gets its colors.\nThe answer is \"interference\".", "comments": [{"id": 1, "text": "Beautiful, and well explained.", "likes": 12}, {"id": 2, "text": "螺鈿 is my favorite.", "likes": 3}], "next": null}"#;

struct Article {
    id: u64,
    title: String,
    draft: bool,
    score: f64,
    author: Author,
    tags: Vec<String>,
    summary: String,
    comments: Vec<Comment>,
    next: Option<u64>,
}

struct Author {
    id: u64,
    name: String,
    email: String,
}

struct Comment {
    id: u64,
    text: String,
    likes: u32,
}

hokuchi::json_object!(Article {
    id,
    title,
    draft,
    score,
    author,
    tags,
    summary,
    comments,
    next
});
hokuchi::json_object!(Author { id, name, email });
hokuchi::json_object!(Comment { id, text, likes });

fn main() {
    bench("method_parse", |iterations| {
        let names = ["GET", "POST", "DELETE", "BREW"];
        let mut known = 0u64;
        for i in 0..iterations {
            if names[black_box((i % 4) as usize)].parse::<Method>().is_ok() {
                known = known.wrapping_add(1);
            }
        }
        known
    });

    // Builds the headers of a typical browser request.
    bench("headers_append", |iterations| {
        let mut total = 0u64;
        for _ in 0..iterations {
            total = total.wrapping_add(black_box(&request_headers()).len() as u64);
        }
        total
    });

    // Looks up the last header, then one that is missing.
    bench("headers_get", |iterations| {
        let headers = request_headers();
        let names = ["Cookie", "Authorization"];
        let mut found = 0u64;
        for i in 0..iterations {
            if headers.get(names[black_box((i % 2) as usize)]).is_some() {
                found = found.wrapping_add(1);
            }
        }
        found
    });

    // Parses the body of a typical API request.
    bench("json_parse", |iterations| {
        let mut total = 0u64;
        for _ in 0..iterations {
            if let Ok(Json::Object(members)) = Json::parse(black_box(JSON_BODY)) {
                total = total.wrapping_add(members.len() as u64);
            }
        }
        total
    });

    // Writes the same body.
    bench("json_encode", |iterations| {
        let value = Json::parse(JSON_BODY).expect("valid JSON");
        let mut total = 0u64;
        for _ in 0..iterations {
            total = total.wrapping_add(black_box(&value).to_string().len() as u64);
        }
        total
    });

    // Reads the same body into structs.
    bench("json_read_struct", |iterations| {
        let mut total = 0u64;
        for _ in 0..iterations {
            if let Ok(article) = hokuchi::from_json::<Article>(black_box(JSON_BODY)) {
                total = total.wrapping_add(black_box(&article).comments.len() as u64);
            }
        }
        total
    });

    // Writes the same structs.
    bench("json_write_struct", |iterations| {
        let article: Article = hokuchi::from_json(JSON_BODY).expect("valid JSON");
        let mut total = 0u64;
        for _ in 0..iterations {
            total = total.wrapping_add(hokuchi::to_json(black_box(&article)).len() as u64);
        }
        total
    });

    // Finds routes without parameters.
    bench("router_static", |iterations| {
        let router = github_router();
        let paths = ["/user", "/search/users"];
        let mut total = 0u64;
        for i in 0..iterations {
            if let Some(found) = router.find(Method::Get, paths[black_box((i % 2) as usize)]) {
                total = total.wrapping_add(*found.handler);
            }
        }
        total
    });

    // Finds routes with parameters, and reads the last one.
    bench("router_param", |iterations| {
        let router = github_router();
        let paths = [
            "/repos/hatai/hokuchi/issues/42",
            "/repos/hatai/hokuchi/pulls/7",
        ];
        let mut total = 0u64;
        for i in 0..iterations {
            if let Some(found) = router.find(Method::Get, paths[black_box((i % 2) as usize)]) {
                total = total.wrapping_add(
                    *found.handler + found.param("number").map_or(0, |value| value.len() as u64),
                );
            }
        }
        total
    });

    // Looks for paths without a route.
    bench("router_missing", |iterations| {
        let router = github_router();
        let paths = ["/repos/hatai/hokuchi/wiki", "/favicon.ico"];
        let mut total = 0u64;
        for i in 0..iterations {
            if let Some(found) = router.find(Method::Get, paths[black_box((i % 2) as usize)]) {
                total = total.wrapping_add(*found.handler);
            }
        }
        total
    });

    // Runs a handler that reads a parameter.
    bench("app_request", |iterations| {
        let mut app = App::new();
        app.get("/users/:id", async |c| {
            c.text(c.param("id").unwrap_or_default())
        });
        let paths = ["/users/42", "/users/7"];
        let mut context = Context::from_waker(Waker::noop());
        let mut total = 0u64;
        for i in 0..iterations {
            let path = paths[black_box((i % 2) as usize)];
            if let Ok(request) = Request::new(Method::Get, path) {
                let response = pin!(app.request(request)).poll(&mut context);
                if let Poll::Ready(response) = response {
                    total = total.wrapping_add(response.body.len() as u64);
                }
            }
        }
        total
    });

    // Runs a handler behind two middlewares, of which one changes the response.
    bench("app_middleware", |iterations| {
        let mut app = App::new();
        app.middleware("*", async |c, next| {
            let mut response = next.run(c).await;
            response.headers.set("x-frame-options", "DENY")?;
            Ok(response)
        });
        app.middleware("/users/*", async |c, next| Ok(next.run(c).await));
        app.get("/users/:id", async |c| {
            c.text(c.param("id").unwrap_or_default())
        });
        let paths = ["/users/42", "/users/7"];
        let mut context = Context::from_waker(Waker::noop());
        let mut total = 0u64;
        for i in 0..iterations {
            let path = paths[black_box((i % 2) as usize)];
            if let Ok(request) = Request::new(Method::Get, path) {
                let response = pin!(app.request(request)).poll(&mut context);
                if let Poll::Ready(response) = response {
                    total = total.wrapping_add(response.body.len() as u64);
                }
            }
        }
        total
    });

    // Runs a handler that reads the address of a client behind two proxies.
    bench("client_ip", |iterations| {
        use hokuchi::{AppOptions, ProxyHeaders, Remote, TrustedProxies};

        let mut apps = [
            ProxyHeaders::Forwarded,
            ProxyHeaders::XForwarded {
                proto: true,
                host: true,
            },
        ]
        .map(|headers| {
            App::with_options(AppOptions {
                trusted_proxies: Some(TrustedProxies {
                    ranges: ["2001:db8::/32", "10.0.0.0/8"]
                        .map(|range| range.parse().expect("a valid range"))
                        .to_vec(),
                    unix: false,
                    headers,
                }),
                ..AppOptions::default()
            })
        });
        for app in &mut apps {
            app.get("/", async |c| match c.request().client_ip() {
                Some(address) if address.is_ipv4() => c.text("IPv4"),
                _ => c.text("another client"),
            });
        }
        let headers = [
            (
                "forwarded",
                "for=192.0.2.7;proto=https;host=example.com, for=10.0.0.2",
            ),
            ("x-forwarded-for", "192.0.2.7, 10.0.0.2"),
            ("x-forwarded-proto", "https"),
            ("x-forwarded-host", "example.com"),
        ];
        let remote = "10.0.0.1:50000".parse().map(Remote::Tcp).ok();
        let mut context = Context::from_waker(Waker::noop());
        let mut total = 0u64;
        for i in 0..iterations {
            let app = &apps[black_box((i % 2) as usize)];
            if let Ok(mut request) = Request::new(Method::Get, "/") {
                for (name, value) in headers {
                    request.headers.append(name, value).expect("valid");
                }
                request.remote = remote;
                let response = pin!(app.request(request)).poll(&mut context);
                if let Poll::Ready(response) = response {
                    total = total.wrapping_add(response.body.len() as u64);
                }
            }
        }
        total
    });

    // Runs the handler of `app_request`, which also logs 100 records that the app does not keep.
    bench("app_log_disabled", |iterations| {
        let mut app = App::new();
        app.get("/users/:id", async |c| {
            for number in 0..100u64 {
                let fields = [("number", number.into()), ("name", "Mio".into())];
                c.log(LogLevel::Debug, "bench", "a record", black_box(&fields));
            }
            c.text(c.param("id").unwrap_or_default())
        });
        let paths = ["/users/42", "/users/7"];
        let mut context = Context::from_waker(Waker::noop());
        let mut total = 0u64;
        for i in 0..iterations {
            let path = paths[black_box((i % 2) as usize)];
            if let Ok(request) = Request::new(Method::Get, path) {
                let response = pin!(app.request(request)).poll(&mut context);
                if let Poll::Ready(response) = response {
                    total = total.wrapping_add(response.body.len() as u64);
                }
            }
        }
        total
    });

    // Writes the record of a request in both formats.
    bench("log_line", |iterations| {
        let formats = [LogFormat::Text, LogFormat::Json];
        let record = LogRecord {
            time: SystemTime::UNIX_EPOCH + Duration::from_millis(1_767_322_800_123),
            level: LogLevel::Info,
            target: "hokuchi",
            message: "request".into(),
            fields: vec![
                ("method", "GET".into()),
                ("path", "/users/42".into()),
                ("status", 200.into()),
                ("duration_ms", 0.042.into()),
            ],
        };
        let mut total = 0u64;
        for i in 0..iterations {
            let line = formats[black_box((i % 2) as usize)].line(black_box(&record));
            total = total.wrapping_add(line.len() as u64);
        }
        total
    });

    // Sends the body of a typical API response with indentation.
    bench("pretty_json", |iterations| {
        let mut app = App::new();
        app.middleware("*", hokuchi::pretty_json)
            .get("/article", async |c| c.json_text(JSON_BODY));
        let mut context = Context::from_waker(Waker::noop());
        let mut total = 0u64;
        for _ in 0..iterations {
            if let Ok(request) = Request::new(Method::Get, black_box("/article?pretty")) {
                let response = pin!(app.request(request)).poll(&mut context);
                if let Poll::Ready(response) = response {
                    total = total.wrapping_add(response.body.len() as u64);
                }
            }
        }
        total
    });

    // Reads and checks a parameter of the path, two of the query and a header.
    bench("valid_text", |iterations| {
        let mut app = App::new();
        app.get("/shops/:id", async |c| {
            let (id, page, sort, agent) = c.valid(|input| {
                let id = input.param::<u32>("id");
                let page = input.query::<Option<u32>>("page");
                let sort = input.query::<String>("sort");
                let agent = input.header::<Option<String>>("user-agent");
                Some((id?, page?, sort?, agent?))
            })?;
            let number = id + page.unwrap_or(1);
            c.text(if agent.is_none() && number > 0 {
                sort
            } else {
                String::new()
            })
        });
        let targets = ["/shops/42?page=2&sort=newest", "/shops/7?sort=oldest"];
        let mut context = Context::from_waker(Waker::noop());
        let mut total = 0u64;
        for i in 0..iterations {
            let target = targets[black_box((i % 2) as usize)];
            if let Ok(request) = Request::new(Method::Get, target) {
                let response = pin!(app.request(request)).poll(&mut context);
                if let Poll::Ready(response) = response {
                    total = total.wrapping_add(response.body.len() as u64);
                }
            }
        }
        total
    });

    // Reads and checks four members of a JSON object, and skips two more.
    bench("valid_json", |iterations| {
        let mut app = App::new();
        app.post("/articles", async |c| {
            let (title, likes, published, tags) = c.valid(|input| {
                let title = input.json::<String>("title");
                let likes = input.json::<u32>("likes");
                let published = input.json::<bool>("published");
                let tags = input.json_as::<Vec<String>>("tags", "a list of texts");
                Some((title?, likes?, published?, tags?))
            })?;
            let is_new = published && likes < 1000 && tags.len() == 3;
            c.text(if is_new { title } else { String::new() })
        });
        let mut context = Context::from_waker(Waker::noop());
        let mut total = 0u64;
        for _ in 0..iterations {
            if let Ok(mut request) = Request::new(Method::Post, "/articles") {
                request.body = black_box(ARTICLE).as_bytes().to_vec();
                let response = pin!(app.request(request)).poll(&mut context);
                if let Poll::Ready(response) = response {
                    total = total.wrapping_add(response.body.len() as u64);
                }
            }
        }
        total
    });

    // Parses the request of a browser.
    bench("http1_parse", |iterations| {
        let mut parser = RequestParser::new(Limits::default());
        let mut total = 0u64;
        for _ in 0..iterations {
            parser.push(black_box(BROWSER_REQUEST));
            if let Ok(Some(message)) = parser.parse() {
                total = total.wrapping_add(message.request.headers.len() as u64);
            }
        }
        total
    });

    // Turns a response with four headers into bytes.
    bench("http1_encode", |iterations| {
        let mut response = Response::text("Hello");
        for (name, value) in [
            ("cache-control", "no-cache"),
            ("x-content-type-options", "nosniff"),
            ("etag", "33a64df551425fcc55e4d42a148795d9f25f89d4"),
        ] {
            response.headers.append(name, value).expect("valid");
        }
        let date = HttpDate::from_unix_seconds(784_111_777).ok();
        let mut out = Vec::new();
        let mut total = 0u64;
        for _ in 0..iterations {
            out.clear();
            response.encode(Method::Get, black_box(true), black_box(date), &mut out);
            total = total.wrapping_add(out.len() as u64);
        }
        total
    });

    // Looks up the last cookie, then one that is missing.
    bench("cookie_get", |iterations| {
        let mut request = Request::new(Method::Get, "/").expect("a valid target");
        let cookies = "theme=dark; lang=ja; _ga=GA1.1.1234567890.1234567890; session=0123456789abcdef0123456789abcdef";
        request.headers.append("cookie", cookies).expect("valid");
        let names = ["session", "missing"];
        let mut total = 0u64;
        for i in 0..iterations {
            if let Some(value) = request.cookie(names[black_box((i % 2) as usize)]) {
                total = total.wrapping_add(value.len() as u64);
            }
        }
        total
    });

    // Chooses between three types with the header of a browser.
    bench("accept_best", |iterations| {
        let mut request = Request::new(Method::Get, "/").expect("a valid target");
        let types =
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8";
        request.headers.append("accept", types).expect("valid");
        let offers = ["application/json", "text/plain", "text/html; charset=UTF-8"];
        let mut total = 0u64;
        for _ in 0..iterations {
            let best = Accept::types(black_box(&request)).best(&offers);
            total = total.wrapping_add(best.map_or(0, str::len) as u64);
        }
        total
    });

    // Answers 304, because the second tag of the client is the current one.
    bench("conditions_not_modified", |iterations| {
        let mut request = Request::new(Method::Get, "/").expect("a valid target");
        let tags = r#""5f1d3b2c-1a0", "5f1d3b2c-1a4""#;
        request
            .headers
            .append("if-none-match", tags)
            .expect("valid");
        let mut total = 0u64;
        for _ in 0..iterations {
            let mut response = Response::html("<p>Hello</p>");
            let tag = response.headers.append("etag", r#""5f1d3b2c-1a4""#);
            tag.expect("a valid header");
            let response = Conditions::of(black_box(&request)).apply(response);
            total = total.wrapping_add(u64::from(black_box(&response).status.code()));
        }
        total
    });

    // Compresses a list of 100 articles, which is 24 KiB of JSON.
    bench("gzip_json", |iterations| {
        let body = article_list(100);
        let mut total = 0u64;
        for _ in 0..iterations {
            total = total.wrapping_add(gzip(black_box(body.as_bytes())).len() as u64);
        }
        total
    });

    // Compresses a list of 4 articles, which is 1 KiB of JSON.
    bench("gzip_small", |iterations| {
        let body = article_list(4);
        let mut total = 0u64;
        for _ in 0..iterations {
            total = total.wrapping_add(gzip(black_box(body.as_bytes())).len() as u64);
        }
        total
    });

    // Hashes a body of 10 KiB in the middleware.
    bench("etag_middleware", |iterations| {
        let mut app = App::new();
        app.middleware("*", etag);
        app.get("/", async |c| c.text("0123456789abcdef".repeat(640)));
        let mut context = Context::from_waker(Waker::noop());
        let mut total = 0u64;
        for _ in 0..iterations {
            if let Ok(request) = Request::new(Method::Get, black_box("/")) {
                let response = pin!(app.request(request)).poll(&mut context);
                if let Poll::Ready(response) = response {
                    total = total.wrapping_add(response.headers.len() as u64);
                }
            }
        }
        total
    });

    // Adds a session cookie to a response.
    bench("cookie_set", |iterations| {
        let mut cookie = Cookie::new("session", "0123456789abcdef0123456789abcdef");
        cookie.max_age = Some(3600);
        cookie.secure = true;
        cookie.http_only = true;
        cookie.same_site = Some(SameSite::Lax);
        let mut total = 0u64;
        for _ in 0..iterations {
            let mut response = Response::new(Status::OK);
            if response.set_cookie(black_box(&cookie)).is_ok() {
                total = total.wrapping_add(black_box(&response).headers.len() as u64);
            }
        }
        total
    });

    // Signs a session cookie and adds it to a response.
    bench("signed_cookie_set", |iterations| {
        let keys = CookieKeys::new("0123456789abcdef0123456789abcdef").expect("a long key");
        let cookie = Cookie::new("session", "0123456789abcdef0123456789abcdef");
        let mut total = 0u64;
        for _ in 0..iterations {
            let mut response = Response::new(Status::OK);
            if response
                .set_signed_cookie(black_box(&cookie), &keys)
                .is_ok()
            {
                total = total.wrapping_add(black_box(&response).headers.len() as u64);
            }
        }
        total
    });

    // Checks the signature of the last cookie.
    bench("signed_cookie_get", |iterations| {
        let keys = CookieKeys::new("0123456789abcdef0123456789abcdef").expect("a long key");
        let cookies = "theme=dark; lang=ja; session=0123456789abcdef0123456789abcdef.LOTbZOaoaKooScLXk_M7e2a8N7NxVGLRASWCt_NZmwE";
        let mut request = Request::new(Method::Get, "/").expect("a valid target");
        request.headers.append("cookie", cookies).expect("valid");
        let mut total = 0u64;
        for _ in 0..iterations {
            let value = request.signed_cookie(black_box("session"), &keys);
            total = total.wrapping_add(value.expect("a valid signature").len() as u64);
        }
        total
    });

    // Writes an event with two lines of data.
    bench("sse_event_text", |iterations| {
        let event = SseEvent {
            event: Some("message".into()),
            id: Some("1024".into()),
            ..SseEvent::new(
                "{\"user\":\"Mio\",\"text\":\"Hello\"}\n{\"user\":\"Ken\",\"text\":\"Hi\"}",
            )
        };
        let mut total = 0u64;
        for _ in 0..iterations {
            if let Ok(text) = black_box(&event).to_text() {
                total = total.wrapping_add(black_box(&text).len() as u64);
            }
        }
        total
    });

    // Reads a chat message and writes it back.
    bench("websocket_echo", |iterations| {
        let frame = client_frame("{\"user\":\"Mio\",\"text\":\"Hello\"}".as_bytes());
        let mut reader = hokuchi::WebSocketReader::new(1024);
        let mut total = 0u64;
        for _ in 0..iterations {
            if let Ok(Some(event)) = reader.read(&mut black_box(&frame[..]))
                && let Ok(frame) = event.to_frame()
            {
                total = total.wrapping_add(black_box(&frame).len() as u64);
            }
        }
        total
    });

    // Reads a message of 64 KiB in the pieces that the server gets.
    bench("websocket_read_large", |iterations| {
        let frame = client_frame("0123456789abcdef".repeat(4096).as_bytes());
        let mut reader = hokuchi::WebSocketReader::new(1 << 20);
        let mut total = 0u64;
        for _ in 0..iterations {
            for mut piece in black_box(&frame).chunks(8192) {
                if let Ok(Some(hokuchi::WebSocketEvent::Message(message))) = reader.read(&mut piece)
                    && let hokuchi::WebSocketMessage::Text(text) = black_box(&message)
                {
                    total = total.wrapping_add(text.len() as u64);
                }
            }
        }
        total
    });

    // Sends a value to a channel and takes it out again.
    bench("channel_pass", |iterations| {
        let (sender, mut receiver) = channel(16);
        let mut context = Context::from_waker(Waker::noop());
        let mut total = 0u64;
        for i in 0..iterations {
            if sender.try_send(black_box(i)).is_ok()
                && let Poll::Ready(Some(value)) = pin!(receiver.recv()).poll(&mut context)
            {
                total = total.wrapping_add(value);
            }
        }
        total
    });

    // Sends a message to four receivers.
    bench("broadcast_send", |iterations| {
        let room = Broadcast::new(16);
        let mut receivers = [(); 4].map(|()| room.receiver());
        let mut context = Context::from_waker(Waker::noop());
        let mut total = 0u64;
        for i in 0..iterations {
            room.send(black_box(i));
            for receiver in &mut receivers {
                if let Poll::Ready(Some(Ok(value))) = pin!(receiver.recv()).poll(&mut context) {
                    total = total.wrapping_add(*value);
                }
            }
        }
        total
    });

    // Writes a date in the preferred format.
    bench("http_date_format", |iterations| {
        let mut total = 0u64;
        for i in 0..iterations {
            if let Ok(date) = HttpDate::from_unix_seconds(black_box(784_111_777 + i as i64)) {
                total = total.wrapping_add(black_box(&date.to_string()).len() as u64);
            }
        }
        total
    });

    // Parses a date in the preferred format, then the other two formats.
    bench("http_date_parse", |iterations| {
        let texts = [
            "Sun, 06 Nov 1994 08:49:37 GMT",
            "Sunday, 06-Nov-94 08:49:37 GMT",
            "Sun Nov  6 08:49:37 1994",
        ];
        let mut total = 0u64;
        for i in 0..iterations {
            if let Ok(date) = HttpDate::parse(texts[black_box((i % 3) as usize)]) {
                total = total.wrapping_add(date.unix_seconds() as u64);
            }
        }
        total
    });

    // Creates a request with a query.
    bench("request_new", |iterations| {
        let mut total = 0u64;
        for i in 0..iterations {
            let target = TARGETS[black_box((i % 2) as usize)];
            if let Ok(request) = Request::new(Method::Get, target) {
                total = total.wrapping_add(black_box(&request).path().len() as u64);
            }
        }
        total
    });

    // Looks up a plain parameter, an encoded one, and one that is missing.
    bench("request_query", |iterations| {
        let request = Request::new(Method::Get, TARGETS[0]).expect("a valid target");
        let names = ["page", "q", "missing"];
        let mut total = 0u64;
        for i in 0..iterations {
            if let Some(value) = request.query(names[black_box((i % 3) as usize)]) {
                total = total.wrapping_add(value.len() as u64);
            }
        }
        total
    });

    // Reads a query string with 4 fields, one of them encoded.
    bench("request_query_fields", |iterations| {
        let request = Request::new(Method::Get, TARGETS[0]).expect("a valid target");
        let mut total = 0u64;
        for _ in 0..iterations {
            if let Ok(fields) = black_box(&request).query_fields(FieldLimits::default()) {
                total = total.wrapping_add(black_box(&fields).len() as u64);
            }
        }
        total
    });

    // Reads a form with a field and a file of 64 KiB, in the pieces that the server gets.
    bench("multipart_parse", |iterations| {
        let form = upload_form();
        let mut total = 0u64;
        for _ in 0..iterations {
            let mut parser = Multipart::new(FORM_TYPE, MultipartLimits::default()).expect("a form");
            for piece in black_box(&form).as_bytes().chunks(8192) {
                parser.push(piece);
                while let Ok(Some(event)) = parser.next_event() {
                    if let MultipartEvent::Content(content) = event {
                        total = total.wrapping_add(black_box(&content).len() as u64);
                    }
                }
            }
            assert_eq!(parser.finish(), Ok(()));
        }
        total
    });

    // Writes 96 bytes as a text of 128 characters, about the length of a token.
    bench("base64_encode", |iterations| {
        let data = "0123456789abcdef".repeat(6);
        let mut total = 0u64;
        for _ in 0..iterations {
            let text = Base64::UrlNoPad.encode(black_box(&data));
            total = total.wrapping_add(black_box(&text).len() as u64);
        }
        total
    });

    // Reads the text of `base64_encode`.
    bench("base64_decode", |iterations| {
        let text = Base64::UrlNoPad.encode("0123456789abcdef".repeat(6));
        let mut total = 0u64;
        for _ in 0..iterations {
            let data = Base64::UrlNoPad.decode(black_box(&text));
            total = total.wrapping_add(black_box(&data).as_ref().map_or(0, Vec::len) as u64);
        }
        total
    });

    // Hashes 1 KiB.
    bench("sha256", |iterations| {
        let data = "0123456789abcdef".repeat(64);
        let mut total = 0u64;
        for _ in 0..iterations {
            let hash = Sha256::digest(black_box(&data));
            total = total.wrapping_add(u64::from(black_box(hash)[0]));
        }
        total
    });

    // Signs the value of a cookie.
    bench("hmac_sha256", |iterations| {
        let key = "0123456789abcdef0123456789abcdef";
        let value = "session=0123456789abcdef0123456789abcdef";
        let mut total = 0u64;
        for _ in 0..iterations {
            let mut hmac = HmacSha256::new(black_box(key));
            hmac.update(black_box(value));
            total = total.wrapping_add(u64::from(black_box(hmac.finish())[0]));
        }
        total
    });

    // Creates a short text response.
    bench("response_text", |iterations| {
        let bodies = ["Hello, World!", "Not Found"];
        let mut total = 0u64;
        for i in 0..iterations {
            let response = Response::text(bodies[black_box((i % 2) as usize)]);
            total = total.wrapping_add(black_box(&response).body.len() as u64);
        }
        total
    });
}

/// Returns the frame that a client sends for this text.
fn client_frame(text: &[u8]) -> Vec<u8> {
    let mask = [0x37, 0xfa, 0x21, 0x3d];
    let mut frame = match text.len() {
        length @ ..126 => vec![0x81, 0x80 | length as u8],
        ..0x1_0000 => unreachable!("no benchmark needs a length of two bytes"),
        length => [&[0x81, 0xff], &(length as u64).to_be_bytes()[..]].concat(),
    };
    frame.extend(mask);
    frame.extend(
        text.iter()
            .zip(mask.iter().cycle())
            .map(|(byte, mask)| byte ^ mask),
    );
    frame
}

const FORM_TYPE: &str = "multipart/form-data; boundary=----WebKitFormBoundary7MA4YWxkTrZu0gW";

fn upload_form() -> String {
    let boundary = "------WebKitFormBoundary7MA4YWxkTrZu0gW";
    let name = "Content-Disposition: form-data; name";
    let lines = "A line of a text file, which has a line break at its end.\r\n".repeat(1111);
    format!(
        "{boundary}\r\n{name}=\"title\"\r\n\r\nMother of pearl\r\n{boundary}\r\n{name}=\"file\"; filename=\"a.txt\"\r\nContent-Type: text/plain\r\n\r\n{lines}\r\n{boundary}--\r\n"
    )
}

const ARTICLE_WORDS: [&str; 24] = [
    "mother", "of", "pearl", "is", "the", "inner", "layer", "some", "shells", "and", "craft",
    "workers", "cut", "it", "into", "thin", "pieces", "for", "lacquer", "boxes", "with", "bright",
    "colors", "螺鈿",
];

/// Writes a JSON array of articles. Their texts repeat words, but rarely whole sentences.
fn article_list(count: usize) -> String {
    let mut body = String::from("[");
    let mut state = 1;
    let mut words = |count: usize| {
        let mut text = String::new();
        for _ in 0..count {
            state = state * 1103 % 65_537;
            text += ARTICLE_WORDS[state % ARTICLE_WORDS.len()];
            text += " ";
        }
        text
    };
    for id in 0..count {
        let (title, summary) = (words(4), words(20));
        let likes = id * id % 997;
        body += &format!(
            "{{\"id\":{id},\"title\":\"{title}\",\"likes\":{likes},\"author\":{{\"name\":\"Hanako\",\"email\":\"hanako{likes}@example.com\"}},\"summary\":\"{summary}\",\"next\":null}},"
        );
    }
    body + "null]"
}

const TARGETS: [&str; 2] = [
    "/api/v1/articles/2026/12/search?q=mother+of%20pearl&page=3&sort=newest&lang=en",
    "/api/v1/articles/2026/12/29/how-to-write-a-web-framework?utm_source=feed",
];

fn github_router() -> Router<u64> {
    let mut router = Router::new();
    for (index, (method, pattern)) in ROUTES.into_iter().enumerate() {
        router
            .add(method, pattern, index as u64)
            .expect("a valid pattern");
    }
    router
}

/// A part of the GitHub API.
const ROUTES: [(Method, &str); 22] = [
    (Method::Get, "/"),
    (Method::Get, "/user"),
    (Method::Get, "/users/:user"),
    (Method::Get, "/users/:user/repos"),
    (Method::Get, "/users/:user/followers"),
    (Method::Get, "/repos/:owner/:repo"),
    (Method::Patch, "/repos/:owner/:repo"),
    (Method::Delete, "/repos/:owner/:repo"),
    (Method::Get, "/repos/:owner/:repo/branches"),
    (Method::Get, "/repos/:owner/:repo/branches/:branch"),
    (Method::Get, "/repos/:owner/:repo/commits"),
    (Method::Get, "/repos/:owner/:repo/commits/:sha"),
    (Method::Get, "/repos/:owner/:repo/issues"),
    (Method::Post, "/repos/:owner/:repo/issues"),
    (Method::Get, "/repos/:owner/:repo/issues/:number"),
    (Method::Get, "/repos/:owner/:repo/issues/:number/comments"),
    (Method::Get, "/repos/:owner/:repo/pulls"),
    (Method::Get, "/repos/:owner/:repo/pulls/:number"),
    (Method::Get, "/search/code"),
    (Method::Get, "/search/repositories"),
    (Method::Get, "/search/users"),
    (Method::Get, "/static/*"),
];

fn request_headers() -> Headers {
    let mut headers = Headers::new();
    for (name, value) in [
        ("Host", "example.com"),
        (
            "User-Agent",
            "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0",
        ),
        (
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        ),
        ("Accept-Language", "en-US,en;q=0.5"),
        ("Accept-Encoding", "gzip, deflate, br, zstd"),
        ("Connection", "keep-alive"),
        ("Cache-Control", "no-cache"),
        ("Cookie", "session=0123456789abcdef0123456789abcdef"),
    ] {
        headers.append(name, value).expect("a valid header");
    }
    headers
}

fn bench(name: &str, run: impl Fn(u64) -> u64) {
    // scripts/bench-count.mjs counts the instructions of one benchmark with a fixed number of iterations.
    if let Ok(iterations) = std::env::var("BENCH_ITERATIONS") {
        if std::env::args().any(|arg| arg == name) {
            black_box(run(iterations.parse().expect("a number of iterations")));
        }
        return;
    }

    // `cargo bench` adds the option `--bench`.
    let mut filters = std::env::args().skip(1).filter(|arg| !arg.starts_with('-'));
    if filters.any(|filter| !name.contains(&filter)) {
        return;
    }

    let time = |iterations| {
        let start = Instant::now();
        black_box(run(black_box(iterations)));
        start.elapsed()
    };

    let mut iterations = 1;
    while time(iterations) < MIN_SAMPLE {
        iterations *= 2;
    }

    let mut samples: Vec<f64> = (0..SAMPLES)
        .map(|_| time(iterations).as_nanos() as f64 / iterations as f64)
        .collect();
    samples.sort_by(f64::total_cmp);
    println!("{name}\t{}", samples[SAMPLES / 2]);
}
