//! Runs `cases/multipart.tsv`, which the Blood tests also run.

mod common;

use common::{block_on, columns, escape, random_inputs, unescape, write_cases};
use hokuchi::{
    App, BodyStream, Error, InvalidMultipart, Method, Multipart, MultipartEvent, MultipartLimits,
    Part, Request, Status,
};

/// Allows 3 parts of 20 bytes.
fn limits() -> MultipartLimits {
    let mut limits = MultipartLimits::default();
    limits.count = 3;
    limits.size = 20;
    limits.total = 300;
    limits
}

fn describe_part(part: &Part) -> String {
    let file_name = part.file_name.as_ref();
    let file_name = file_name.map_or(String::new(), |name| format!("; file={name}"));
    format!("<{}{file_name}; {} headers>", part.name, part.headers.len())
}

/// Reads the form in pieces of this size. The content of a part only counts when the part is complete,
/// because the pieces decide how much of it comes before an error.
fn read_form(content_type: &[u8], form: &[u8], size: usize) -> Result<Vec<u8>, InvalidMultipart> {
    let mut parser = Multipart::new(content_type, limits())?;
    let mut found = Vec::new();
    let mut content = Vec::new();
    for piece in form.chunks(size) {
        parser.push(piece);
        while let Some(event) = parser.next_event()? {
            match event {
                MultipartEvent::Part(part) => found.extend(describe_part(&part).into_bytes()),
                MultipartEvent::Content(piece) => {
                    assert!(!piece.is_empty());
                    content.extend(piece);
                }
                MultipartEvent::End => {
                    found.append(&mut content);
                    found.extend(b"</>");
                }
            }
        }
    }
    parser.finish()?;
    Ok(found)
}

fn describe(content_type: &[u8], form: &[u8], size: usize) -> Vec<u8> {
    read_form(content_type, form, size)
        .unwrap_or_else(|error| format!("InvalidMultipart::{error:?}").into_bytes())
}

