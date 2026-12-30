//! Tests the responses with files.

mod common;

use common::{columns, unescape};
use hokuchi::{App, FileOptions, Method, Request, Response, Status, pretty_json};
use hokuchi_runtime::block_on;
use std::{
    fs::{self, File},
    io,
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
    app.get("*", move |c| {
        let root = root.clone();
        async move {
            let options = FileOptions {
                prefix: "/f".into(),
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
    let time = SystemTime::UNIX_EPOCH + Duration::new(1_000_000_000, 5);
    File::options()
        .write(true)
        .open(&path)?
        .set_modified(time)?;
    let app = serve(&root);

    let response = ask(&app, Method::Get, "/f/a.txt", &[]);
    let etag = "\"3-de0b6b3a7640005\"";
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
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_link_cannot_leave_the_folder() -> io::Result<()> {
    use std::os::unix::{fs::symlink, net::UnixListener};

    let root = folder("links")?;
    let inner = root.join("public");
    fs::create_dir_all(inner.join("sub"))?;
    // The name of this one starts like the name of the folder.
    fs::create_dir(root.join("public-not"))?;
    fs::write(root.join("public-not/secret"), "secret")?;
    fs::write(inner.join("sub/a"), "a")?;
    symlink("sub/a", inner.join("link"))?;
    symlink("../public-not/secret", inner.join("file"))?;
    symlink("../public-not", inner.join("folder"))?;
    symlink("loop", inner.join("loop"))?;
    symlink(&inner, root.join("root"))?;
    // Something that is no file. To open it would not end for a named pipe.
    let _socket = UnixListener::bind(inner.join("socket"))?;

    for root in [inner, root.join("root")] {
        let app = serve(root);
        assert_eq!(ask(&app, Method::Get, "/f/link", &[]).body, b"a");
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

/// Not even root may read these files, unlike a file without permissions.
#[cfg(target_os = "linux")]
#[test]
fn a_file_that_the_server_may_not_read_is_missing_for_the_client() {
    let mut app = serve("/proc/sys/vm");
    app.on_error(async |error, c| c.text(format!("has a cause: {}", error.cause().is_some())));
    let refused = ask(&app, Method::Get, "/f/compact_memory", &[]);
    assert_eq!(refused.status, Status::NOT_FOUND);
    assert_eq!(refused.body, b"has a cause: true");
    let missing = ask(&app, Method::Get, "/f/nothing", &[]);
    assert_eq!(missing.status, Status::NOT_FOUND);
    assert_eq!(missing.body, b"has a cause: false");
}
