use crate::{InvalidPattern, Request, router::is_param_name};
use std::borrow::Cow;

/// A pattern for host names, such as `:tenant.example.com`.
///
/// Each label is text, `:name` for a parameter, or `*` for any label. An IPv6 address in brackets is
/// one text.
#[derive(Clone, Debug)]
pub(crate) struct Host {
    pub(crate) pattern: String,
}

impl Host {
    pub(crate) fn new(pattern: &str) -> Result<Self, InvalidPattern> {
        let is_valid = |label: &str| match label.strip_prefix(':') {
            Some(name) => is_param_name(name),
            None => label == "*" || is_label(label),
        };
        if !is_address(pattern) && !pattern.split('.').all(is_valid) {
            return Err(InvalidPattern::Host);
        }
        let host = Self {
            pattern: pattern.to_owned(),
        };
        for (name, index) in host.params() {
            if host.params().any(|(other, at)| other == name && at < index) {
                return Err(InvalidPattern::DuplicateParam);
            }
        }
        Ok(host)
    }

    /// Returns whether the pattern matches a name from [`host_name`].
    pub(crate) fn matches(&self, name: &str) -> bool {
        if is_address(&self.pattern) {
            return self.pattern.eq_ignore_ascii_case(name);
        }
        let is_match = |pattern: &str, label: &str| {
            if pattern == "*" || pattern.starts_with(':') {
                return is_label(label);
            }
            pattern.eq_ignore_ascii_case(label)
        };
        let mut labels = name.split('.');
        let mut patterns = self.pattern.split('.');
        patterns.all(|pattern| labels.next().is_some_and(|label| is_match(pattern, label)))
            && labels.next().is_none()
    }

    /// Returns the names of the parameters, and the positions of their labels.
    pub(crate) fn params(&self) -> impl Iterator<Item = (&str, usize)> {
        let labels = if is_address(&self.pattern) {
            ""
        } else {
            &self.pattern
        };
        let names = labels.split('.').enumerate();
        names.filter_map(|(index, label)| Some((label.strip_prefix(':')?, index)))
    }
}

/// Returns the host name that the client sent, without the port and without the `.` at the end of a
/// full name. It is `None` if the port is not a number. The client controls it.
pub(crate) fn host_name(request: &Request) -> Option<&str> {
    let value = str::from_utf8(request.headers.get("host")?).ok()?;
    // The colons in an IPv6 address are inside brackets.
    let end = value.rfind(']').map_or(0, |end| end + 1);
    let port = value[end..].find(':').map_or(value.len(), |at| end + at);
    let (name, port) = value.split_at(port);
    if !port.bytes().skip(1).all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(name.strip_suffix('.').unwrap_or(name))
}

/// Returns a label in small letters, because the case of a host name has no meaning.
pub(crate) fn label_at(name: &str, index: usize) -> Option<Cow<'_, str>> {
    let label = name.split('.').nth(index)?;
    if label.bytes().any(|byte| byte.is_ascii_uppercase()) {
        return Some(Cow::Owned(label.to_ascii_lowercase()));
    }
    Some(Cow::Borrowed(label))
}

fn is_label(label: &str) -> bool {
    let is_allowed = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_';
    !label.is_empty() && label.bytes().all(is_allowed)
}

fn is_address(host: &str) -> bool {
    let inner = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'));
    let is_allowed = |byte: u8| byte.is_ascii_hexdigit() || byte == b':' || byte == b'.';
    inner.is_some_and(|inner| !inner.is_empty() && inner.bytes().all(is_allowed))
}
