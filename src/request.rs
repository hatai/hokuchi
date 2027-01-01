use crate::{
    BodyStream, FromJson, Headers, HttpDate, InvalidJson, Method,
    forwarded::Origin,
    from_json,
    percent::{decode, decodes_to},
};
use std::{
    borrow::Cow,
    error::Error,
    fmt,
    net::{IpAddr, SocketAddr},
};

/// An HTTP request.
///
/// ```
/// use hokuchi::{Method, Request};
///
/// let request = Request::new(Method::Get, "/search?q=mother+of%20pearl")?;
/// assert_eq!(request.path(), "/search");
/// assert_eq!(request.query("q").as_deref(), Some("mother of pearl"));
/// # Ok::<(), hokuchi::InvalidTarget>(())
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    /// The method.
    pub method: Method,
    /// The headers.
    pub headers: Headers,
    /// The whole body. It is empty for a path of [`App::stream_requests`](crate::App::stream_requests).
    pub body: Vec<u8>,
    /// The body of a request for a path of [`App::stream_requests`](crate::App::stream_requests).
    /// [`Context::read`](crate::Context::read) reads it.
    pub stream: Option<BodyStream>,
    /// Where the connection comes from. Behind a proxy, this is the proxy. It is `None` without a server, but
    /// a test can set it.
    ///
    /// ```
    /// use hokuchi::{App, Method, Remote, Request};
    /// use hokuchi_runtime::block_on;
    ///
    /// let mut app = App::new();
    /// app.get("/", async |c| match c.request().remote {
    ///     Some(Remote::Tcp(address)) => c.text(format!("{} at port {}", address.ip(), address.port())),
    ///     Some(Remote::Unix) => c.text("a program on this machine"),
    ///     None => c.text("nobody"),
    /// });
    ///
    /// let mut request = Request::new(Method::Get, "/")?;
    /// request.remote = Some(Remote::Tcp("192.0.2.1:50000".parse()?));
    /// let response = block_on(app.request(request))?;
    /// assert_eq!(response.body, b"192.0.2.1 at port 50000");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub remote: Option<Remote>,
    /// When the server read the request. It is `None` without a server, but a test can set it. It is also `None`
    /// if the clock of the system is far off. [`Context::now`](crate::Context::now) shows an example.
    pub time: Option<HttpDate>,
    /// `None` without [`TrustedProxies`](crate::TrustedProxies) in front of the server.
    pub(crate) origin: Option<Origin>,
    target: String,
    path_len: usize,
}

/// The other side of a connection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Remote {
    /// An IP address and a port. If the server listens at an IPv6 address such as `[::]`, the system can
    /// report an IPv4 client as `::ffff:192.0.2.1`.
    Tcp(SocketAddr),
    /// A program on the same machine, which has connected to the Unix socket of the server.
    Unix,
}

impl Request {
    /// Creates what stays in a context after its request has moved to another one.
    pub(crate) fn empty() -> Self {
        Self {
            method: Method::Get,
            headers: Headers::new(),
            body: Vec::new(),
            stream: None,
            remote: None,
            time: None,
            origin: None,
            target: String::new(),
            path_len: 0,
        }
    }

    /// Returns a copy without the body.
    pub(crate) fn head(&self) -> Self {
        Self {
            method: self.method,
            headers: self.headers.clone(),
            body: Vec::new(),
            stream: None,
            remote: self.remote,
            time: self.time,
            origin: self.origin,
            target: self.target.clone(),
            path_len: self.path_len,
        }
    }

    /// Creates a request without headers and body.
    ///
    /// The target is a path that starts with `/`, and an optional query after `?`. Characters
    /// outside visible ASCII must be percent-encoded. `OPTIONS` also accepts the target `*`.
    ///
    /// A segment `.` or `..` is refused, also when it is encoded. Clients resolve these before they send
    /// a request, and a path that keeps them could pass a check for another path.
    ///
    /// A full URL, which clients send to proxies, is refused. An HTTP parser takes the path and the
    /// query out of it first.
    pub fn new(method: Method, target: impl Into<String>) -> Result<Self, InvalidTarget> {
        let target = target.into();
        let is_asterisk = method == Method::Options && target == "*";
        if !is_asterisk && !(target.starts_with('/') && is_target(&target)) {
            return Err(InvalidTarget);
        }
        let path_len = target.find('?').unwrap_or(target.len());
        if has_dot_segment(&target[..path_len]) {
            return Err(InvalidTarget);
        }
        Ok(Self {
            method,
            headers: Headers::new(),
            body: Vec::new(),
            stream: None,
            remote: None,
            time: None,
            origin: None,
            target,
            path_len,
        })
    }

    /// Returns the address of the client.
    ///
    /// Without [`AppOptions::trusted_proxies`](crate::AppOptions::trusted_proxies), it is the address in
    /// [`remote`](Self::remote), which is the last proxy if there is one. With them, it is what the proxies
    /// say, or the address of a proxy if their headers name nobody else. An IPv4 address inside IPv6 becomes an
    /// IPv4 address.
    ///
    /// It is `None` for the client of a Unix socket, and if a proxy does not know the address.
    pub fn client_ip(&self) -> Option<IpAddr> {
        match (&self.origin, self.remote) {
            (Some(origin), _) => origin.client,
            (None, Some(Remote::Tcp(address))) => Some(address.ip().to_canonical()),
            (None, _) => None,
        }
    }

    /// Returns whether the client used HTTPS. Only a proxy of
    /// [`AppOptions::trusted_proxies`](crate::AppOptions::trusted_proxies) can say that, because the server
    /// has no HTTPS of its own.
    pub fn is_https(&self) -> bool {
        self.origin.as_ref().is_some_and(|origin| origin.is_https)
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
            .filter(move |(key, _)| decodes_to(key, name, true))
            .map(|(_, value)| decode(value, true))
    }

    /// Reads the body as JSON, whatever the header `content-type` says.
    ///
    /// ```
    /// use hokuchi::{App, Status, json_object};
    ///
    /// struct User {
    ///     name: String,
    /// }
    ///
    /// json_object!(User { name });
    ///
    /// let mut app = App::new();
    /// app.post("/users", async |mut c| match c.request().json::<User>() {
    ///     Ok(user) => c.json(&user),
    ///     Err(error) => {
    ///         c.status(Status::BAD_REQUEST);
    ///         c.text(error.to_string())
    ///     }
    /// });
    /// ```
    pub fn json<T: FromJson>(&self) -> Result<T, InvalidJson> {
        from_json(&self.body)
    }
}

/// `#` starts a fragment, which clients never send.
/// The loop has no early exit, so that the compiler can check many bytes at once.
fn is_target(target: &str) -> bool {
    target.bytes().fold(true, |valid, byte| {
        valid & (byte > b' ') & (byte < 127) & (byte != b'#')
    })
}

fn has_dot_segment(path: &str) -> bool {
    let mut bytes = path.bytes().enumerate();
    bytes.any(|(at, byte)| byte == b'/' && is_dot_segment(&path.as_bytes()[at + 1..]))
}

/// Returns whether the path starts with a segment of one or two dots, which can be encoded.
fn is_dot_segment(path: &[u8]) -> bool {
    let after_dot = |path: &[u8]| match path {
        [b'.', ..] => 1,
        [b'%', b'2', b'e' | b'E', ..] => 3,
        _ => 0,
    };
    let first = after_dot(path);
    let rest = &path[first..];
    let rest = &rest[after_dot(rest)..];
    first > 0 && matches!(rest, [] | [b'/', ..])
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
