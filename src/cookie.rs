use crate::{HttpDate, Request, Response, headers::is_name};
use std::{error::Error, fmt};

/// The space that a header reserves. It fits most cookies, so they allocate once.
const HEADER_BYTES: usize = 128;

/// The first second of the year 1601. Browsers ignore an earlier `Expires`.
const YEAR_1601: i64 = -11_644_473_600;

/// A cookie for [`Response::set_cookie`].
///
/// ```
/// use hokuchi::{Cookie, Response, SameSite};
///
/// let mut cookie = Cookie::new("session", "0123456789abcdef");
/// cookie.max_age = Some(3600);
/// cookie.secure = true;
/// cookie.http_only = true;
/// cookie.same_site = Some(SameSite::Lax);
///
/// let mut response = Response::text("Welcome");
/// response.set_cookie(&cookie)?;
/// assert_eq!(
///     response.headers.get("set-cookie"),
///     Some(&b"session=0123456789abcdef; Path=/; Max-Age=3600; Secure; HttpOnly; SameSite=Lax"[..]),
/// );
/// # Ok::<(), hokuchi::InvalidCookie>(())
/// ```
///
/// Browsers ignore a cookie without the attributes that it needs, so these cookies are errors:
///
/// - A name that starts with `__Host-` needs `secure`, the path `/`, and no domain.
/// - A name that starts with `__Secure-` needs `secure`.
/// - [`SameSite::None`] and `partitioned` need `secure`.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Cookie {
    /// The name, which has the same characters as the name of a header.
    pub name: String,
    /// The value. It can have the visible ASCII characters except `"`, `,`, `;` and `\`. Encode any
    /// other text first, for example with percent codes.
    pub value: String,
    /// The path that gets the cookie, together with the paths below it. The default is `/`. With
    /// `None`, the browser takes the directory of the request.
    pub path: Option<String>,
    /// The host that gets the cookie, together with its subdomains. With `None`, only the host that
    /// sets the cookie gets it.
    pub domain: Option<String>,
    /// The seconds until the browser deletes the cookie. It wins over `expires`.
    pub max_age: Option<u64>,
    /// When the browser deletes the cookie. Without this and `max_age`, it does so when it closes.
    pub expires: Option<HttpDate>,
    /// Whether the browser sends the cookie only over HTTPS.
    pub secure: bool,
    /// Whether the browser hides the cookie from scripts.
    pub http_only: bool,
    /// Whether requests from other sites include the cookie. With `None`, the browser decides.
    pub same_site: Option<SameSite>,
    /// Whether an embedded page gets a separate cookie for each top-level site.
    pub partitioned: bool,
}

/// Which requests from other sites include a cookie.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SameSite {
    /// None of them.
    Strict,
    /// Only those that open a page, such as a click on a link.
    Lax,
    /// All of them.
    None,
}

impl Cookie {
    /// Creates a cookie with the path `/` and without other attributes.
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            path: Some("/".to_owned()),
            domain: None,
            max_age: None,
            expires: None,
            secure: false,
            http_only: false,
            same_site: None,
            partitioned: false,
        }
    }

    /// Refuses a character that could end the attribute or the header, and a cookie that browsers
    /// ignore.
    fn check(&self) -> Result<(), InvalidCookie> {
        if !is_name(self.name.as_bytes()) {
            return Err(InvalidCookie::Name);
        }
        if !self.value.bytes().all(is_value_byte) {
            return Err(InvalidCookie::Value);
        }
        if let Some(path) = &self.path
            && !(path.starts_with('/') && path.bytes().all(is_attribute_byte))
        {
            return Err(InvalidCookie::Path);
        }
        if let Some(domain) = &self.domain
            && !(!domain.is_empty() && domain.bytes().all(is_attribute_byte))
        {
            return Err(InvalidCookie::Domain);
        }
        if self
            .expires
            .is_some_and(|expires| expires.unix_seconds() < YEAR_1601)
        {
            return Err(InvalidCookie::Expires);
        }
        self.check_attributes()
    }

    /// Refuses a cookie without the attributes that it needs.
    pub(crate) fn check_attributes(&self) -> Result<(), InvalidCookie> {
        // Browsers compare the prefixes without case.
        let has_prefix = |prefix: &str| {
            let start = self.name.as_bytes().get(..prefix.len());
            start.is_some_and(|start| start.eq_ignore_ascii_case(prefix.as_bytes()))
        };
        let is_host = has_prefix("__Host-");
        if is_host && self.path.as_deref() != Some("/") {
            return Err(InvalidCookie::Path);
        }
        if is_host && self.domain.is_some() {
            return Err(InvalidCookie::Domain);
        }
        let needs_secure = is_host
            || has_prefix("__Secure-")
            || self.same_site == Some(SameSite::None)
            || self.partitioned;
        if needs_secure && !self.secure {
            return Err(InvalidCookie::Secure);
        }
        Ok(())
    }

    /// Returns the header. [`check`](Self::check) must allow the cookie first.
    fn to_header(&self) -> String {
        let mut header = String::with_capacity(HEADER_BYTES);
        let mut push = |name, value: &str| {
            header.push_str(name);
            header.push_str(value);
        };
        push(&self.name, "=");
        push(&self.value, "");
        if let Some(path) = &self.path {
            push("; Path=", path);
        }
        if let Some(domain) = &self.domain {
            push("; Domain=", domain);
        }
        if let Some(max_age) = self.max_age {
            push("; Max-Age=", &max_age.to_string());
        }
        if let Some(expires) = self.expires {
            push("; Expires=", &expires.to_string());
        }
        if self.secure {
            push("; Secure", "");
        }
        if self.http_only {
            push("; HttpOnly", "");
        }
        match self.same_site {
            Some(SameSite::Strict) => push("; SameSite=", "Strict"),
            Some(SameSite::Lax) => push("; SameSite=", "Lax"),
            Some(SameSite::None) => push("; SameSite=", "None"),
            None => {}
        }
        if self.partitioned {
            push("; Partitioned", "");
        }
        header
    }
}

