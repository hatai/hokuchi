use crate::{
    Headers, HttpDate, Method, Request, Response, Status,
    headers::{is_name, is_value},
};
use std::{error::Error, fmt, mem, ops::Range};

/// How many empty lines can come before a request. Some old clients send one after a body. Without a
/// limit, a client could keep a connection busy without a request.
const MAX_EMPTY_LINES: usize = 16;

/// Turns the bytes of an HTTP/1.1 connection into requests, without I/O.
///
/// It accepts HTTP/1.0 too. It refuses every message that RFC 9112 calls ambiguous, because a proxy
/// in front could read such a message differently (request smuggling).
///
/// ```
/// use hokuchi::{Limits, RequestParser};
///
/// let mut parser = RequestParser::new(Limits::default());
/// parser.push(b"GET / HTTP/1.1\r\nHost: exam");
/// assert_eq!(parser.parse()?, None);
///
/// parser.push(b"ple.com\r\n\r\n");
/// let message = parser.parse()?.expect("a whole request");
/// assert_eq!(message.request.path(), "/");
/// assert!(message.keep_alive);
/// # Ok::<(), hokuchi::InvalidMessage>(())
/// ```
#[derive(Debug)]
pub struct RequestParser {
    limits: Limits,
    buffer: Vec<u8>,
    /// The first byte of the buffer that is not parsed yet.
    start: usize,
    /// The first byte of the buffer that may still be a line break.
    scanned: usize,
    state: State,
    /// The message whose body is not complete yet.
    message: Message,
    version: Version,
    /// The host in a target that is a full URL.
    authority: Option<String>,
    /// The bytes of the header lines, trailer lines and chunk extensions of this message.
    header_bytes: usize,
    /// The number of empty lines before this message.
    empty_lines: usize,
    expects_continue: bool,
    /// Whether the body of the current request goes out in pieces.
    is_streaming: bool,
}

/// The largest message that a [`RequestParser`] accepts, in bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Limits {
    /// The request line. The default is 8 KiB.
    pub request_line: usize,
    /// All header lines together. The default is 32 KiB.
    pub headers: usize,
    /// The body. The default is 2 MiB.
    pub body: usize,
}

