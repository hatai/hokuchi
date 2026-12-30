use crate::{Headers, HttpDate, Method, Request, Response, Status};

/// The headers that describe a body, which a response with the status 304 does not have.
const BODY_HEADERS: [&[u8]; 5] = [
    b"content-encoding",
    b"content-language",
    b"content-length",
    b"content-range",
    b"content-type",
];

/// The conditions that a client sends, so that it gets or changes a resource only in some versions.
///
/// They are the headers `If-Match`, `If-None-Match`, `If-Modified-Since` and `If-Unmodified-Since` of
/// RFC 9110, section 13. An invalid date is ignored.
///
/// ```
/// use hokuchi::{Conditions, Method, Request, Response, Status};
///
/// let mut request = Request::new(Method::Get, "/")?;
/// request.headers.append("if-none-match", r#""v7", "v8""#)?;
///
/// let mut response = Response::text("Hello");
/// response.headers.append("etag", r#""v8""#)?;
/// let response = Conditions::of(&request).apply(response);
/// assert_eq!(response.status, Status::NOT_MODIFIED);
/// assert!(response.body.is_empty());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Conditions {
    /// Whether the method only reads, as `GET` and `HEAD` do.
    is_read: bool,
    pub(crate) if_match: Option<Vec<u8>>,
    if_none_match: Option<Vec<u8>>,
    if_modified_since: Option<HttpDate>,
    if_unmodified_since: Option<HttpDate>,
}

impl Conditions {
    /// Reads the conditions of a request. `OPTIONS`, `CONNECT` and `TRACE` have none.
    pub fn of(request: &Request) -> Self {
        let headers = match request.method {
            // These neither read nor change the resource, so RFC 9110 has no conditions for them.
            Method::Connect | Method::Options | Method::Trace => &Headers::new(),
            _ => &request.headers,
        };
        let list = |name| {
            let values: Vec<_> = headers.get_all(name).collect();
            (!values.is_empty()).then(|| values.join(&b","[..]))
        };
        Self {
            is_read: matches!(request.method, Method::Get | Method::Head),
            if_match: list("if-match"),
            if_none_match: list("if-none-match"),
            if_modified_since: single_date(headers, "if-modified-since"),
            if_unmodified_since: single_date(headers, "if-unmodified-since"),
        }
    }

    /// Checks the conditions against the current version of a resource, before a handler changes it.
    ///
    /// `None` allows the request. Otherwise the handler changes nothing and answers with the status,
    /// which is 412, or 304 if a `GET` or `HEAD` request has the current version already.
    ///
    /// The `etag` is the value of the header, with its quotes, such as `"v8"` or `W/"v8"`. It is `None`
    /// for a resource without a tag. If the resource does not exist, call
    /// [`check_missing`](Self::check_missing) instead. Without a date, the conditions with a date are
    /// ignored.
    ///
    /// ```
    /// use hokuchi::{Conditions, Method, Request, Status};
    ///
    /// let mut request = Request::new(Method::Put, "/notes/1")?;
    /// request.headers.append("if-match", r#""v7""#)?;
    /// let conditions = Conditions::of(&request);
    /// assert_eq!(conditions.check(Some(r#""v7""#), None), None);
    /// assert_eq!(conditions.check(Some(r#""v8""#), None), Some(Status::PRECONDITION_FAILED));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn check(&self, etag: Option<&str>, last_modified: Option<HttpDate>) -> Option<Status> {
        self.evaluate(etag.map(str::as_bytes), last_modified)
    }

    /// Checks the conditions for a resource that does not exist yet, before a handler creates it.
    ///
    /// Only `If-Match` can fail then. With `If-None-Match: *`, a client asks to create the resource
    /// but not to replace it.
    pub fn check_missing(&self) -> Option<Status> {
        let status = Status::PRECONDITION_FAILED;
        self.if_match.is_some().then_some(status)
    }

    /// Answers with 304 or 412 instead, if the conditions ask for it.
    ///
    /// The headers `ETag` and `Last-Modified` of the response tell the version. The response stays as
    /// it is if its status is not 2xx. It also does if the method is not `GET` or `HEAD`, because the
    /// change is already done. Call [`check`](Self::check) before the change instead.
    ///
    /// A response with the status 304 has no body and none of the headers `Content-Type`,
    /// `Content-Length`, `Content-Encoding`, `Content-Language` and `Content-Range`. It has a
    /// `Last-Modified` only if it has no `ETag`. A response with the status 412 is a new one, so that
    /// caches do not store it like the original.
    pub fn apply(&self, mut response: Response) -> Response {
        if !self.is_read || !matches!(response.status.code(), 200..=299) {
            return response;
        }
        let etag = response.headers.get("etag");
        let has_etag = etag.is_some();
        let last_modified = single_date(&response.headers, "last-modified");
        match self.evaluate(etag, last_modified) {
            None => response,
            Some(Status::NOT_MODIFIED) => {
                response.status = Status::NOT_MODIFIED;
                response.body = Vec::new();
                response.stream = None;
                response.headers.retain(|name| {
                    !BODY_HEADERS.contains(&name) && !(name == b"last-modified" && has_etag)
                });
                response
            }
            Some(status) => Response::text("412 Precondition Failed").with_status(status),
        }
    }

    /// The order is that of RFC 9110, section 13.2.2.
    fn evaluate(&self, etag: Option<&[u8]>, last_modified: Option<HttpDate>) -> Option<Status> {
        let is_newer_than = |date: Option<HttpDate>| Some(last_modified? > date?);
        let is_wrong_version = match &self.if_match {
            Some(tags) => !matches(tags, etag, true),
            None => is_newer_than(self.if_unmodified_since) == Some(true),
        };
        if is_wrong_version {
            return Some(Status::PRECONDITION_FAILED);
        }
        let is_known_version = match &self.if_none_match {
            Some(tags) => matches(tags, etag, false),
            None => self.is_read && is_newer_than(self.if_modified_since) == Some(false),
        };
        let status = if self.is_read {
            Status::NOT_MODIFIED
        } else {
            Status::PRECONDITION_FAILED
        };
        is_known_version.then_some(status)
    }
}

/// Returns the date of a header, unless it is invalid or occurs twice.
fn single_date(headers: &Headers, name: &str) -> Option<HttpDate> {
    let mut values = headers.get_all(name);
    let date = HttpDate::parse(values.next()?).ok();
    date.filter(|_| values.next().is_none())
}

/// Returns whether the list has the tag, or is `*`. In a strong comparison, a weak tag never matches.
fn matches(mut list: &[u8], etag: Option<&[u8]>, is_strong: bool) -> bool {
    if list == b"*" {
        return true;
    }
    let Some((is_weak, etag)) = etag.map(split_weak) else {
        return false;
    };
    if is_strong && is_weak {
        return false;
    }
    // A tag can have a comma, so the quotes tell where it ends.
    loop {
        while let [b',' | b' ' | b'\t', rest @ ..] = list {
            list = rest;
        }
        let (is_weak, tag) = split_weak(list);
        let end = tag.iter().skip(1).position(|byte| *byte == b'"');
        let (Some(b'"'), Some(end)) = (tag.first(), end) else {
            return false;
        };
        let (tag, rest) = tag.split_at(end + 2);
        if tag == etag && !(is_strong && is_weak) {
            return true;
        }
        list = rest;
    }
}

/// Takes the mark of a weak tag away. Such a tag stays the same when only details change.
fn split_weak(etag: &[u8]) -> (bool, &[u8]) {
    match etag.strip_prefix(b"W/") {
        Some(tag) => (true, tag),
        None => (false, etag),
    }
}
