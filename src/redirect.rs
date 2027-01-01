use crate::{Method, Request, Response, Status};

/// Returns the request that a browser sends after a redirect, or `None` if the client does not follow it.
pub(crate) fn follow(request: &Request, response: &Response) -> Option<Request> {
    let becomes_get = match response.status {
        Status::MOVED_PERMANENTLY | Status::FOUND => request.method == Method::Post,
        Status::SEE_OTHER => request.method != Method::Head,
        Status::TEMPORARY_REDIRECT | Status::PERMANENT_REDIRECT => false,
        _ => return None,
    };
    // The handler has already read some of a body that arrives in pieces.
    if !becomes_get && request.stream.is_some() {
        return None;
    }
    let location = str::from_utf8(response.headers.get("location")?).ok()?;
    let target = resolve(request, location)?;
    let method = if becomes_get {
        Method::Get
    } else {
        request.method
    };
    let mut next = Request::new(method, target).ok()?;
    next.headers = request.headers.clone();
    next.remote = request.remote;
    if becomes_get {
        next.headers.retain(|name| !name.starts_with(b"content-"));
    } else {
        next.body = request.body.clone();
    }
    Some(next)
}

/// Returns the target of a `Location` on the host of the request, as the URL standard resolves it. It is
/// `None` for another host.
fn resolve(request: &Request, location: &str) -> Option<String> {
    let location = location.split('#').next().unwrap_or_default();
    let (path, query) = match location.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (location, None),
    };
    // Browsers take a `\` in the path of a URL for a `/`.
    let path = path.replace('\\', "/");
    let mut path = path.as_str();

    let mut default_port = ":443";
    if let Some((scheme, rest)) = path.split_once(':')
        && is_scheme(scheme)
    {
        if scheme.eq_ignore_ascii_case("http") {
            default_port = ":80";
        } else if !scheme.eq_ignore_ascii_case("https") {
            return None;
        }
        // Browsers also accept fewer slashes here, but no app should send that.
        path = rest.starts_with("//").then_some(rest)?;
    }
    if let Some(rest) = path.strip_prefix("//") {
        let (host, rest) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let own_host = str::from_utf8(request.headers.get("host")?).ok()?;
        let without_port = |host: &str| {
            let host = host.to_ascii_lowercase();
            host.strip_suffix(default_port)
                .map_or(host.clone(), str::to_owned)
        };
        if without_port(host) != without_port(own_host) {
            return None;
        }
        path = if rest.is_empty() { "/" } else { rest };
    }

    let mut target = if path.is_empty() {
        request.path().to_owned()
    } else if path.starts_with('/') {
        remove_dot_segments(path)
    } else {
        let folder = request.path().rfind('/')? + 1;
        remove_dot_segments(&format!("{}{path}", &request.path()[..folder]))
    };
    // Only a location without a path keeps the query.
    let own_query = request.query_string().filter(|_| path.is_empty());
    if let Some(query) = query.or(own_query) {
        target.push('?');
        target.push_str(query);
    }
    Some(target)
}

fn is_scheme(text: &str) -> bool {
    let is_allowed = |byte: u8| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte);
    text.starts_with(|first: char| first.is_ascii_alphabetic()) && text.bytes().all(is_allowed)
}

/// Resolves the segments `.` and `..` of a path that starts with `/`. They can be encoded.
fn remove_dot_segments(path: &str) -> String {
    let mut segments = Vec::new();
    let mut rest = path[1..].split('/').peekable();
    while let Some(segment) = rest.next() {
        match &*segment.to_ascii_lowercase().replace("%2e", ".") {
            "." => {}
            ".." => drop(segments.pop()),
            _ => {
                segments.push(segment);
                continue;
            }
        }
        // Such a segment at the end names a folder.
        if rest.peek().is_none() {
            segments.push("");
        }
    }
    format!("/{}", segments.join("/"))
}
