//! Tests the responses with files.

mod common;

use common::{columns, escape, optional, random_inputs, unescape, write_lines};
use hokuchi::{
    App, CacheControl, Context, FileOptions, Method, Request, Response, Status, pretty_json,
};
use hokuchi_runtime::block_on;
use std::{
    fs::{self, File},
    io::{self, Write},
    path::PathBuf,
    time::{Duration, SystemTime},
};

/// Creates an empty folder for one test.
fn folder(name: &str) -> io::Result<PathBuf> {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder)?;
    Ok(folder)
}

/// Serves a folder below `/f`.
fn serve(root: impl Into<PathBuf>) -> App {
    let root = root.into();
    let mut app = App::new();
    app.all("*", move |c| {
        let root = root.clone();
        async move {
            let options = FileOptions {
                prefix: "/f".into(),
                ..FileOptions::default()
            };
            c.files(root, &options).await
        }
    });
    app
}

fn ask(app: &App, method: Method, path: &str, headers: &[(&str, &str)]) -> Response {
    let mut request = Request::new(method, path).expect(path);
    for (name, value) in headers {
        request.headers.append(name, value).expect("valid");
    }
    block_on(async {
        let mut response = app.request(request).await;
        if response.stream.is_some() {
            response.body = response.clone().collect(10_000_000).await?;
        }
        hokuchi::Result::Ok(response)
    })
    .expect("a free file descriptor")
    .expect("the whole body")
}

fn header(response: &Response, name: &str) -> String {
    let value = response.headers.get(name).unwrap_or_default();
    String::from_utf8(value.to_vec()).expect("UTF-8")
}

#[test]
fn head_has_the_length_that_middleware_gives_a_file() -> io::Result<()> {
    let folder = folder("pretty")?;
    fs::write(folder.join("a.json"), "{\"a\":1}")?;
    let mut app = App::new();
    app.middleware("*", pretty_json);
    app.get("/", move |c| {
        let path = folder.join("a.json");
        async move { c.file(path).await }
    });
    let expected = "{\n  \"a\": 1\n}";
    let response = ask(&app, Method::Get, "/?pretty", &[]);
    assert_eq!(response.body, expected.as_bytes());
    let response = ask(&app, Method::Head, "/?pretty", &[]);
    assert!(response.body.is_empty());
    assert_eq!(
        header(&response, "content-length"),
        expected.len().to_string()
    );
    assert_eq!(header(&response, "accept-ranges"), "");
    // The file has other parts than the new text, so a client must not join them.
    let tag = header(&response, "etag");
    let headers = [("range", "bytes=2-"), ("if-range", &*tag)];
    let response = ask(&app, Method::Get, "/", &headers);
    assert_eq!(response.status, Status::PARTIAL_CONTENT);
    let response = ask(&app, Method::Get, "/?pretty", &headers);
    assert_eq!(response.status, Status::OK);
    assert_eq!(response.body, expected.as_bytes());
    let response = ask(&app, Method::Get, "/?pretty", &[("if-none-match", &*tag)]);
    assert_eq!(response.status, Status::NOT_MODIFIED);
    Ok(())
}

#[test]
fn the_ending_of_the_name_decides_the_content_type() -> io::Result<()> {
    let folder = folder("content-types")?;
    for line in include_str!("../cases/content_types.tsv").lines() {
        let [name, expected] = columns(line);
        let path = folder.join(name);
        fs::write(&path, "")?;
        let mut app = App::new();
        app.get("/", move |c| {
            let path = path.clone();
            async move { c.file(path).await }
        });
        let response = ask(&app, Method::Get, "/", &[]);
        assert_eq!(header(&response, "content-type"), expected, "{line}");
    }
    Ok(())
}