/// Each line has a `Content-Type`, a form, and its parts or the error.
#[test]
fn shared_multipart_cases() {
    for line in include_str!("../cases/multipart.tsv").lines() {
        let [content_type, form, expected] = columns(line);
        let (content_type, form) = (unescape(content_type), unescape(form));
        for size in [1, 2, 7, 1000] {
            let found = describe(&content_type, &form, size);
            assert_eq!(escape(&found), expected, "{size}: {line}");
        }
    }
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_multipart_cases() {
    const PARTS: [&[u8]; 20] = [
        b"\r",
        b"\n",
        b"\r\n",
        b"\r\n\r\n",
        b"--",
        b"--b",
        b"\r\n--b\r\n",
        b"\r\n--b--",
        b"Content-Disposition: form-data; name=c\r\n\r\n",
        b"; filename=\"d\"",
        b"%22",
        b"%0D",
        b"\"",
        b"\\",
        b";",
        b"=",
        b":",
        b" ",
        b"\x0c",
        b"\xff",
    ];
    let cases = include_str!("../cases/multipart.tsv").lines();
    let (types, forms): (Vec<_>, Vec<_>) = cases
        .map(|line| {
            let [content_type, form, _] = columns(line);
            (unescape(content_type), unescape(form))
        })
        .unzip();
    let forms = random_inputs(&forms, &PARTS)
        .map(|form| (b"multipart/form-data; boundary=b".to_vec(), form));
    let types = random_inputs(&types, &PARTS).map(|content_type| {
        // Another boundary than `b` ends the form too early.
        (content_type, b"--b--".to_vec())
    });
    let cases = forms.chain(types).map(|(content_type, form)| {
        let answer = describe(&content_type, &form, 1000);
        assert_eq!(answer, describe(&content_type, &form, 3));
        [content_type, form, answer]
    });
    write_cases("multipart.tsv", cases);
}

const TYPE: &str = "multipart/form-data; boundary=b";

#[test]
fn an_error_stays() {
    let mut form = Multipart::new(TYPE, limits()).expect("a valid type");
    form.push(b"--bx\r\n");
    assert_eq!(form.next_event(), Err(InvalidMultipart::Syntax));
    form.push(b"--b--");
    assert_eq!(form.next_event(), Err(InvalidMultipart::Syntax));
    assert_eq!(form.finish(), Err(InvalidMultipart::Syntax));
    // A handler that ignores the error must not take the rest for an empty content.
    let text = block_on(form.text()).expect_err("the same error");
    assert_eq!(text.status(), Some(Status::BAD_REQUEST));
}

/// Returns the result for a part whose lines before the content have this many bytes without their ends.
fn read_long_headers(length: usize) -> Result<Option<MultipartEvent>, InvalidMultipart> {
    let start = "Content-Disposition: form-data; name=";
    let name = "a".repeat(length - start.len() - "X: 1".len());
    let mut form = Multipart::new(TYPE, MultipartLimits::default()).expect("a valid type");
    form.push(format!("--b\r\nX: 1\r\n{start}{name}").as_bytes());
    assert_eq!(form.next_event()?, None);
    // The start of a line break does not count.
    form.push(b"\r");
    assert_eq!(form.next_event()?, None);
    form.push(b"\n\r\n");
    form.next_event()
}

#[test]
fn the_headers_of_a_part_have_a_limit() {
    let part = read_long_headers(8 * 1024);
    assert!(matches!(part, Ok(Some(MultipartEvent::Part(_)))));
    assert_eq!(
        read_long_headers(8 * 1024 + 1),
        Err(InvalidMultipart::Headers)
    );

    // Each part has the whole limit.
    let start = "Content-Disposition: form-data; name=";
    let name = "a".repeat(8 * 1024 - start.len());
    let part = format!("--b\r\n{start}{name}\r\n\r\n\r\n");
    let mut form = Multipart::new(TYPE, MultipartLimits::default()).expect("a valid type");
    form.push(format!("{part}{part}--b--").as_bytes());
    let events: Vec<_> = std::iter::from_fn(|| form.next_event().transpose()).collect();
    assert_eq!(events.len(), 4);
    assert!(events.iter().all(Result::is_ok));
}

#[test]
fn the_whole_form_has_a_limit() {
    let text = "--b\r\nContent-Disposition: form-data; name=a\r\n\r\n1\r\n--b--\r\n";
    let read = |total| {
        let mut limits = MultipartLimits::default();
        limits.total = total;
        let mut form = Multipart::new(TYPE, limits).expect("a valid type");
        form.push(text.as_bytes());
        while form.next_event()?.is_some() {}
        form.finish()
    };
    assert_eq!(read(text.len()), Ok(()));
    assert_eq!(read(text.len() - 1), Err(InvalidMultipart::Total));
}

#[test]
fn a_part_ends_as_soon_as_the_boundary_is_there() {
    let mut form = Multipart::new(TYPE, MultipartLimits::default()).expect("a valid type");
    form.push(b"--b\r\nContent-Disposition: form-data; name=a\r\n\r\n\r\n--");
    assert!(matches!(
        form.next_event(),
        Ok(Some(MultipartEvent::Part(_)))
    ));
    assert_eq!(form.next_event(), Ok(None));
    form.push(b"b");
    assert_eq!(form.next_event(), Ok(Some(MultipartEvent::End)));
}

#[test]
fn the_default_limits_are_the_documented_ones() {
    let limits = MultipartLimits::default();
    assert_eq!(limits.count, 1000);
    assert_eq!(limits.size, 10 * 1024 * 1024);
    assert_eq!(limits.total, 50 * 1024 * 1024);
}

/// Handles a form that arrives in pieces of this size, or at once with the size 0.
fn ask(content_type: &str, form: &str, size: usize) -> (Status, String) {
    let mut app = App::new();
    app.stream_requests("/");
    app.post("/", async |mut c| {
        let mut form = c.multipart(limits())?;
        let mut found = String::new();
        assert_eq!(form.read().await?, None);
        while let Some(part) = form.next_part().await? {
            found += &describe_part(&part);
            match &*part.name {
                "text" => found += &form.text().await?,
                "skipped" => {}
                _ => {
                    while let Some(piece) = form.read().await? {
                        found += &format!("[{}]", piece.escape_ascii());
                    }
                }
            }
        }
        assert_eq!(form.next_part().await?, None);
        c.text(found)
    });
    let mut request = Request::new(Method::Post, "/").expect("a valid target");
    let header = request.headers.append("content-type", content_type);
    header.expect("a valid header");
    if size == 0 {
        request.body = form.into();
    } else {
        let pieces: Vec<_> = form.as_bytes().chunks(size).map(<[u8]>::to_vec).collect();
        request.stream = Some(BodyStream::new(async |mut out| {
            for piece in pieces {
                out.write(piece).await?;
            }
            Ok(())
        }));
    }
    let response = block_on(app.request(request));
    let body = String::from_utf8(response.body).expect("UTF-8");
    (response.status, body)
}

#[test]
fn a_handler_reads_a_form() {
    let part = |params: &str, content: &str| {
        format!("--b\r\nContent-Disposition: form-data; {params}\r\n\r\n{content}\r\n")
    };
    let form = part("name=skipped", "123")
        + &part("name=text", "\u{87ba}")
        + &part("name=file; filename=x", "456")
        + "--b--\r\n";
    let start = "<skipped; 1 headers><text; 1 headers>\u{87ba}<file; file=x; 1 headers>";
    assert_eq!(ask(TYPE, &form, 0), (Status::OK, format!("{start}[456]")));
    assert_eq!(
        ask(TYPE, &form, 1),
        (Status::OK, format!("{start}[4][5][6]"))
    );

    let long = part("name=text", &"1".repeat(21)) + "--b--";
    let too_large = "a form part is too large".to_owned();
    assert_eq!(ask(TYPE, &long, 5), (Status::CONTENT_TOO_LARGE, too_large));
    let incomplete = part("name=text", "1");
    let message = "the form is not complete".to_owned();
    assert_eq!(ask(TYPE, &incomplete, 5), (Status::BAD_REQUEST, message));
    let message = "the content type is not multipart/form-data".to_owned();
    assert_eq!(
        ask("text/plain", "", 0),
        (Status::UNSUPPORTED_MEDIA_TYPE, message)
    );
}

#[test]
fn a_text_is_utf_8() {
    let mut app = App::new();
    app.post("/", async |mut c| {
        let mut form = c.multipart(limits())?;
        form.next_part().await?;
        let text = form.text().await?;
        c.text(text)
    });
    let mut request = Request::new(Method::Post, "/").expect("a valid target");
    let header = request.headers.append("content-type", TYPE);
    header.expect("a valid header");
    request.body = b"--b\r\nContent-Disposition: form-data; name=a\r\n\r\n\xff\r\n--b--".to_vec();
    let response = block_on(app.request(request));
    assert_eq!(response.status, Status::BAD_REQUEST);
    assert_eq!(response.body, b"form text is not UTF-8");
}

#[test]
fn an_error_of_the_connection_is_the_error_of_the_form() {
    let mut app = App::new();
    app.post("/", async |mut c| {
        let mut form = c.multipart(limits())?;
        form.next_part().await?;
        let text = form.text().await?;
        c.text(text)
    });
    let mut request = Request::new(Method::Post, "/").expect("a valid target");
    let header = request.headers.append("content-type", TYPE);
    header.expect("a valid header");
    request.stream = Some(BodyStream::new(async |mut out| {
        out.write("--b\r\nContent-Disposition: form-data; name=a\r\n\r\n1")
            .await?;
        Err(Error::http(Status::REQUEST_TIMEOUT, "too slow"))
    }));
    let response = block_on(app.request(request));
    assert_eq!(response.status, Status::REQUEST_TIMEOUT);
    assert_eq!(response.body, b"too slow");
}

#[test]
fn each_error_has_a_status() {
    use InvalidMultipart as E;
    for (error, status, text) in [
        (
            E::ContentType,
            415,
            "the content type is not multipart/form-data",
        ),
        (E::Syntax, 400, "invalid or ambiguous form"),
        (E::Encoding, 400, "form text is not UTF-8"),
        (E::Count, 413, "too many parts in the form"),
        (E::Headers, 413, "the headers of a form part are too large"),
        (E::Size, 413, "a form part is too large"),
        (E::Total, 413, "the form is too large"),
        (E::Incomplete, 400, "the form is not complete"),
    ] {
        assert_eq!((error.status().code(), &*error.to_string()), (status, text));
    }
}