/// A request from a connection.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Message {
    /// The request with its whole body.
    pub request: Request,
    /// Whether the client allows another request on the connection.
    pub keep_alive: bool,
    /// How to send a body of unknown length to the client.
    pub(crate) framing: Framing,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum State {
    RequestLine,
    Headers,
    /// The number of bytes that the body still needs.
    Body(usize),
    ChunkSize,
    /// The number of bytes that the chunk still needs.
    Chunk(usize),
    ChunkEnd,
    Trailers,
    /// The last message ends the connection, so the bytes behind it have no meaning.
    Closed,
    Failed(InvalidMessage),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Version {
    Http10,
    Http11,
}

impl RequestParser {
    /// Creates a parser for a new connection.
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            buffer: Vec::new(),
            start: 0,
            scanned: 0,
            state: State::RequestLine,
            message: Message::empty(),
            version: Version::Http11,
            authority: None,
            header_bytes: 0,
            empty_lines: 0,
            expects_continue: false,
            is_streaming: false,
        }
    }

    /// Adds bytes from the connection. Call [`parse`](Self::parse) afterwards.
    ///
    /// It ignores bytes after an error and after a message that closes the connection.
    pub fn push(&mut self, bytes: &[u8]) {
        if matches!(self.state, State::Closed | State::Failed(_)) {
            return;
        }
        self.buffer.drain(..self.start);
        self.scanned -= self.start;
        self.start = 0;
        self.buffer.extend_from_slice(bytes);
    }

    /// Returns the next request, or `None` if it needs more bytes.
    ///
    /// Call it until it returns `None`, because a client can send several requests at once. After an
    /// error, the rest of the connection has no meaning, and every call returns the error again.
    pub fn parse(&mut self) -> Result<Option<Message>, InvalidMessage> {
        self.parse_or_stream(|_| false)
    }

    /// Does the same as [`parse`](Self::parse), but returns a request for which `streams` is true before its
    /// body. Then [`is_streaming`](Self::is_streaming) is true, and [`next_piece`](Self::next_piece) returns the
    /// body. It has no limit.
    pub(crate) fn parse_or_stream(
        &mut self,
        streams: impl Fn(&Request) -> bool,
    ) -> Result<Option<Message>, InvalidMessage> {
        let result = self.advance(streams);
        if let Err(error) = result {
            self.state = State::Failed(error);
        }
        result
    }

    /// Returns whether a request has been returned before the end of its body.
    pub(crate) fn is_streaming(&self) -> bool {
        self.is_streaming
    }

    /// Returns the bytes of the body that have arrived. They are the last ones if `is_streaming` is false
    /// afterwards.
    pub(crate) fn next_piece(&mut self) -> Result<Vec<u8>, InvalidMessage> {
        let end = self.parse()?;
        Ok(end.map_or_else(
            || mem::take(&mut self.message.request.body),
            |message| message.request.body,
        ))
    }

    /// Returns whether no request has started, so that the connection can close without an error.
    pub fn is_idle(&self) -> bool {
        self.state == State::Closed
            || self.state == State::RequestLine && self.start == self.buffer.len()
    }

    /// Returns how many bytes wait for the next call of [`parse`](Self::parse).
    pub(crate) fn unread(&self) -> usize {
        self.buffer[self.start..].len()
    }

    /// Returns whether the headers of the next request are not complete yet.
    pub(crate) fn is_before_body(&self) -> bool {
        matches!(self.state, State::RequestLine | State::Headers)
    }

    /// Returns `true` once for a request whose client waits for the status 100 before it sends the
    /// body. Call it when [`parse`](Self::parse) returns `None`.
    pub fn take_continue(&mut self) -> bool {
        mem::take(&mut self.expects_continue)
    }

    fn advance(
        &mut self,
        streams: impl Fn(&Request) -> bool,
    ) -> Result<Option<Message>, InvalidMessage> {
        loop {
            match self.state {
                State::RequestLine => {
                    let limit = self.limits.request_line;
                    let Some(line) = self.line(limit, InvalidMessage::RequestLineTooLong)? else {
                        return Ok(None);
                    };
                    if line.is_empty() {
                        self.empty_lines += 1;
                        if self.empty_lines > MAX_EMPTY_LINES {
                            return Err(InvalidMessage::Syntax);
                        }
                    } else {
                        self.empty_lines = 0;
                        self.read_request_line(line)?;
                        self.state = State::Headers;
                    }
                }
                State::Headers => {
                    let Some(line) = self.header_line()? else {
                        return Ok(None);
                    };
                    if line.is_empty() {
                        self.state = self.start_body()?;
                        if self.state != State::Body(0) && streams(&self.message.request) {
                            self.is_streaming = true;
                            return Ok(Some(self.message_without_body()));
                        }
                        if matches!(self.state, State::Body(length) if length > self.limits.body) {
                            return Err(InvalidMessage::BodyTooLarge);
                        }
                    } else {
                        let (name, value) = split_field(&self.buffer[line])?;
                        let headers = &mut self.message.request.headers;
                        headers
                            .append_bytes(name, value)
                            .map_err(|_| InvalidMessage::Syntax)?;
                    }
                }
                State::Body(missing) => {
                    let missing = self.read_body(missing);
                    self.state = State::Body(missing);
                    return Ok((missing == 0).then(|| self.finish()));
                }
                State::ChunkSize => {
                    let limit = self.limits.headers - self.header_bytes;
                    let Some(line) = self.line(limit, InvalidMessage::HeadersTooLarge)? else {
                        return Ok(None);
                    };
                    let (size, extension) = split_chunk_size(&self.buffer[line])?;
                    self.header_bytes += extension;
                    if !self.is_streaming
                        && size > self.limits.body - self.message.request.body.len()
                    {
                        return Err(InvalidMessage::BodyTooLarge);
                    }
                    self.state = match size {
                        0 => State::Trailers,
                        size => State::Chunk(size),
                    };
                }
                State::Chunk(missing) => {
                    let missing = self.read_body(missing);
                    if missing > 0 {
                        self.state = State::Chunk(missing);
                        return Ok(None);
                    }
                    self.state = State::ChunkEnd;
                }
                State::ChunkEnd => {
                    // Only an empty line fits the limit.
                    if self.line(0, InvalidMessage::Syntax)?.is_none() {
                        return Ok(None);
                    }
                    self.state = State::ChunkSize;
                }
                State::Trailers => {
                    let Some(line) = self.header_line()? else {
                        return Ok(None);
                    };
                    if line.is_empty() {
                        return Ok(Some(self.finish_chunks()));
                    }
                    let (name, value) = split_field(&self.buffer[line])?;
                    let checked = Headers::new().append_bytes(name, value);
                    checked.map_err(|_| InvalidMessage::Syntax)?;
                }
                State::Closed => return Ok(None),
                State::Failed(error) => return Err(error),
            }
        }
    }

    /// Takes a line of at most `limit` bytes, and returns where it is, without its line break.
    ///
    /// A line break without a carriage return is refused, because not every server accepts it.
    fn line(
        &mut self,
        limit: usize,
        too_long: InvalidMessage,
    ) -> Result<Option<Range<usize>>, InvalidMessage> {
        let found = self.buffer[self.scanned..]
            .iter()
            .position(|byte| *byte == b'\n');
        let end = found.map(|at| self.scanned + at);
        self.scanned = end.unwrap_or(self.buffer.len());
        // The two bytes of the line break do not count.
        if self.scanned - self.start > limit.saturating_add(1) {
            return Err(too_long);
        }
        let Some(end) = end else {
            return Ok(None);
        };
        if !self.buffer[self.start..end].ends_with(b"\r") {
            return Err(InvalidMessage::Syntax);
        }
        let line = self.start..end - 1;
        self.start = end + 1;
        self.scanned = self.start;
        Ok(Some(line))
    }

    fn header_line(&mut self) -> Result<Option<Range<usize>>, InvalidMessage> {
        let limit = self.limits.headers - self.header_bytes;
        let line = self.line(limit, InvalidMessage::HeadersTooLarge)?;
        self.header_bytes += line.as_ref().map_or(0, Range::len);
        Ok(line)
    }

    fn read_request_line(&mut self, line: Range<usize>) -> Result<(), InvalidMessage> {
        let mut parts = self.buffer[line].split(|byte| *byte == b' ');
        let (Some(method), Some(target), Some(version), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(InvalidMessage::Syntax);
        };
        self.version = match version {
            b"HTTP/1.0" => Version::Http10,
            [b'H', b'T', b'T', b'P', b'/', b'1', b'.', b'0'..=b'9'] => Version::Http11,
            [b'H', b'T', b'T', b'P', b'/', b'0'..=b'9', b'.', b'0'..=b'9'] => {
                return Err(InvalidMessage::Version);
            }
            _ => return Err(InvalidMessage::Syntax),
        };
        let method = parse_method(method)?;
        let (authority, target) = split_target(target)?;
        self.authority = authority;
        self.message.request = Request::new(method, target).map_err(|_| InvalidMessage::Syntax)?;
        Ok(())
    }

    /// Checks the headers and returns how to read the body.
    fn start_body(&mut self) -> Result<State, InvalidMessage> {
        let headers = &mut self.message.request.headers;
        let mut hosts = headers.get_all("host");
        let host = hosts.next();
        if hosts.next().is_some()
            || host.is_none() && self.version == Version::Http11
            || host.is_some_and(|host| !host.is_empty() && !is_authority(host))
        {
            return Err(InvalidMessage::Syntax);
        }
        drop(hosts);
        if let Some(authority) = self.authority.take() {
            let set = headers.set("host", authority);
            set.map_err(|_| InvalidMessage::Syntax)?;
        }

        self.message.framing = match self.version {
            Version::Http10 => {
                // It has no upgrades, so a server has to ignore this (RFC 9110, section 7.8).
                headers.remove("upgrade");
                Framing::Close
            }
            Version::Http11 => Framing::Chunks,
        };
        self.message.keep_alive =
            self.version == Version::Http11 && !has_token(headers, "connection", "close");
        let state = body_state(headers, self.version)?;
        self.expects_continue =
            self.version == Version::Http11 && has_token(headers, "expect", "100-continue");
        Ok(state)
    }

    /// Moves at most `missing` bytes into the body, and returns how many are still missing.
    fn read_body(&mut self, missing: usize) -> usize {
        let count = missing.min(self.buffer.len() - self.start);
        let end = self.start + count;
        let bytes = &self.buffer[self.start..end];
        self.message.request.body.extend_from_slice(bytes);
        self.start = end;
        self.scanned = end;
        missing - count
    }

    /// Describes the body as if it had arrived without chunks (RFC 9112, section 7.1.3).
    fn finish_chunks(&mut self) -> Message {
        let mut message = self.finish();
        let length = message.request.body.len().to_string();
        let headers = &mut message.request.headers;
        headers.remove("transfer-encoding");
        headers.push(b"content-length".iter().copied(), length.as_bytes());
        message
    }

    /// Returns the request, and keeps what the end of the body needs.
    fn message_without_body(&mut self) -> Message {
        let mut message = Message {
            keep_alive: self.message.keep_alive,
            ..Message::empty()
        };
        mem::swap(&mut message, &mut self.message);
        // The app gets the body without chunks.
        message.request.headers.remove("transfer-encoding");
        message
    }

    fn finish(&mut self) -> Message {
        self.state = match self.message.keep_alive {
            true => State::RequestLine,
            false => State::Closed,
        };
        self.header_bytes = 0;
        self.expects_continue = false;
        self.is_streaming = false;
        mem::replace(&mut self.message, Message::empty())
    }
}