/// The `cookie-octet` of RFC 6265, section 4.1.1.
fn is_value_byte(byte: u8) -> bool {
    byte.is_ascii_graphic() && !matches!(byte, b'"' | b',' | b';' | b'\\')
}

fn is_attribute_byte(byte: u8) -> bool {
    byte.is_ascii_graphic() && byte != b';'
}

impl Response {
    /// Adds a `Set-Cookie` header. An error changes nothing.
    pub fn set_cookie(&mut self, cookie: &Cookie) -> Result<(), InvalidCookie> {
        cookie.check()?;
        let name = b"set-cookie".iter().copied();
        self.headers.push(name, cookie.to_header().as_bytes());
        Ok(())
    }

    /// Adds a `Set-Cookie` header that deletes a cookie. An error changes nothing.
    ///
    /// Give it the cookie that you set. The browser deletes only a cookie with the same name, path
    /// and domain. The value does not matter.
    pub fn delete_cookie(&mut self, cookie: &Cookie) -> Result<(), InvalidCookie> {
        self.set_cookie(&Cookie {
            value: String::new(),
            max_age: Some(0),
            expires: None,
            ..cookie.clone()
        })
    }
}

impl Request {
    /// Returns the value of a cookie, without decoding.
    ///
    /// Names are case-sensitive. If the browser sends several cookies with the name, this returns the
    /// first one, which has the longest path. Double quotes around the value are removed. A value that
    /// is not UTF-8 counts as missing.
    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.cookies(name).next()
    }

    /// Returns the values of all cookies with the name, in the order of the browser.
    pub(crate) fn cookies<'a>(&'a self, name: &str) -> impl Iterator<Item = &'a str> {
        self.headers
            .get_all("cookie")
            .flat_map(|header| header.split(|byte| *byte == b';'))
            .filter_map(|pair| {
                let value = pair.trim_ascii().strip_prefix(name.as_bytes())?;
                let value = value.strip_prefix(b"=")?;
                let quoted = value
                    .strip_prefix(b"\"")
                    .and_then(|value| value.strip_suffix(b"\""));
                str::from_utf8(quoted.unwrap_or(value)).ok()
            })
    }
}

/// The error for a cookie that a browser would read differently, or that cannot be sent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvalidCookie {
    /// The name is empty or has a character that names cannot have.
    Name,
    /// The value has a character that values cannot have, such as a space or a semicolon.
    Value,
    /// The path does not start with `/`, or it has a character that is not visible ASCII, or a
    /// semicolon. The path of a `__Host-` cookie is not `/`.
    Path,
    /// The domain is empty, or it has a character that is not visible ASCII, or a semicolon. A
    /// `__Host-` cookie has a domain.
    Domain,
    /// The date is before the year 1601.
    Expires,
    /// The cookie needs `secure`.
    Secure,
}

impl fmt::Display for InvalidCookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Name => "invalid cookie name",
            Self::Value => "invalid cookie value",
            Self::Path => "invalid cookie path",
            Self::Domain => "invalid cookie domain",
            Self::Expires => "cookie date before 1601",
            Self::Secure => "cookie without the Secure attribute that it needs",
        })
    }
}

impl Error for InvalidCookie {}
