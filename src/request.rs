use crate::{Headers, Method};
use std::{borrow::Cow, error::Error, fmt};

/// An HTTP request.
///
/// ```
/// use raden::{Method, Request};
///
/// let request = Request::new(Method::Get, "/search?q=mother+of%20pearl")?;
/// assert_eq!(request.path(), "/search");
/// assert_eq!(request.query("q").as_deref(), Some("mother of pearl"));
/// # Ok::<(), raden::InvalidTarget>(())
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    /// The method.
    pub method: Method,
    /// The headers.
    pub headers: Headers,
    /// The whole body.
    pub body: Vec<u8>,
    target: String,
    path_len: usize,
}

impl Request {
    /// Creates a request without headers and body.
    ///
    /// The target is a path that starts with `/`, and an optional query after `?`. Characters
    /// outside visible ASCII must be percent-encoded. `OPTIONS` also accepts the target `*`.
    ///
    /// A full URL, which clients send to proxies, is refused. An HTTP parser takes the path and the
    /// query out of it first.
    pub fn new(method: Method, target: impl Into<String>) -> Result<Self, InvalidTarget> {
        let target = target.into();
        let is_asterisk = method == Method::Options && target == "*";
        if !is_asterisk && !(target.starts_with('/') && is_target(&target)) {
            return Err(InvalidTarget);
        }
        Ok(Self {
            method,
            headers: Headers::new(),
            body: Vec::new(),
            path_len: target.find('?').unwrap_or(target.len()),
            target,
        })
    }

    /// Returns the path as the client sent it, without decoding.
    pub fn path(&self) -> &str {
        &self.target[..self.path_len]
    }

    /// Returns the text after the first `?`, without decoding.
    pub fn query_string(&self) -> Option<&str> {
        self.target.get(self.path_len + 1..)
    }

    /// Returns the first value of a query parameter.
    ///
    /// The name and the value are decoded as an HTML form encodes them: `+` is a space, and `%2B`
    /// is a `+`. An incomplete percent code stays as it is, and invalid UTF-8 becomes U+FFFD.
    pub fn query(&self, name: &str) -> Option<Cow<'_, str>> {
        self.query_all(name).next()
    }

    /// Returns every value of a query parameter, decoded like [`query`](Self::query).
    pub fn query_all<'a, 'n>(
        &'a self,
        name: &'n str,
    ) -> impl Iterator<Item = Cow<'a, str>> + use<'a, 'n> {
        self.query_string()
            .unwrap_or_default()
            .split('&')
            .filter(|field| !field.is_empty())
            .map(|field| field.split_once('=').unwrap_or((field, "")))
            .filter(move |(key, _)| is_name(key, name))
            .map(|(_, value)| decode(value))
    }
}

/// `#` starts a fragment, which clients never send.
/// The loop has no early exit, so that the compiler can check many bytes at once.
fn is_target(target: &str) -> bool {
    target.bytes().fold(true, |valid, byte| {
        valid & (byte > b' ') & (byte < 127) & (byte != b'#')
    })
}

/// Most names are not encoded, so they compare without a copy.
fn is_name(encoded: &str, name: &str) -> bool {
    if is_encoded(encoded) {
        decode(encoded) == name
    } else {
        encoded == name
    }
}

fn is_encoded(text: &str) -> bool {
    text.bytes().any(|byte| byte == b'%' || byte == b'+')
}

fn decode(text: &str) -> Cow<'_, str> {
    if !is_encoded(text) {
        return Cow::Borrowed(text);
    }
    let mut decoded = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [byte, tail @ ..] = rest {
        rest = tail;
        decoded.push(match (byte, tail) {
            (b'+', _) => b' ',
            (b'%', [high, low, after @ ..]) => match (hex(*high), hex(*low)) {
                (Some(high), Some(low)) => {
                    rest = after;
                    high * 16 + low
                }
                _ => b'%',
            },
            _ => *byte,
        });
    }
    Cow::Owned(String::from_utf8_lossy_owned(decoded))
}

fn hex(byte: u8) -> Option<u8> {
    char::from(byte).to_digit(16).map(|digit| digit as u8)
}

/// The error for a request target that is not a path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidTarget;

impl fmt::Display for InvalidTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid request target")
    }
}

impl Error for InvalidTarget {}
