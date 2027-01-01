use crate::{BodyStream, Headers, InvalidHeader, ToJson, to_json};
use std::{error::Error, fmt};

/// An HTTP response.
///
/// ```
/// use hokuchi::{Response, Status};
///
/// let response = Response::text("Not here").with_status(Status::NOT_FOUND);
/// assert_eq!(response.status.code(), 404);
/// assert_eq!(response.body, b"Not here");
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Response {
    /// The status.
    pub status: Status,
    /// The headers.
    pub headers: Headers,
    /// The whole body, or its start if there is a [`stream`](Self::stream).
    pub body: Vec<u8>,
    /// Produces the rest of the body over time. See [`Context::stream`](crate::Context::stream).
    pub stream: Option<BodyStream>,
}

impl Response {
    /// Creates a response without headers and body.
    pub const fn new(status: Status) -> Self {
        Self {
            status,
            headers: Headers::new(),
            body: Vec::new(),
            stream: None,
        }
    }

    /// Returns the whole body. It waits for the end of a [`stream`](Self::stream).
    ///
    /// It fails when the producer fails, or when the body has more than `limit` bytes.
    ///
    /// ```
    /// use hokuchi::{App, Method, Request};
    ///
    /// # let run = async {
    /// let mut app = App::new();
    /// app.get("/", async |c| c.stream(async |mut out| out.write("Hello").await));
    ///
    /// let response = app.request(Request::new(Method::Get, "/")?).await;
    /// assert_eq!(response.collect(1_000).await?, b"Hello");
    /// # hokuchi::Result::Ok(()) };
    /// # let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    /// # assert!(matches!(std::pin::pin!(run).poll(&mut context), std::task::Poll::Ready(Ok(()))));
    /// ```
    pub async fn collect(self, limit: usize) -> crate::Result<Vec<u8>> {
        let Self {
            mut body, stream, ..
        } = self;
        if let Some(mut stream) = stream {
            while body.len() <= limit
                && let Some(piece) = stream.next().await
            {
                body.extend(piece?);
            }
        }
        if body.len() > limit {
            return Err(crate::Error::new("the response body is too large"));
        }
        Ok(body)
    }

    /// Creates a plain text response with the status 200.
    pub fn text(body: impl Into<String>) -> Self {
        Self::with_type("text/plain; charset=UTF-8", body.into())
    }

    /// Creates an HTML response with the status 200. The caller escapes the text in it.
    pub fn html(body: impl Into<String>) -> Self {
        Self::with_type("text/html; charset=UTF-8", body.into())
    }

    /// Creates a JSON response with the status 200 from a value.
    ///
    /// A string becomes a JSON string. For a text that is JSON already, use
    /// [`json_text`](Self::json_text).
    pub fn json(value: &(impl ToJson + ?Sized)) -> Self {
        Self::json_text(to_json(value))
    }

    /// Creates a JSON response with the status 200 from a text that is JSON already.
    pub fn json_text(body: impl Into<String>) -> Self {
        Self::with_type("application/json", body.into())
    }

    /// Creates a response with the status 302 that sends the client to another URL.
    ///
    /// Characters outside ASCII are percent-encoded. The caller encodes everything else.
    pub fn redirect(location: &str) -> Result<Self, InvalidHeader> {
        let mut response = Self::new(Status::FOUND);
        response
            .headers
            .append("location", encode_non_ascii(location))?;
        Ok(response)
    }

    /// Replaces the status.
    pub fn with_status(mut self, status: Status) -> Self {
        self.status = status;
        self
    }

    /// The content type must be a valid header value.
    pub(crate) fn with_type(content_type: &str, body: String) -> Self {
        let mut headers = Headers::new();
        headers.push(b"content-type".iter().copied(), content_type.as_bytes());
        Self {
            status: Status::OK,
            headers,
            body: body.into_bytes(),
            stream: None,
        }
    }
}

