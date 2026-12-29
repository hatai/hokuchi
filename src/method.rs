use std::{error::Error, fmt, str::FromStr};

/// An HTTP request method.
///
/// ```
/// use raden::Method;
///
/// assert_eq!("GET".parse(), Ok(Method::Get));
/// assert_eq!(Method::Get.as_str(), "GET");
/// ```
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[allow(missing_docs)]
pub enum Method {
    Connect,
    Delete,
    Get,
    Head,
    Options,
    Patch,
    Post,
    Put,
    Trace,
}

impl Method {
    /// Returns the method as it appears in a request line.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Connect => "CONNECT",
            Self::Delete => "DELETE",
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Options => "OPTIONS",
            Self::Patch => "PATCH",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Trace => "TRACE",
        }
    }
}

impl FromStr for Method {
    type Err = UnknownMethod;

    /// Parses a method. Method names are case-sensitive.
    fn from_str(name: &str) -> Result<Self, Self::Err> {
        match name {
            "CONNECT" => Ok(Self::Connect),
            "DELETE" => Ok(Self::Delete),
            "GET" => Ok(Self::Get),
            "HEAD" => Ok(Self::Head),
            "OPTIONS" => Ok(Self::Options),
            "PATCH" => Ok(Self::Patch),
            "POST" => Ok(Self::Post),
            "PUT" => Ok(Self::Put),
            "TRACE" => Ok(Self::Trace),
            _ => Err(UnknownMethod),
        }
    }
}

/// The error for a method name that raden does not know.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UnknownMethod;

impl fmt::Display for UnknownMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("unknown HTTP method")
    }
}

impl Error for UnknownMethod {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_method_round_trips() {
        for name in [
            "CONNECT", "DELETE", "GET", "HEAD", "OPTIONS", "PATCH", "POST", "PUT", "TRACE",
        ] {
            assert_eq!(name.parse().map(Method::as_str), Ok(name));
        }
    }

    #[test]
    fn unknown_methods_are_refused() {
        for name in ["", "get", "GET ", "BREW"] {
            assert_eq!(name.parse::<Method>(), Err(UnknownMethod));
        }
    }
}