#[test]
fn a_file_has_the_status_that_the_handler_sets() {
    let mut app = App::new();
    app.get("/", async |mut c| {
        c.status(Status::FORBIDDEN);
        c.file("tests/files/one.TXT").await
    });
    let response = ask(&app, Method::Get, "/", &[]);
    assert_eq!(response.status, Status::FORBIDDEN);
    assert_eq!(response.body, b"one");
    // Conditions apply only to a success.
    let tag = header(&response, "etag");
    let response = ask(&app, Method::Get, "/", &[("if-none-match", &tag)]);
    assert_eq!(response.status, Status::FORBIDDEN);
    assert_eq!(response.body, b"one");
}

/// Each line has a method, a path, the status, the content type and the body. The Blood tests run them too.
#[test]
fn shared_file_cases() {
    let app = serve("tests/files");
    for line in include_str!("../cases/files.tsv").lines() {
        let [method, path, status, content_type, body] = columns(line);
        let method = match method {
            "HEAD" => Method::Head,
            _ => Method::Get,
        };
        let response = ask(&app, method, path, &[]);
        assert_eq!(response.status.code().to_string(), status, "{line}");
        if response.status == Status::NOT_FOUND {
            assert_eq!(response.body, b"404 Not Found", "{line}");
            continue;
        }
        assert_eq!(header(&response, "content-type"), content_type, "{line}");
        let expected = if body == "-" {
            Vec::new()
        } else {
            unescape(body)
        };
        assert_eq!(response.body, expected, "{line}");
    }
}

/// Returns an app that sends a folder, and one for a single page.
fn folder_apps() -> [App; 2] {
    async fn answer(c: Context, single_page: bool) -> hokuchi::Result {
        let cache = |name: &str| match name {
            "index.html" | "sub/index.html" => CacheControl::ALWAYS_ASK,
            "sub/app.css" => CacheControl::FOREVER,
            "" => panic!("the folder itself is no file"),
            _ => CacheControl::default(),
        };
        let options = FileOptions {
            prefix: "/f/".into(),
            single_page,
            cache: Some(cache),
        };
        c.files("tests/files", &options).await
    }
    let mut plain = App::new();
    plain.get("*", |c| answer(c, false));
    let mut single_page = App::new();
    single_page.get("*", |c| answer(c, true));
    [plain, single_page]
}

/// Returns the status, the header `Location` or `Cache-Control` and the body for a path.
fn describe_folder([plain, single_page]: &[App; 2], app: &str, path: &str) -> [String; 3] {
    let app = if app == "page" { single_page } else { plain };
    let response = ask(app, Method::Get, path, &[]);
    let name = match response.status {
        Status::MOVED_PERMANENTLY => "location",
        _ => "cache-control",
    };
    [
        response.status.code().to_string(),
        optional(response.headers.get(name)),
        escape(&response.body),
    ]
}

