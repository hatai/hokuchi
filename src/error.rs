use std::fmt;

/// What a handler returns.
pub type Result<T = crate::Response> = std::result::Result<T, Error>;

/// Any error that a handler returns.
///
/// Every type that implements [`std::error::Error`] converts into it, so `?` works in handlers. The
/// client sees the message only if the handler of [`App::on_error`](crate::App::on_error) sends it.
pub struct Error(Box<dyn std::error::Error + Send + Sync>);

impl Error {
    /// Creates an error from a message or from a boxed error.
    pub fn new(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        Self(error.into())
    }

    /// Returns the original error if it has the type `E`, for example to choose a status for it.
    pub fn downcast_ref<E: std::error::Error + 'static>(&self) -> Option<&E> {
        self.0.downcast_ref()
    }
}

// `Error` cannot implement `std::error::Error`, because this would then convert it into itself.
impl<E: std::error::Error + Send + Sync + 'static> From<E> for Error {
    fn from(error: E) -> Self {
        Self(error.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
