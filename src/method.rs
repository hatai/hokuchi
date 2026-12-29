use crate::headers::is_name;
use std::{error::Error, fmt, str::FromStr};

/// An HTTP request method.
///
/// ```
/// use raden::Method;
///
/// assert_eq!("GET".parse(), Ok(Method::Get));
/// assert_eq!(Method::Get.as_str(), "GET");
///
/// let purge: Method = "PURGE".parse()?;
/// assert_eq!(purge.as_str(), "PURGE");
/// # Ok::<(), raden::InvalidMethod>(())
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
    /// Like `GET`, but the request has a body with the query.
    Query,
    Trace,
    /// Any other method, such as `PURGE`. Parsing a name creates it.
    Custom(CustomMethod),
}

/// The name of a method that [`Method`] does not list. It has at most 23 characters.
#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub struct CustomMethod {
    /// The name is inline, because clients choose it, and most requests need no memory for it.
    bytes: [u8; 23],
    len: u8,
}

impl Method {
    /// Returns the method as it appears in a request line.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Connect => "CONNECT",
            Self::Delete => "DELETE",
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Options => "OPTIONS",
            Self::Patch => "PATCH",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Query => "QUERY",
            Self::Trace => "TRACE",
            Self::Custom(name) => name.as_str(),
        }
    }
}

impl CustomMethod {
    fn as_str(&self) -> &str {
        let name = &self.bytes[..usize::from(self.len)];
        str::from_utf8(name).expect("a method name is ASCII")
    }
}

impl fmt::Debug for CustomMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_str().fmt(f)
    }
}

impl FromStr for Method {
    type Err = InvalidMethod;

    /// Parses a method. Method names are case-sensitive, so `get` is not `GET`.
    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Ok(match name {
            "CONNECT" => Self::Connect,
            "DELETE" => Self::Delete,
            "GET" => Self::Get,
            "HEAD" => Self::Head,
            "OPTIONS" => Self::Options,
            "PATCH" => Self::Patch,
            "POST" => Self::Post,
            "PUT" => Self::Put,
            "QUERY" => Self::Query,
            "TRACE" => Self::Trace,
            _ => {
                let mut bytes = [0; 23];
                let start = bytes.get_mut(..name.len()).ok_or(InvalidMethod)?;
                if !is_name(name.as_bytes()) {
                    return Err(InvalidMethod);
                }
                start.copy_from_slice(name.as_bytes());
                let len = name.len() as u8;
                Self::Custom(CustomMethod { bytes, len })
            }
        })
    }
}

/// The error for a method name that is empty, has more than 23 characters, or has a character that
/// HTTP does not allow in it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidMethod;

impl fmt::Display for InvalidMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid HTTP method")
    }
}

impl Error for InvalidMethod {}
