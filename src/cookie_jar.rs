use crate::{Cookie, HttpDate, SameSite};

/// The bytes of the name and the value together. Browsers ignore a larger cookie.
const MAX_BYTES: usize = 4096;

/// The cookies of a [`TestClient`](crate::TestClient), kept as section 5 of RFC 6265bis describes.
///
/// It differs from a browser in two cases: it ignores a cookie without a name, and does not limit the age
/// of a cookie to 400 days.
#[derive(Clone, Debug, Default)]
pub(crate) struct CookieJar {
    /// In the order in which they were first set.
    cookies: Vec<KeptCookie>,
}

#[derive(Clone, Debug)]
struct KeptCookie {
    name: String,
    value: String,
    /// The `Domain`, or the host that set the cookie, in lower case.
    domain: String,
    /// Whether the cookie had no `Domain`, so that only the host that set it gets it.
    is_host_only: bool,
    path: String,
    /// In seconds since 1970-01-01.
    expires_at: Option<i64>,
}

impl CookieJar {
    /// Reads a `Set-Cookie` header from the answer to a request. The host is in lower case and has no port.
    pub(crate) fn store(&mut self, header: &[u8], host: &str, path: &str, now: i64) {
        let Some(cookie) =
            parse(header).and_then(|cookie| KeptCookie::new(cookie, host, path, now))
        else {
            return;
        };
        // An expired cookie keeps no place for a new one.
        self.cookies.retain(|cookie| !cookie.is_expired(now));
        let old = self.cookies.iter().position(|old| old.is_same(&cookie));
        match old {
            // It keeps its place, as RFC 6265bis asks for.
            Some(at) => self.cookies[at] = cookie,
            None => self.cookies.push(cookie),
        }
    }

    /// Returns the `Cookie` header for a request. The cookies with the longest path come first.
    pub(crate) fn header(&self, host: &str, path: &str, now: i64) -> Option<String> {
        let cookies = self.cookies.iter();
        let mut cookies: Vec<_> = cookies
            .filter(|cookie| !cookie.is_expired(now) && cookie.belongs_to(host, path))
            .collect();
        cookies.sort_by_key(|cookie| std::cmp::Reverse(cookie.path.len()));
        let pairs = cookies
            .iter()
            .map(|cookie| format!("{}={}", cookie.name, cookie.value));
        let header = pairs.collect::<Vec<_>>().join("; ");
        (!header.is_empty()).then_some(header)
    }

    /// Returns the value of the oldest cookie with the name, for any host and path.
    pub(crate) fn get(&self, name: &str, now: i64) -> Option<&str> {
        let mut cookies = self.cookies.iter();
        let cookie = cookies.find(|cookie| cookie.name == name && !cookie.is_expired(now))?;
        Some(&cookie.value)
    }
}

impl KeptCookie {
    /// Returns `None` if a browser ignores the cookie.
    fn new(cookie: Cookie, host: &str, path: &str, now: i64) -> Option<Self> {
        if cookie.name.is_empty() || cookie.name.len() + cookie.value.len() > MAX_BYTES {
            return None;
        }
        cookie.check_attributes().ok()?;
        let expires_at = match cookie.max_age {
            Some(max_age) => Some(now.saturating_add_unsigned(max_age)),
            None => cookie.expires.map(HttpDate::unix_seconds),
        };
        let is_host_only = cookie.domain.is_none();
        let domain = cookie.domain.unwrap_or_else(|| host.to_owned());
        if !is_in_domain(host, &domain) {
            return None;
        }
        Some(Self {
            name: cookie.name,
            value: cookie.value,
            domain,
            is_host_only,
            path: cookie.path.unwrap_or_else(|| folder_of(path).to_owned()),
            expires_at,
        })
    }

    fn is_same(&self, other: &Self) -> bool {
        self.name == other.name
            && self.domain == other.domain
            && self.is_host_only == other.is_host_only
            && self.path == other.path
    }

    fn is_expired(&self, now: i64) -> bool {
        self.expires_at.is_some_and(|time| time <= now)
    }

    fn belongs_to(&self, host: &str, path: &str) -> bool {
        let is_host = if self.is_host_only {
            host == self.domain
        } else {
            is_in_domain(host, &self.domain)
        };
        let rest = path.strip_prefix(&self.path);
        is_host
            && rest.is_some_and(|rest| {
                rest.is_empty() || rest.starts_with('/') || self.path.ends_with('/')
            })
    }
}

/// Reads a `Set-Cookie` header. Of several attributes with the same name, the last one counts, but an
/// invalid `Max-Age` or `Expires` is ignored. A header that is not UTF-8 or has no `=` gives no cookie.
fn parse(header: &[u8]) -> Option<Cookie> {
    let mut parts = str::from_utf8(header).ok()?.split(';');
    let (name, value) = parts.next()?.split_once('=')?;
    let mut cookie = Cookie::new(trim_text(name), trim_text(value));
    cookie.path = None;
    for attribute in parts {
        let (name, value) = attribute.split_once('=').unwrap_or((attribute, ""));
        let value = trim_text(value);
        match &*trim_text(name).to_ascii_lowercase() {
            "path" => cookie.path = value.starts_with('/').then(|| value.to_owned()),
            "domain" => {
                let domain = value.strip_prefix('.').unwrap_or(value);
                cookie.domain = (!domain.is_empty()).then(|| domain.to_ascii_lowercase());
            }
            "max-age" => cookie.max_age = parse_max_age(value).or(cookie.max_age),
            "expires" => cookie.expires = HttpDate::parse_cookie(value).or(cookie.expires),
            "secure" => cookie.secure = true,
            "samesite" => {
                let is_none = value.eq_ignore_ascii_case("none");
                cookie.same_site = is_none.then_some(SameSite::None);
            }
            "partitioned" => cookie.partitioned = true,
            _ => {}
        }
    }
    Some(cookie)
}

fn trim_text(text: &str) -> &str {
    text.trim_matches([' ', '\t'])
}

/// A negative number deletes the cookie, like 0.
fn parse_max_age(text: &str) -> Option<u64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if digits.len() < text.len() {
        return Some(0);
    }
    // Only a number that is too large is an error here.
    Some(digits.parse().unwrap_or(u64::MAX))
}

/// Returns whether the host is the domain or one of its subdomains. An IP address has none.
fn is_in_domain(host: &str, domain: &str) -> bool {
    let Some(rest) = host.strip_suffix(domain) else {
        return false;
    };
    let last_label = host.rsplit('.').next().unwrap_or_default();
    let is_address = last_label.bytes().all(|byte| byte.is_ascii_digit());
    rest.is_empty() || (rest.ends_with('.') && !is_address)
}

/// Returns the path of a cookie without one: the path of the request up to its last `/`.
fn folder_of(path: &str) -> &str {
    match path.rfind('/') {
        None | Some(0) => "/",
        Some(end) => &path[..end],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `blood/test_client_tests.blood` has the same test.
    #[test]
    fn a_cookie_after_an_expired_one_is_new() {
        let mut jar = CookieJar::default();
        jar.store(b"a=1; Max-Age=10", "localhost", "/", 0);
        jar.store(b"b=2", "localhost", "/", 0);
        jar.store(b"a=3", "localhost", "/", 9);
        assert_eq!(jar.header("localhost", "/", 9).as_deref(), Some("a=3; b=2"));
        jar.store(b"a=4; Max-Age=1", "localhost", "/", 9);
        jar.store(b"a=5", "localhost", "/", 10);
        assert_eq!(
            jar.header("localhost", "/", 10).as_deref(),
            Some("b=2; a=5")
        );
    }
}