impl Message {
    fn empty() -> Self {
        Self {
            request: Request::new(Method::Get, "/").expect("a valid target"),
            keep_alive: false,
            framing: Framing::Close,
        }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            request_line: 8 * 1024,
            headers: 32 * 1024,
            body: 2 * 1024 * 1024,
        }
    }
}

/// Refuses `CONNECT`, because it asks for a tunnel, and what follows it is not HTTP.
fn parse_method(name: &[u8]) -> Result<Method, InvalidMessage> {
    if !is_name(name) {
        return Err(InvalidMessage::Syntax);
    }
    let name = str::from_utf8(name).map_err(|_| InvalidMessage::Syntax)?;
    match name.parse() {
        Ok(Method::Connect) | Err(_) => Err(InvalidMessage::Method),
        Ok(method) => Ok(method),
    }
}

/// Splits a full URL into its host, and its path and query (RFC 9112, section 3.2.2).
fn split_target(target: &[u8]) -> Result<(Option<String>, String), InvalidMessage> {
    let target = str::from_utf8(target).map_err(|_| InvalidMessage::Syntax)?;
    if target.starts_with(['/', '*']) {
        return Ok((None, target.to_owned()));
    }
    let (scheme, rest) = target.split_once("://").ok_or(InvalidMessage::Syntax)?;
    let is_http = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
    let (authority, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
    if !is_http || !is_authority(authority.as_bytes()) {
        return Err(InvalidMessage::Syntax);
    }
    let slash = if path.starts_with('/') { "" } else { "/" };
    Ok((Some(authority.to_owned()), format!("{slash}{path}")))
}

/// Splits a header line. A line that starts with a space continued the previous one in the past, and
/// must be refused now, like a space before the colon. `Headers::append` refuses both in the name.
fn split_field(line: &[u8]) -> Result<(&[u8], &[u8]), InvalidMessage> {
    let colon = line.iter().position(|byte| *byte == b':');
    let colon = colon.ok_or(InvalidMessage::Syntax)?;
    Ok((&line[..colon], &line[colon + 1..]))
}

/// Returns the size of a chunk, and the length of the extension behind it, which has no meaning.
fn split_chunk_size(line: &[u8]) -> Result<(usize, usize), InvalidMessage> {
    let digits = line
        .iter()
        .position(|byte| *byte == b';')
        .unwrap_or(line.len());
    let (digits, extension) = line.split_at(digits);
    if digits.is_empty() || digits.len() > 16 || !is_value(extension) {
        return Err(InvalidMessage::Syntax);
    }
    let mut size = 0u64;
    for digit in digits {
        let digit = char::from(*digit)
            .to_digit(16)
            .ok_or(InvalidMessage::Syntax)?;
        size = size * 16 + u64::from(digit);
    }
    Ok((usize::try_from(size).unwrap_or(usize::MAX), extension.len()))
}

/// Finds out how the body is sent (RFC 9112, section 6.3).
fn body_state(headers: &Headers, version: Version) -> Result<State, InvalidMessage> {
    let length_digits = content_length(headers)?;
    if headers.get("transfer-encoding").is_some() {
        if length_digits.is_some() || version == Version::Http10 {
            return Err(InvalidMessage::Syntax);
        }
        let codings: Vec<_> = tokens(headers, "transfer-encoding").collect();
        let mut codings = codings.into_iter().rev();
        let last = codings.next().unwrap_or_default();
        let is_chunked = |coding: &[u8]| coding.eq_ignore_ascii_case(b"chunked");
        let mut others = codings.peekable();
        let has_others = others.peek().is_some();
        if !is_chunked(last) || others.any(is_chunked) {
            return Err(InvalidMessage::Syntax);
        }
        if has_others {
            return Err(InvalidMessage::Coding);
        }
        return Ok(State::ChunkSize);
    }

    Ok(State::Body(parse_length(length_digits.unwrap_or_default())))
}

/// Reads the digits of `content-length`. A number that is too large for `usize` becomes the largest one.
fn parse_length(digits: &[u8]) -> usize {
    digits.iter().fold(0, |length: usize, digit| {
        let digit = usize::from(digit - b'0');
        length.saturating_mul(10).saturating_add(digit)
    })
}

/// Returns the digits of the header `content-length`. More than one value, or a value that is not a
/// number, is an error.
fn content_length(headers: &Headers) -> Result<Option<&[u8]>, InvalidMessage> {
    let mut lengths = headers.get_all("content-length");
    let length = lengths.next();
    let is_number = |digits: &[u8]| !digits.is_empty() && digits.iter().all(u8::is_ascii_digit);
    if lengths.next().is_some() || length.is_some_and(|digits| !is_number(digits)) {
        return Err(InvalidMessage::Syntax);
    }
    Ok(length)
}

/// Returns the elements of a header that is a list, without the empty ones.
pub(crate) fn tokens<'a>(headers: &'a Headers, name: &str) -> impl Iterator<Item = &'a [u8]> {
    let values = headers.get_all(name);
    let elements = values.flat_map(|value| value.split(|byte| *byte == b','));
    let elements = elements.map(<[u8]>::trim_ascii);
    elements.filter(|element| !element.is_empty())
}

