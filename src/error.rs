use crate::{Response, Status};
use std::{
    error::Error as StdError,
    fmt::{self, Write as _},
    io::Write as _,
};

/// The message of an error without a status.
const INTERNAL: &str = "Internal Server Error";

/// What a handler returns.
pub type Result<T = crate::Response> = std::result::Result<T, Error>;

type BoxedError = Box<dyn StdError + Send + Sync>;

/// Any error that a handler returns.
///
/// Every type that implements [`std::error::Error`] converts into it, so `?` works in handlers. The
/// client then gets the status 500 without details. For an error that the client can understand, use
/// [`Error::http`]:
///
/// ```
/// use hokuchi::{App, Error, Status};
///
/// let mut app = App::new();
/// app.get("/double/:number", async |c| {
///     let number = c.param("number").unwrap_or_default().parse::<u32>();
///     let number = number.map_err(|error| Error::http(Status::BAD_REQUEST, "Not a number").with_cause(error))?;
///     c.text((u64::from(number) * 2).to_string())
/// });
/// ```
pub struct Error(Kind);

enum Kind {
    Other(BoxedError),
    /// Boxed, because every handler returns the size of an error.
    Http(Box<HttpError>),
}

#[derive(Debug)]
struct HttpError {
    status: Status,
    message: String,
    cause: Option<BoxedError>,
    response: Option<Response>,
}

impl Error {
    /// Creates an error from a message or from a boxed error. The client does not see it.
    pub fn new(error: impl Into<BoxedError>) -> Self {
        Self(Kind::Other(error.into()))
    }

    /// Creates an error that the client gets as a text response with this status and message.
    pub fn http(status: Status, message: impl Into<String>) -> Self {
        Self(Kind::Http(Box::new(HttpError {
            status,
            message: message.into(),
            cause: None,
            response: None,
        })))
    }

    /// Adds the reason for the error. It never goes to the client. It goes to stderr, unless a handler of
    /// [`App::on_error`](crate::App::on_error) answers.
    ///
    /// An error without a status is only a reason itself. It becomes an error with the status 500 and
    /// the new reason.
    #[must_use]
    pub fn with_cause(self, cause: impl Into<BoxedError>) -> Self {
        let mut error = self.into_http();
        error.cause = Some(cause.into());
        Self(Kind::Http(error))
    }

    /// Replaces the text response, for example to add a header such as `www-authenticate`.
    ///
    /// The response gets the status of the error. An error without a status becomes one with the
    /// status 500.
    ///
    /// ```
    /// use hokuchi::{Error, Response, Status};
    ///
    /// let mut response = Response::text("Sign in first");
    /// response.headers.set("www-authenticate", "Basic")?;
    /// let error = Error::http(Status::UNAUTHORIZED, "Sign in first").with_response(response);
    /// assert_eq!(error.into_response().status, Status::UNAUTHORIZED);
    /// # Ok::<(), hokuchi::Error>(())
    /// ```
    #[must_use]
    pub fn with_response(self, response: Response) -> Self {
        let mut error = self.into_http();
        error.response = Some(response);
        Self(Kind::Http(error))
    }

    fn into_http(self) -> Box<HttpError> {
        match self.0 {
            Kind::Http(error) => error,
            Kind::Other(cause) => Box::new(HttpError {
                status: Status::INTERNAL_SERVER_ERROR,
                message: INTERNAL.into(),
                cause: Some(cause),
                response: None,
            }),
        }
    }

    /// Returns the status, or `None` for an error that did not come from [`Error::http`]. The text of
    /// such an error can contain secrets.
    pub fn status(&self) -> Option<Status> {
        match &self.0 {
            Kind::Http(error) => Some(error.status),
            Kind::Other(_) => None,
        }
    }

    /// Returns the reason for the error from [`with_cause`](Self::with_cause).
    pub fn cause(&self) -> Option<&(dyn StdError + Send + Sync + 'static)> {
        match &self.0 {
            Kind::Http(error) => error.cause.as_deref(),
            Kind::Other(_) => None,
        }
    }

    /// Returns the original error if it has the type `E`, for example to choose a status for it. It also
    /// finds the cause of an error from [`Error::http`].
    pub fn downcast_ref<E: StdError + 'static>(&self) -> Option<&E> {
        match &self.0 {
            Kind::Http(error) => error.cause.as_ref()?.downcast_ref(),
            Kind::Other(error) => error.downcast_ref(),
        }
    }

    /// Returns the response that the client gets if no handler of
    /// [`App::on_error`](crate::App::on_error) answers.
    ///
    /// It has the status and the message of [`Error::http`], or the response of
    /// [`with_response`](Self::with_response). Any other error gives the status 500 without details.
    pub fn into_response(self) -> Response {
        let error = match self.0 {
            Kind::Http(error) => *error,
            Kind::Other(_) => {
                return Response::text("500 Internal Server Error")
                    .with_status(Status::INTERNAL_SERVER_ERROR);
            }
        };
        let response = error.response;
        response
            .unwrap_or_else(|| Response::text(error.message))
            .with_status(error.status)
    }

    pub(crate) fn has_response(&self) -> bool {
        matches!(&self.0, Kind::Http(error) if error.response.is_some())
    }

    /// Writes the reason for the error to stderr, unless the client gets all of the error.
    pub(crate) fn log(&self) {
        if let Some(line) = self.log_line() {
            // The program goes on when nobody reads its output.
            let _ = std::io::stderr().write_all(line.as_bytes());
        }
    }

    /// Returns a line with the reason for the error, unless the client gets all of it.
    fn log_line(&self) -> Option<String> {
        let (status, message, cause) = match &self.0 {
            Kind::Http(error) => (error.status, &*error.message, error.cause.as_deref()?),
            Kind::Other(error) => (Status::INTERNAL_SERVER_ERROR, INTERNAL, &**error),
        };
        let mut text = format!("{} {message}", status.code());
        let mut next: Option<&dyn StdError> = Some(cause);
        while let Some(error) = next {
            // An error that cannot describe itself must not stop the answer.
            let _ = write!(text, ": {error}");
            next = error.source();
        }
        // A client can choose a part of the text, and must not write a second line with it.
        let mut line = "hokuchi: ".to_owned();
        for character in text.chars() {
            if character.is_control() {
                write!(line, "\\x{:02x}", u32::from(character)).expect("a string takes every text");
            } else {
                line.push(character);
            }
        }
        line.push('\n');
        Some(line)
    }
}

// `Error` cannot implement `std::error::Error`, because this would then convert it into itself.
impl<E: StdError + Send + Sync + 'static> From<E> for Error {
    fn from(error: E) -> Self {
        Self::new(error)
    }
}

/// Writes the message. For an error from [`Error::http`], this is the one for the client.
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Kind::Http(error) => f.write_str(&error.message),
            Kind::Other(error) => error.fmt(f),
        }
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Kind::Http(error) => error.fmt(f),
            Kind::Other(error) => error.fmt(f),
        }
    }
}