/// Each line has whether the app is a single page, a path, the status, the header `Location` or `Cache-Control` and
/// the body. The Blood tests run them too.
#[test]
fn shared_folder_cases() {
    let apps = folder_apps();
    for line in include_str!("../cases/folders.tsv").lines() {
        let [app, path, expected @ ..] = columns::<5>(line);
        assert_eq!(describe_folder(&apps, app, path), expected, "{line}");
    }
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_folder_cases() {
    const PARTS: [&[u8]; 14] = [
        b"/",
        b"/f/",
        b"//",
        b".",
        b"..",
        b"?",
        b"%2F",
        b"%2e",
        b"%",
        b"sub",
        b"app.css",
        b"index.html",
        b"noending",
        b"a%20b.txt",
    ];
    let apps = folder_apps();
    let cases = include_str!("../cases/folders.tsv").lines();
    let inputs: Vec<_> = cases
        .map(|line| columns::<5>(line)[1].as_bytes().to_vec())
        .collect();
    let paths = random_inputs(&inputs, &PARTS).filter_map(|path| {
        let path = String::from_utf8(path).ok()?;
        Request::new(Method::Get, &path).is_ok().then_some(path)
    });
    let cases = paths.flat_map(|path| {
        ["plain", "page"].map(|app| {
            let answer = describe_folder(&apps, app, &path).join("\t");
            format!("{app}\t{path}\t{answer}\n")
        })
    });
    // The Blood test knows no other escape than the one for a line break.
    let cases = cases.filter(|line| !line.replace("\\n", "").contains('\\'));
    write_lines("folders.tsv", &cases.collect::<String>());
}

#[test]
fn a_header_of_a_file_comes_only_with_a_success() -> io::Result<()> {
    let root = folder("headers")?;
    fs::write(root.join("a.txt"), "0123456789")?;
    let mut app = App::new();
    app.get("/cache/*", move |mut c| {
        let root = root.clone();
        async move {
            if c.request().query_string() == Some("error") {
                c.status(Status::NOT_FOUND);
            }
            let options = FileOptions {
                prefix: "/cache".into(),
                cache: Some(|_| CacheControl::FOREVER),
                ..FileOptions::default()
            };
            c.files(root, &options).await
        }
    });
    app.get("/download", async |mut c| {
        if c.request().query_string() == Some("created") {
            c.status(Status::CREATED);
        }
        c.download("tests/files/ten.txt", "a\"b.txt").await
    });
    app.get("/missing", async |c| {
        c.download("tests/files/no", "a").await
    });
    let forever = "immutable, max-age=31536000";
    let name = "attachment; filename=\"a_b.txt\"; filename*=UTF-8''a%22b.txt";
    let cache = |path: &str, headers: &[(&str, &str)]| {
        let response = ask(&app, Method::Get, path, headers);
        (response.status, header(&response, "cache-control"))
    };
    let expected = |status, value: &str| (status, value.to_owned());
    let path = "/cache/a.txt";
    assert_eq!(cache(path, &[]), expected(Status::OK, forever));
    let range = ("range", "bytes=0-1");
    let answer = cache(path, &[range]);
    assert_eq!(answer, expected(Status::PARTIAL_CONTENT, forever));
    let answer = cache(path, &[("if-none-match", "*")]);
    assert_eq!(answer, expected(Status::NOT_MODIFIED, forever));
    let answer = cache(path, &[("if-match", "\"other\"")]);
    assert_eq!(answer, expected(Status::PRECONDITION_FAILED, ""));
    let answer = cache(path, &[("range", "bytes=20-")]);
    assert_eq!(answer, expected(Status::RANGE_NOT_SATISFIABLE, ""));
    let answer = cache("/cache/a.txt?error", &[]);
    assert_eq!(answer, expected(Status::NOT_FOUND, ""));
    assert_eq!(cache("/cache/b", &[]), expected(Status::NOT_FOUND, ""));

    let response = ask(&app, Method::Get, "/download", &[range]);
    assert_eq!(response.body, b"01");
    assert_eq!(header(&response, "content-disposition"), name);
    let response = ask(&app, Method::Get, "/download?created", &[]);
    assert_eq!(response.status, Status::CREATED);
    assert_eq!(header(&response, "content-disposition"), name);
    let response = ask(&app, Method::Get, "/missing", &[]);
    assert_eq!(response.status, Status::NOT_FOUND);
    assert_eq!(header(&response, "content-disposition"), "");
    Ok(())
}

#[test]
fn a_redirect_to_a_folder_stays_on_the_host() {
    let mut app = App::new();
    app.get("*", async |c| {
        let options = FileOptions {
            prefix: "/".into(),
            ..FileOptions::default()
        };
        c.files("tests/files", &options).await
    });
    let response = ask(&app, Method::Get, "/sub?a=1&b", &[]);
    assert_eq!(response.status, Status::MOVED_PERMANENTLY);
    assert_eq!(header(&response, "location"), "/sub/?a=1&b");
    // A browser would take `sub` for a host.
    for path in ["//sub", "/\\sub"] {
        let response = ask(&app, Method::Get, path, &[]);
        assert_eq!(response.status, Status::NOT_FOUND, "{path}");
    }
}

/// Asks for parts of the file `ten.txt`, and returns the status, the content type, the header `Content-Range` and
/// the body. The boundary becomes `B`.
fn ask_for_ranges(app: &App, header_value: &str) -> String {
    let response = ask(app, Method::Get, "/f/ten.txt", &[("range", header_value)]);
    let content_type = header(&response, "content-type");
    let boundary = content_type.split_once("boundary=").map(|(_, value)| value);
    let mut body = String::from_utf8(response.body.clone()).expect("UTF-8");
    let mut short_type = content_type.clone();
    if let Some(boundary) = boundary {
        body = body.replace(boundary, "B");
        short_type = content_type.replace(boundary, "B");
    }
    let length = header(&response, "content-length");
    if response.status != Status::RANGE_NOT_SATISFIABLE {
        assert_eq!(length, response.body.len().to_string());
        assert_eq!(header(&response, "accept-ranges"), "bytes");
        assert_ne!(header(&response, "etag"), "");
    }
    let status = response.status.code();
    let range = optional(response.headers.get("content-range"));
    format!(
        "{status}\t{short_type}\t{range}\t{}",
        escape(body.as_bytes())
    )
}

/// Each line has the header `Range`, and what [`ask_for_ranges`] returns.
#[test]
fn shared_file_range_cases() {
    let app = serve("tests/files");
    for line in include_str!("../cases/file_ranges.tsv").lines() {
        let (range, expected) = line.split_once('\t').expect("a header");
        let range = String::from_utf8(unescape(range)).expect("UTF-8");
        assert_eq!(ask_for_ranges(&app, &range), expected, "{line}");
    }
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_file_range_cases() {
    const PARTS: [&[u8]; 14] = [
        b"bytes=",
        b"-",
        b",",
        b" ",
        b"\t",
        b"0",
        b"1",
        b"5",
        b"9",
        b"10",
        b"0-1",
        b"-2",
        b"7-",
        b"18446744073709551615",
    ];
    let app = serve("tests/files");
    let cases = include_str!("../cases/file_ranges.tsv").lines();
    let inputs: Vec<_> = cases.map(|line| unescape(columns::<5>(line)[0])).collect();
    let cases = random_inputs(&inputs, &PARTS).filter_map(|range| {
        let range = String::from_utf8(range).ok()?;
        // The server refuses a request with such a header before.
        let is_valid = Response::text("").headers.append("range", &range).is_ok();
        is_valid.then(|| {
            let answer = ask_for_ranges(&app, &range);
            format!("{}\t{answer}\n", escape(range.as_bytes()))
        })
    });
    write_lines("file_ranges.tsv", &cases.collect::<String>());
}

#[test]
fn parts_count_only_for_the_right_version_and_method() -> io::Result<()> {
    let app = serve("tests/files");
    let range = ("range", "bytes=1-2");
    let whole = ask(&app, Method::Get, "/f/ten.txt", &[]);
    let (etag, date) = (header(&whole, "etag"), header(&whole, "last-modified"));
    let weak = format!("W/{etag}");
    let part = ask(
        &app,
        Method::Get,
        "/f/ten.txt",
        &[range, ("if-range", &etag)],
    );
    assert_eq!(part.status, Status::PARTIAL_CONTENT);
    assert_eq!(part.body, b"12");
    assert_eq!(header(&part, "etag"), etag);
    assert_eq!(header(&part, "last-modified"), date);

    let whole_file: [&[(&str, &str)]; 5] = [
        &[range, ("if-range", &weak)],
        &[range, ("if-range", &date)],
        &[range, ("if-range", &etag), ("if-range", "\"other\"")],
        &[range, range],
        &[("if-range", &etag)],
    ];
    for headers in whole_file {
        let response = ask(&app, Method::Get, "/f/ten.txt", headers);
        assert_eq!(response.status, Status::OK, "{headers:?}");
        assert_eq!(response.body, b"0123456789", "{headers:?}");
    }
    let post = ask(&app, Method::Post, "/f/ten.txt", &[range]);
    assert_eq!(post.status, Status::OK);
    assert_eq!(post.body, b"0123456789");
    let head = ask(&app, Method::Head, "/f/ten.txt", &[range]);
    assert_eq!(head.status, Status::OK);
    assert_eq!(header(&head, "content-length"), "10");
    let known = ask(
        &app,
        Method::Get,
        "/f/ten.txt",
        &[range, ("if-none-match", &etag)],
    );
    assert_eq!(known.status, Status::NOT_MODIFIED);
    assert_eq!(header(&known, "accept-ranges"), "");

    let root = folder("no-parts")?;
    fs::write(root.join("empty"), "")?;
    let response = ask(
        &serve(&root),
        Method::Get,
        "/f/empty",
        &[("range", "bytes=0-")],
    );
    assert_eq!(response.status, Status::OK);
    let mut app = App::new();
    app.get("/", async |mut c| {
        c.status(Status::NOT_FOUND);
        c.file("tests/files/ten.txt").await
    });
    let response = ask(&app, Method::Get, "/", &[range]);
    assert_eq!(response.status, Status::NOT_FOUND);
    assert_eq!(response.body, b"0123456789");
    assert_eq!(header(&response, "accept-ranges"), "");
    Ok(())
}

#[test]
fn large_parts_come_in_pieces() -> io::Result<()> {
    let root = folder("large-parts")?;
    let content: Vec<u8> = (0..200_000u32).flat_map(u32::to_le_bytes).collect();
    fs::write(root.join("a.bin"), &content)?;
    let app = serve(&root);
    let response = ask(
        &app,
        Method::Get,
        "/f/a.bin",
        &[("range", "bytes=100-70099")],
    );
    assert!(response.stream.is_some());
    assert_eq!(header(&response, "content-length"), "70000");
    assert!(response.body == content[100..70_100]);
    let response = ask(&app, Method::Get, "/f/a.bin", &[("range", "bytes=100-200")]);
    assert!(response.stream.is_none());
    assert_eq!(response.body, content[100..201]);

    let range = "bytes=0-9,65537-300000,20-21";
    let response = ask(&app, Method::Get, "/f/a.bin", &[("range", range)]);
    assert!(response.stream.is_some());
    assert_eq!(
        header(&response, "content-length"),
        response.body.len().to_string()
    );
    let content_type = header(&response, "content-type");
    let boundary = content_type
        .strip_prefix("multipart/byteranges; boundary=")
        .expect("a boundary");
    let mut expected = Vec::new();
    for (first, last) in [(0, 9), (65_537, 300_000), (20, 21)] {
        let part = "content-type: application/octet-stream\r\ncontent-range: bytes";
        write!(
            expected,
            "--{boundary}\r\n{part} {first}-{last}/800000\r\n\r\n"
        )?;
        expected.extend_from_slice(&content[first..=last]);
        expected.extend_from_slice(b"\r\n");
    }
    write!(expected, "--{boundary}--\r\n")?;
    assert!(response.body == expected);
    Ok(())
}

#[test]
fn a_large_file_comes_in_pieces() -> io::Result<()> {
    let root = folder("large")?;
    let content: Vec<u8> = (0..200_000u32).flat_map(u32::to_le_bytes).collect();
    let app = serve(&root);
    for size in [65_536, 65_537, 131_072, 800_000] {
        fs::write(root.join("a.bin"), &content[..size])?;
        let response = ask(&app, Method::Get, "/f/a.bin", &[]);
        assert_eq!(response.stream.is_some(), size > 65_536);
        assert_eq!(header(&response, "content-length"), size.to_string());
        assert!(response.body == content[..size], "{size}");

        let response = ask(&app, Method::Head, "/f/a.bin", &[]);
        assert_eq!(header(&response, "content-length"), size.to_string());
        assert!(response.body.is_empty());
        assert!(response.stream.is_none());
    }
    Ok(())
}

#[test]
fn a_file_that_gets_shorter_is_an_error() -> io::Result<()> {
    let root = folder("shorter")?;
    fs::write(root.join("a"), vec![b'x'; 200_000])?;
    let app = serve(&root);
    let result = block_on(async {
        let request = Request::new(Method::Get, "/f/a").expect("a valid path");
        let response = app.request(request).await;
        File::options()
            .write(true)
            .open(root.join("a"))?
            .set_len(100_000)?;
        io::Result::Ok(response.collect(1_000_000).await)
    })??;
    assert!(result.is_err());
    Ok(())
}

#[test]
fn a_client_with_the_file_does_not_get_it_again() -> io::Result<()> {
    let root = folder("conditions")?;
    let path = root.join("a.txt");
    fs::write(&path, "one")?;
    // Windows keeps the time in steps of 100 nanoseconds.
    let time = SystemTime::UNIX_EPOCH + Duration::new(1_000_000_000, 500);
    File::options()
        .write(true)
        .open(&path)?
        .set_modified(time)?;
    let app = serve(&root);

    let response = ask(&app, Method::Get, "/f/a.txt", &[]);
    let etag = "\"3-de0b6b3a76401f4\"";
    let date = "Sun, 09 Sep 2001 01:46:40 GMT";
    assert_eq!(header(&response, "etag"), etag);
    assert_eq!(header(&response, "last-modified"), date);
    for condition in [("if-none-match", etag), ("if-modified-since", date)] {
        let response = ask(&app, Method::Get, "/f/a.txt", &[condition]);
        assert_eq!(response.status, Status::NOT_MODIFIED);
        assert_eq!(header(&response, "etag"), etag);
        assert!(response.body.is_empty());
        assert_eq!(header(&response, "content-length"), "");
    }
    let response = ask(&app, Method::Get, "/f/a.txt", &[("if-match", "\"other\"")]);
    assert_eq!(response.status, Status::PRECONDITION_FAILED);
    assert_eq!(response.body, b"412 Precondition Failed");

    // The same size and another content.
    fs::write(&path, "two")?;
    let response = ask(&app, Method::Get, "/f/a.txt", &[("if-none-match", etag)]);
    assert_eq!(response.body, b"two");

    // Some tools set times that a header cannot have.
    let old = SystemTime::UNIX_EPOCH - Duration::from_secs(5);
    File::options().write(true).open(&path)?.set_modified(old)?;
    let response = ask(&app, Method::Get, "/f/a.txt", &[]);
    assert_eq!(response.body, b"two");
    assert_eq!(
        header(&response, "etag") + &header(&response, "last-modified"),
        ""
    );
    // Without a tag, no text can separate several parts.
    let response = ask(&app, Method::Get, "/f/a.txt", &[("range", "bytes=0-0")]);
    assert_eq!(response.body, b"t");
    let parts = ("range", "bytes=0-0,2-2");
    let response = ask(&app, Method::Get, "/f/a.txt", &[parts]);
    assert_eq!(response.body, b"two");
    Ok(())
}

#[cfg(unix)]
fn link(target: &str, path: PathBuf) -> io::Result<()> {
    std::os::unix::fs::symlink(target, path)
}

/// Windows needs its own separator here, and to know whether the target is a folder.
#[cfg(windows)]
fn link(target: &str, path: PathBuf) -> io::Result<()> {
    use std::os::windows::fs::{symlink_dir, symlink_file};

    let target = target.replace('/', "\\");
    if path.parent().expect("a folder").join(&target).is_dir() {
        symlink_dir(target, path)
    } else {
        symlink_file(target, path)
    }
}

#[test]
fn a_link_cannot_leave_the_folder() -> io::Result<()> {
    let root = folder("links")?;
    let inner = root.join("public");
    fs::create_dir_all(inner.join("sub"))?;
    // The name of this one starts like the name of the folder.
    fs::create_dir(root.join("public-not"))?;
    fs::write(root.join("public-not/secret"), "secret")?;
    fs::write(inner.join("sub/a"), "a")?;
    link("sub/a", inner.join("link.css"))?;
    link("../public-not/secret", inner.join("file"))?;
    link("../public-not", inner.join("folder"))?;
    link("loop", inner.join("loop"))?;
    link(inner.to_str().expect("UTF-8"), root.join("root"))?;
    // Something that is no file. To open it would not end for a named pipe.
    #[cfg(unix)]
    let _socket = std::os::unix::net::UnixListener::bind(inner.join("socket"))?;

    for root in [inner, root.join("root")] {
        let app = serve(root);
        let response = ask(&app, Method::Get, "/f/link.css", &[]);
        assert_eq!(response.body, b"a");
        // The name in the path decides, not the one of the file behind the link.
        assert_eq!(header(&response, "content-type"), "text/css; charset=UTF-8");
        for path in ["/f/file", "/f/folder/secret", "/f/sub", "/f/socket"] {
            let response = ask(&app, Method::Get, path, &[]);
            assert_eq!(response.status, Status::NOT_FOUND, "{path}");
        }
        // The administrator has to repair this, so it is no 404.
        let response = ask(&app, Method::Get, "/f/loop", &[]);
        assert_eq!(response.status, Status::INTERNAL_SERVER_ERROR);
    }
    Ok(())
}

#[test]
fn an_app_can_send_any_file() -> io::Result<()> {
    let root = folder("any")?;
    fs::write(root.join(".env"), "secret")?;
    let path = root.join(".env");
    let mut app = App::new();
    app.get("/env", move |c| {
        let path = path.clone();
        async move { c.file(path).await }
    });
    app.get("/missing", async |c| c.file("missing").await);
    app.get("/folder", async |c| c.file("src").await);
    app.get("/long", async |c| c.file("x".repeat(5000)).await);
    let response = ask(&app, Method::Get, "/env", &[]);
    assert_eq!(response.body, b"secret");
    assert_eq!(
        header(&response, "content-type"),
        "application/octet-stream"
    );
    for path in ["/missing", "/folder", "/long"] {
        let response = ask(&app, Method::Get, path, &[]);
        assert_eq!(response.status, Status::NOT_FOUND, "{path}");
    }
    Ok(())
}

#[test]
fn a_piece_of_a_large_file_has_a_limit() -> hokuchi::Result<()> {
    let folder = folder("pieces")?;
    fs::write(folder.join("large"), vec![b'z'; 200_000])?;
    let app = serve(folder);
    let sizes = |range: Option<&str>| {
        block_on(async {
            let mut request = Request::new(Method::Get, "/f/large")?;
            if let Some(range) = range {
                request.headers.append("range", range)?;
            }
            let response = app.request(request).await;
            let mut sizes = vec![response.body.iter().filter(|byte| **byte == b'z').count()];
            let mut stream = response.stream.expect("more pieces");
            while let Some(piece) = stream.next().await {
                sizes.push(piece?.iter().filter(|byte| **byte == b'z').count());
            }
            hokuchi::Result::Ok(sizes)
        })?
    };
    assert_eq!(sizes(None)?, [0, 65_536, 65_536, 65_536, 3_392]);
    let parts = "bytes=0-39999,50000-89999";
    assert_eq!(sizes(Some(parts))?, [0, 65_536, 14_464]);
    Ok(())
}

/// Not even root may read these files, unlike a file without permissions.
#[cfg(target_os = "linux")]
#[test]
fn a_file_that_the_server_may_not_read_is_missing_for_the_client() {
    let mut app = App::new();
    app.get("/:kind/*", async |c| {
        let kind = c.param("kind").unwrap_or_default();
        let options = FileOptions {
            prefix: format!("/{kind}"),
            single_page: kind == "page",
            ..FileOptions::default()
        };
        c.files("/proc/sys/vm", &options).await
    });
    app.on_error(async |error, c| c.text(format!("has a cause: {}", error.cause().is_some())));
    // The page of a single page app does not hide the file either.
    for path in ["/f/compact_memory", "/page/compact_memory"] {
        let refused = ask(&app, Method::Get, path, &[]);
        assert_eq!(refused.status, Status::NOT_FOUND);
        assert_eq!(refused.body, b"has a cause: true", "{path}");
    }
    let missing = ask(&app, Method::Get, "/f/nothing", &[]);
    assert_eq!(missing.status, Status::NOT_FOUND);
    assert_eq!(missing.body, b"has a cause: false");
}