pub(crate) fn has_token(headers: &Headers, name: &str, token: &str) -> bool {
    tokens(headers, name).any(|element| element.eq_ignore_ascii_case(token.as_bytes()))
}

/// Returns whether the bytes are a host and an optional port (RFC 3986, section 3.2). A user name is
/// refused, because HTTP does not allow one in a URL.
pub(crate) fn is_authority(authority: &[u8]) -> bool {
    let end = match authority {
        // An IPv6 address has colons itself.
        [b'[', ..] => authority
            .iter()
            .position(|byte| *byte == b']')
            .map(|at| at + 1),
        _ => authority.iter().position(|byte| *byte == b':'),
    };
    let (host, port) = authority.split_at(end.unwrap_or(authority.len()));
    let is_host = match host {
        [b'[', address @ .., b']'] => !address.is_empty() && address.iter().all(is_address_byte),
        _ => !host.is_empty() && host.iter().all(is_host_byte),
    };
    is_host && matches!(port, [] | [b':', ..]) && port.iter().skip(1).all(u8::is_ascii_digit)
}

fn is_address_byte(byte: &u8) -> bool {
    byte.is_ascii_hexdigit() || matches!(byte, b':' | b'.')
}

fn is_host_byte(byte: &u8) -> bool {
    matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'%')
        || matches!(byte, b'!' | b'$' | b'&'..=b',' | b';' | b'=')
}

