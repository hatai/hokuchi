use crate::{Headers, InvalidHeader};
use std::{error::Error, fmt};

/// An HTTP response.
///
/// ```
/// use raden::{Response, Status};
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
    /// The whole body.
    pub body: Vec<u8>,
}

impl Response {
    /// Creates a response without headers and body.
    pub const fn new(status: Status) -> Self {
        Self {
            status,
            headers: Headers::new(),
            body: Vec::new(),
        }
    }

    /// Creates a plain text response with the status 200.
    pub fn text(body: impl Into<String>) -> Self {
        Self::with_type("text/plain; charset=UTF-8", body.into())
    }

    /// Creates an HTML response with the status 200. The caller escapes the text in it.
    pub fn html(body: impl Into<String>) -> Self {
        Self::with_type("text/html; charset=UTF-8", body.into())
    }

    /// Creates a JSON response with the status 200. The body must be JSON already.
    pub fn json(body: impl Into<String>) -> Self {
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
    fn with_type(content_type: &str, body: String) -> Self {
        let mut headers = Headers::new();
        headers.push(b"content-type".iter().copied(), content_type.as_bytes());
        Self {
            status: Status::OK,
            headers,
            body: body.into_bytes(),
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
    pub const OK: Self = Self(200);
    pub const CREATED: Self = Self(201);
    pub const ACCEPTED: Self = Self(202);
    pub const NO_CONTENT: Self = Self(204);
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
    pub const CONFLICT: Self = Self(409);
    pub const CONTENT_TOO_LARGE: Self = Self(413);
    pub const UNPROCESSABLE_CONTENT: Self = Self(422);
    pub const TOO_MANY_REQUESTS: Self = Self(429);
    pub const INTERNAL_SERVER_ERROR: Self = Self(500);
    pub const NOT_IMPLEMENTED: Self = Self(501);
    pub const SERVICE_UNAVAILABLE: Self = Self(503);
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