fn encode_non_ascii(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii() {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// An HTTP status code from 100 to 599.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Status(u16);

#[allow(missing_docs)]
impl Status {
    pub const SWITCHING_PROTOCOLS: Self = Self(101);
    pub const OK: Self = Self(200);
    pub const CREATED: Self = Self(201);
    pub const ACCEPTED: Self = Self(202);
    pub const NO_CONTENT: Self = Self(204);
    pub const PARTIAL_CONTENT: Self = Self(206);
    pub const MOVED_PERMANENTLY: Self = Self(301);
    pub const FOUND: Self = Self(302);
    pub const SEE_OTHER: Self = Self(303);
    pub const NOT_MODIFIED: Self = Self(304);
    pub const TEMPORARY_REDIRECT: Self = Self(307);
    pub const PERMANENT_REDIRECT: Self = Self(308);
    pub const BAD_REQUEST: Self = Self(400);
    pub const UNAUTHORIZED: Self = Self(401);
    pub const FORBIDDEN: Self = Self(403);
    pub const NOT_FOUND: Self = Self(404);
    pub const METHOD_NOT_ALLOWED: Self = Self(405);
    pub const REQUEST_TIMEOUT: Self = Self(408);
    pub const CONFLICT: Self = Self(409);
    pub const PRECONDITION_FAILED: Self = Self(412);
    pub const CONTENT_TOO_LARGE: Self = Self(413);
    pub const URI_TOO_LONG: Self = Self(414);
    pub const UNSUPPORTED_MEDIA_TYPE: Self = Self(415);
    pub const RANGE_NOT_SATISFIABLE: Self = Self(416);
    pub const UNPROCESSABLE_CONTENT: Self = Self(422);
    pub const UPGRADE_REQUIRED: Self = Self(426);
    pub const TOO_MANY_REQUESTS: Self = Self(429);
    pub const REQUEST_HEADER_FIELDS_TOO_LARGE: Self = Self(431);
    pub const INTERNAL_SERVER_ERROR: Self = Self(500);
    pub const NOT_IMPLEMENTED: Self = Self(501);
    pub const SERVICE_UNAVAILABLE: Self = Self(503);
    pub const GATEWAY_TIMEOUT: Self = Self(504);
    pub const HTTP_VERSION_NOT_SUPPORTED: Self = Self(505);
}

impl Status {
    /// Creates a status from its number.
    pub const fn new(code: u16) -> Result<Self, InvalidStatus> {
        match code {
            100..=599 => Ok(Self(code)),
            _ => Err(InvalidStatus),
        }
    }

    /// Returns the number.
    pub const fn code(self) -> u16 {
        self.0
    }

    /// Returns whether a response with this status can have a body.
    pub(crate) fn allows_body(self) -> bool {
        self.0 >= 200 && self != Self::NO_CONTENT && self != Self::NOT_MODIFIED
    }

    /// Returns the text for the status line, or an empty text for a code without a constant. Clients
    /// ignore it.
    pub(crate) const fn reason(self) -> &'static str {
        match self {
            Self::SWITCHING_PROTOCOLS => "Switching Protocols",
            Self::OK => "OK",
            Self::CREATED => "Created",
            Self::ACCEPTED => "Accepted",
            Self::NO_CONTENT => "No Content",
            Self::PARTIAL_CONTENT => "Partial Content",
            Self::MOVED_PERMANENTLY => "Moved Permanently",
            Self::FOUND => "Found",
            Self::SEE_OTHER => "See Other",
            Self::NOT_MODIFIED => "Not Modified",
            Self::TEMPORARY_REDIRECT => "Temporary Redirect",
            Self::PERMANENT_REDIRECT => "Permanent Redirect",
            Self::BAD_REQUEST => "Bad Request",
            Self::UNAUTHORIZED => "Unauthorized",
            Self::FORBIDDEN => "Forbidden",
            Self::NOT_FOUND => "Not Found",
            Self::METHOD_NOT_ALLOWED => "Method Not Allowed",
            Self::REQUEST_TIMEOUT => "Request Timeout",
            Self::CONFLICT => "Conflict",
            Self::PRECONDITION_FAILED => "Precondition Failed",
            Self::CONTENT_TOO_LARGE => "Content Too Large",
            Self::URI_TOO_LONG => "URI Too Long",
            Self::UNSUPPORTED_MEDIA_TYPE => "Unsupported Media Type",
            Self::RANGE_NOT_SATISFIABLE => "Range Not Satisfiable",
            Self::UNPROCESSABLE_CONTENT => "Unprocessable Content",
            Self::UPGRADE_REQUIRED => "Upgrade Required",
            Self::TOO_MANY_REQUESTS => "Too Many Requests",
            Self::REQUEST_HEADER_FIELDS_TOO_LARGE => "Request Header Fields Too Large",
            Self::INTERNAL_SERVER_ERROR => "Internal Server Error",
            Self::NOT_IMPLEMENTED => "Not Implemented",
            Self::SERVICE_UNAVAILABLE => "Service Unavailable",
            Self::GATEWAY_TIMEOUT => "Gateway Timeout",
            Self::HTTP_VERSION_NOT_SUPPORTED => "HTTP Version Not Supported",
            _ => "",
        }
    }
}

/// The error for a number that is not a status code.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidStatus;

impl fmt::Display for InvalidStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid status code")
    }
}

impl Error for InvalidStatus {}