/// The error for bytes that are not an acceptable request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum InvalidMessage {
    /// The message breaks a rule of HTTP/1.1, or has more than one meaning.
    Syntax,
    /// The version is not HTTP/1.
    Version,
    /// The method has more than 23 characters, or it is `CONNECT`, which hokuchi does not support.
    Method,
    /// The body has a transfer coding other than `chunked`.
    Coding,
    /// The request line is longer than its limit.
    RequestLineTooLong,
    /// The headers are longer than their limit.
    HeadersTooLarge,
    /// The body is longer than its limit.
    BodyTooLarge,
}

impl InvalidMessage {
    /// Returns the status of the response that a server sends before it closes the connection.
    pub const fn status(self) -> Status {
        match self {
            Self::Syntax => Status::BAD_REQUEST,
            Self::Version => Status::HTTP_VERSION_NOT_SUPPORTED,
            Self::Method | Self::Coding => Status::NOT_IMPLEMENTED,
            Self::RequestLineTooLong => Status::URI_TOO_LONG,
            Self::HeadersTooLarge => Status::REQUEST_HEADER_FIELDS_TOO_LARGE,
            Self::BodyTooLarge => Status::CONTENT_TOO_LARGE,
        }
    }
}

impl fmt::Display for InvalidMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Syntax => "invalid or ambiguous HTTP message",
            Self::Version => "unsupported HTTP version",
            Self::Method => "unsupported HTTP method",
            Self::Coding => "unsupported transfer coding",
            Self::RequestLineTooLong => "the request line is too long",
            Self::HeadersTooLarge => "the headers are too large",
            Self::BodyTooLarge => "the body is too large",
        })
    }
}

impl Error for InvalidMessage {}

impl Response {
    /// Adds the bytes of the response to `out`, and returns whether the connection stays open.
    ///
    /// `method` is the method of the request, because the response to `HEAD` has no body. The headers
    /// `content-length`, `transfer-encoding` and `connection` are written so that they fit the message.
    /// A `connection: close` in the response closes the connection, like a status below 200, because the
    /// client would take the next response for the final one.
    ///
    /// `date` is the value for the header `date`, unless the response has one. RFC 9110, section 6.6.1,
    /// asks every server with a clock to send it.
    ///
    /// If the response has a [`stream`](Self::stream), this writes only the headers. A server sends the
    /// body after them.
    pub fn encode(
        &self,
        method: Method,
        keep_alive: bool,
        date: Option<HttpDate>,
        out: &mut Vec<u8>,
    ) -> bool {
        self.encode_start(method, keep_alive, Framing::Chunks, date, out)
            .keep_alive
    }

    /// Does the same as [`encode`](Self::encode), and tells how to send the rest of the body.
    /// `framing` is for a body of unknown length. If it is `Close`, `keep_alive` must be `false`.
    pub(crate) fn encode_start(
        &self,
        method: Method,
        keep_alive: bool,
        framing: Framing,
        date: Option<HttpDate>,
        out: &mut Vec<u8>,
    ) -> Encoded {
        let is_final = self.status.code() >= 200;
        let can_have_length = is_final && self.status != Status::NO_CONTENT;
        let has_body = self.status.allows_body() && method != Method::Head;
        let is_streamed = has_body && self.stream.is_some();
        let given_length = (is_streamed || !has_body)
            .then(|| content_length(&self.headers).ok().flatten())
            .flatten();
        let rest = is_streamed
            .then(|| given_length.map_or(framing, |length| Framing::Length(parse_length(length))));
        let keep_alive = keep_alive && is_final && !has_token(&self.headers, "connection", "close");

        out.extend_from_slice(b"HTTP/1.1 ");
        out.extend_from_slice(self.status.code().to_string().as_bytes());
        out.push(b' ');
        out.extend_from_slice(self.status.reason().as_bytes());
        out.extend_from_slice(b"\r\n");
        let mut has_upgrade = false;
        for (name, value) in self.headers.iter() {
            match name {
                "connection" => has_upgrade = has_token(&self.headers, "connection", "upgrade"),
                "content-length" | "transfer-encoding" => {}
                _ => write_header(out, name, value),
            }
        }
        // Without this, clients ignore the header `upgrade` (RFC 9110, section 7.8).
        if has_upgrade && self.headers.get("upgrade").is_some() {
            write_header(out, "connection", b"upgrade");
        }
        if let Some(date) = date
            && self.headers.get("date").is_none()
        {
            write_header(out, "date", &date.to_bytes());
        }
        if has_body && rest.is_none() {
            let length = self.body.len().to_string();
            write_header(out, "content-length", length.as_bytes());
        } else if can_have_length && let Some(length) = given_length {
            // The length says how long the body of `GET` or the stream would be.
            write_header(out, "content-length", length);
        } else if rest == Some(Framing::Chunks) {
            write_header(out, "transfer-encoding", b"chunked");
        }
        // After the status 101, the connection goes on with another protocol.
        if !keep_alive && self.status != Status::SWITCHING_PROTOCOLS {
            write_header(out, "connection", b"close");
        }
        out.extend_from_slice(b"\r\n");
        if has_body && rest.is_none() {
            out.extend_from_slice(&self.body);
        }
        Encoded { keep_alive, rest }
    }
}

pub(crate) struct Encoded {
    pub keep_alive: bool,
    /// How to send the body, including its start, if the response has a stream.
    pub rest: Option<Framing>,
}

/// How the client finds the end of a streamed body.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Framing {
    Chunks,
    /// The handler has set `content-length`. This is the number of bytes that are still missing.
    Length(usize),
    /// The end of the connection is the end of the body, because HTTP/1.0 has no chunks.
    Close,
}

impl Framing {
    /// Adds a piece of the body. It returns `false` if the body is longer than its header says. The client
    /// would take the bytes after that for the next response.
    pub fn write(&mut self, piece: &[u8], out: &mut Vec<u8>) -> bool {
        match self {
            // An empty chunk would be the end.
            Self::Chunks if piece.is_empty() => {}
            Self::Chunks => {
                out.extend_from_slice(format!("{:x}\r\n", piece.len()).as_bytes());
                out.extend_from_slice(piece);
                out.extend_from_slice(b"\r\n");
            }
            Self::Length(missing) => {
                let Some(rest) = missing.checked_sub(piece.len()) else {
                    return false;
                };
                *missing = rest;
                out.extend_from_slice(piece);
            }
            Self::Close => out.extend_from_slice(piece),
        }
        true
    }

    /// Adds the end of the body. It returns `false` if the body is shorter than its header says.
    pub fn finish(self, out: &mut Vec<u8>) -> bool {
        if self == Self::Chunks {
            out.extend_from_slice(b"0\r\n\r\n");
        }
        !matches!(self, Self::Length(1..))
    }
}

fn write_header(out: &mut Vec<u8>, name: &str, value: &[u8]) {
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(b": ");
    out.extend_from_slice(value);
    out.extend_from_slice(b"\r\n");
}
