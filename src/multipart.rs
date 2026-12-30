use crate::{
    BodyStream, Context, Headers, Status,
    headers::{is_name, trim},
};
use std::{error::Error, fmt, mem};

/// The most bytes that the headers of one part can have.
const MAX_PART_HEADERS: usize = 8 * 1024;

/// Reads a form with files, which has the type `multipart/form-data` (RFC 7578).
///
/// [`Context::multipart`] creates it for the body of a request. [`next_part`](Self::next_part) then goes from
/// one part to the next one, and [`read`](Self::read) returns the content of a part in pieces. For a path of
/// [`App::stream_requests`](crate::App::stream_requests), a large file therefore never fills the memory.
///
/// For a form from another source, use [`new`](Self::new), [`push`](Self::push),
/// [`next_event`](Self::next_event) and [`finish`](Self::finish), which do no I/O.
///
/// ```
/// use hokuchi::{App, MultipartLimits};
///
/// let mut app = App::new();
/// app.stream_requests("/photos");
/// app.post("/photos", async |mut c| {
///     let mut form = c.multipart(MultipartLimits::default())?;
///     let mut sizes = String::new();
///     while let Some(part) = form.next_part().await? {
///         let mut size = 0;
///         while let Some(piece) = form.read().await? {
///             size += piece.len();
///         }
///         sizes += &format!("{}: {size} bytes\n", part.name);
///     }
///     c.text(sizes)
/// });
/// ```
#[derive(Debug)]
pub struct Multipart {
    limits: MultipartLimits,
    /// The line break and the two hyphens before the boundary belong to it.
    delimiter: Vec<u8>,
    buffer: Vec<u8>,
    /// Where the unread part of the buffer starts.
    start: usize,
    state: State,
    /// The headers of the part that begins.
    headers: Headers,
    header_bytes: usize,
    count: usize,
    /// The size of the content of the current part so far.
    size: usize,
    total: usize,
    /// Where the rest of the form comes from.
    body: Option<BodyStream>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum State {
    /// Before the first boundary. This text has no meaning.
    Preamble,
    /// Behind a boundary, where the line or the form ends.
    Boundary,
    Headers,
    Content,
    /// Behind the last boundary. This text has no meaning either.
    Epilogue,
    Failed(InvalidMultipart),
}

/// The most that a [`Multipart`] form can have.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct MultipartLimits {
    /// The number of parts. The default is 1000.
    pub count: usize,
    /// The bytes in the content of one part. The default is 10 MiB.
    pub size: usize,
    /// The bytes of the whole form, with its headers and boundaries. The default is 50 MiB.
    ///
    /// Without [`App::stream_requests`](crate::App::stream_requests), the limit of the server for a body also
    /// applies.
    pub total: usize,
}

impl Default for MultipartLimits {
    fn default() -> Self {
        Self {
            count: 1000,
            size: 10 * 1024 * 1024,
            total: 50 * 1024 * 1024,
        }
    }
}

/// The start of a part of a [`Multipart`] form.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Part {
    /// The name of the field.
    pub name: String,
    /// The name of the file, or `None` for a field without one. It is empty if the user has chosen no file.
    ///
    /// **Never use it as a path.** The client chooses it, so it can be `../../etc/passwd`, an absolute path, or
    /// the name of a file that you already have. Choose a name yourself, and use this one only as a text.
    pub file_name: Option<String>,
    /// All headers of the part. The client also chooses the `content-type`, so it proves nothing about the
    /// content.
    pub headers: Headers,
}

/// What [`Multipart::next_event`] finds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MultipartEvent {
    /// A part starts.
    Part(Part),
    /// The next piece of its content. It is never empty.
    Content(Vec<u8>),
    /// The part is complete.
    End,
}

impl Multipart {
    /// Creates a reader for a form with this value of the header `content-type`.
    pub fn new(
        content_type: impl AsRef<[u8]>,
        limits: MultipartLimits,
    ) -> Result<Self, InvalidMultipart> {
        let (media_type, params) = split_value(content_type.as_ref());
        if !media_type.eq_ignore_ascii_case(b"multipart/form-data") {
            return Err(InvalidMultipart::ContentType);
        }
        let boundary = param(&read_params(params)?, "boundary")?;
        let boundary = boundary.filter(|boundary| matches!(boundary.len(), 1..=70));
        let boundary = boundary.ok_or(InvalidMultipart::Syntax)?;
        Ok(Self {
            limits,
            delimiter: [b"\r\n--", &*boundary].concat(),
            // The first boundary has no line break before it.
            buffer: b"\r\n".to_vec(),
            start: 0,
            state: State::Preamble,
            headers: Headers::new(),
            header_bytes: 0,
            count: 0,
            size: 0,
            total: 0,
            body: None,
        })
    }

    /// Adds bytes of the form.
    pub fn push(&mut self, bytes: &[u8]) {
        self.buffer.drain(..mem::take(&mut self.start));
        self.buffer.extend_from_slice(bytes);
    }

    /// Returns the next event, or `None` if it needs more bytes.
    ///
    /// Call it until it returns `None`. After an error, every call fails with the error again.
    pub fn next_event(&mut self) -> Result<Option<MultipartEvent>, InvalidMultipart> {
        let result = self.advance();
        if let Err(error) = result {
            self.state = State::Failed(error);
        }
        result
    }

    /// Fails if the last boundary is missing. Call it after the last bytes.
    pub fn finish(&self) -> Result<(), InvalidMultipart> {
        match self.state {
            State::Epilogue => Ok(()),
            State::Failed(error) => Err(error),
            _ => Err(InvalidMultipart::Incomplete),
        }
    }

    /// Goes to the next part. It skips what you have not read of the last one, and returns `None` after the
    /// last part.
    ///
    /// The error for a form that is too large has the status 413, and other errors in a form have the
    /// status 400.
    pub async fn next_part(&mut self) -> crate::Result<Option<Part>> {
        while let Some(event) = self.wait_for_event().await? {
            if let MultipartEvent::Part(part) = event {
                return Ok(Some(part));
            }
        }
        Ok(None)
    }

    /// Returns the next piece of the content of the current part, or `None` at its end.
    pub async fn read(&mut self) -> crate::Result<Option<Vec<u8>>> {
        if matches!(self.state, State::Content | State::Failed(_))
            && let Some(MultipartEvent::Content(piece)) = self.wait_for_event().await?
        {
            return Ok(Some(piece));
        }
        Ok(None)
    }

    /// Returns the rest of the current part as a text, for a field without a file.
    ///
    /// The whole text is in the memory, so [`MultipartLimits::size`] also limits this. A text that is not UTF-8
    /// is an error with the status 400.
    pub async fn text(&mut self) -> crate::Result<String> {
        let mut text = Vec::new();
        while let Some(piece) = self.read().await? {
            text.extend_from_slice(&piece);
        }
        String::from_utf8(text).map_err(|_| InvalidMultipart::Encoding.into_error())
    }

    async fn wait_for_event(&mut self) -> crate::Result<Option<MultipartEvent>> {
        loop {
            let event = self.next_event().map_err(InvalidMultipart::into_error)?;
            if event.is_some() {
                return Ok(event);
            }
            let piece = match &mut self.body {
                Some(body) => body.next().await.transpose()?,
                None => None,
            };
            let Some(piece) = piece else {
                self.finish().map_err(InvalidMultipart::into_error)?;
                return Ok(None);
            };
            self.push(&piece);
        }
    }

    fn advance(&mut self) -> Result<Option<MultipartEvent>, InvalidMultipart> {
        loop {
            let rest = &self.buffer[self.start..];
            match self.state {
                State::Preamble | State::Content => {
                    let (end, is_whole) = find_delimiter(rest, &self.delimiter);
                    if self.state == State::Content && end > 0 {
                        let piece = rest[..end].to_vec();
                        self.size += end;
                        if self.size > self.limits.size {
                            return Err(InvalidMultipart::Size);
                        }
                        self.skip(end)?;
                        return Ok(Some(MultipartEvent::Content(piece)));
                    }
                    if !is_whole {
                        self.skip(end)?;
                        return Ok(None);
                    }
                    self.skip(end + self.delimiter.len())?;
                    let is_end = self.state == State::Content;
                    self.state = State::Boundary;
                    if is_end {
                        return Ok(Some(MultipartEvent::End));
                    }
                }
                State::Boundary => {
                    if rest.starts_with(b"--") {
                        self.state = State::Epilogue;
                        continue;
                    }
                    let Some(line) = self.line()? else {
                        return Ok(None);
                    };
                    // Only blanks can follow the boundary in its line.
                    if !line.iter().all(|byte| matches!(byte, b' ' | b'\t')) {
                        return Err(InvalidMultipart::Syntax);
                    }
                    if self.count == self.limits.count {
                        return Err(InvalidMultipart::Count);
                    }
                    self.count += 1;
                    self.state = State::Headers;
                }
                State::Headers => {
                    let Some(line) = self.line()? else {
                        return Ok(None);
                    };
                    if line.is_empty() {
                        let (name, file_name) = read_names(&self.headers)?;
                        let part = Part {
                            name,
                            file_name,
                            headers: mem::take(&mut self.headers),
                        };
                        self.header_bytes = 0;
                        self.size = 0;
                        self.state = State::Content;
                        return Ok(Some(MultipartEvent::Part(part)));
                    }
                    let colon = line.iter().position(|byte| *byte == b':');
                    let (name, value) = line.split_at(colon.ok_or(InvalidMultipart::Syntax)?);
                    let added = self.headers.append_bytes(name, &value[1..]);
                    added.map_err(|_| InvalidMultipart::Syntax)?;
                }
                State::Epilogue => {
                    self.skip(rest.len())?;
                    return Ok(None);
                }
                State::Failed(error) => return Err(error),
            }
        }
    }

    /// Takes a line without its end, or returns `None` if the end is not here yet.
    fn line(&mut self) -> Result<Option<Vec<u8>>, InvalidMultipart> {
        let rest = &self.buffer[self.start..];
        let (end, is_whole) = find_delimiter(rest, b"\r\n");
        if self.header_bytes + end > MAX_PART_HEADERS {
            return Err(InvalidMultipart::Headers);
        }
        if !is_whole {
            return Ok(None);
        }
        let line = rest[..end].to_vec();
        self.header_bytes += end;
        self.skip(end + 2)?;
        Ok(Some(line))
    }

    fn skip(&mut self, count: usize) -> Result<(), InvalidMultipart> {
        self.start += count;
        self.total += count;
        // The parser itself has added the first line break.
        if self.total > self.limits.total.saturating_add(2) {
            return Err(InvalidMultipart::Total);
        }
        Ok(())
    }
}

impl<S, V: Default> Context<S, V> {
    /// Returns the form with files in the body of the request. See [`Multipart`].
    ///
    /// Without [`App::stream_requests`](crate::App::stream_requests) for the path, the whole form is already in
    /// the memory.
    ///
    /// The error for a request with another `content-type` has the status 415.
    pub fn multipart(&mut self, limits: MultipartLimits) -> crate::Result<Multipart> {
        let content_type = self.request().headers.get("content-type");
        let form = Multipart::new(content_type.unwrap_or_default(), limits);
        let mut form = form.map_err(InvalidMultipart::into_error)?;
        form.push(&self.take_body());
        form.body = self.take_stream();
        Ok(form)
    }
}

/// Returns where the delimiter starts, and whether all of it is here. The end of the text can have only its
/// start.
fn find_delimiter(text: &[u8], delimiter: &[u8]) -> (usize, bool) {
    let mut start = 0;
    while let Some(at) = find_return(&text[start..]) {
        start += at;
        let found = &text[start..text.len().min(start + delimiter.len())];
        if delimiter.starts_with(found) {
            return (start, found.len() == delimiter.len());
        }
        start += 1;
    }
    (text.len(), false)
}

/// Returns the position of the first carriage return.
///
/// It compares 8 bytes at once, because a file can be large.
fn find_return(text: &[u8]) -> Option<usize> {
    const ONES: u64 = u64::MAX / 0xff;
    let (words, rest) = text.as_chunks::<8>();
    for (i, word) in words.iter().enumerate() {
        // A byte that is equal becomes 0, and only the subtraction from 0 sets the highest bit of the first one.
        let difference = u64::from_le_bytes(*word) ^ (ONES * u64::from(b'\r'));
        let zeros = difference.wrapping_sub(ONES) & !difference & (ONES << 7);
        if zeros != 0 {
            return Some(i * 8 + zeros.trailing_zeros() as usize / 8);
        }
    }
    let at = rest.iter().position(|byte| *byte == b'\r')?;
    Some(words.len() * 8 + at)
}

/// Returns the name of the field, and the one of the file.
fn read_names(headers: &Headers) -> Result<(String, Option<String>), InvalidMultipart> {
    let mut dispositions = headers.get_all("content-disposition");
    let (Some(disposition), None) = (dispositions.next(), dispositions.next()) else {
        return Err(InvalidMultipart::Syntax);
    };
    let (kind, params) = split_value(disposition);
    if !kind.eq_ignore_ascii_case(b"form-data") {
        return Err(InvalidMultipart::Syntax);
    }
    let params = read_params(params)?;
    let name = param(&params, "name")?.ok_or(InvalidMultipart::Syntax)?;
    let file_name = param(&params, "filename")?;
    Ok((decode_name(name)?, file_name.map(decode_name).transpose()?))
}

/// Splits the value of a header before its parameters.
fn split_value(value: &[u8]) -> (&[u8], &[u8]) {
    let end = value.iter().position(|byte| *byte == b';');
    let (value, params) = value.split_at(end.unwrap_or(value.len()));
    (trim(value), params)
}

type Params<'a> = Vec<(&'a [u8], Vec<u8>)>;

/// Reads parameters such as `; name="a"; filename=b`.
fn read_params(mut text: &[u8]) -> Result<Params<'_>, InvalidMultipart> {
    let mut params = Vec::new();
    loop {
        text = trim(text);
        let Some(rest) = text.strip_prefix(b";") else {
            break;
        };
        text = trim(rest);
        // Some clients end the list with a semicolon.
        if text.is_empty() {
            break;
        }
        let name_end = text.iter().position(|byte| *byte == b'=');
        let (name, rest) = text.split_at(name_end.ok_or(InvalidMultipart::Syntax)?);
        if !is_name(name) {
            return Err(InvalidMultipart::Syntax);
        }
        let value;
        (value, text) = read_param_value(&rest[1..])?;
        params.push((name, value));
    }
    if text.is_empty() {
        Ok(params)
    } else {
        Err(InvalidMultipart::Syntax)
    }
}

/// Reads a value with or without quotes, and returns the text behind it.
fn read_param_value(text: &[u8]) -> Result<(Vec<u8>, &[u8]), InvalidMultipart> {
    let Some(quoted) = text.strip_prefix(b"\"") else {
        let end = text.iter().position(|byte| *byte == b';');
        let (value, rest) = text.split_at(end.unwrap_or(text.len()));
        // The quote can only be there because the client has not escaped something.
        if value.contains(&b'"') {
            return Err(InvalidMultipart::Syntax);
        }
        return Ok((trim(value).to_vec(), rest));
    };
    let mut value = Vec::new();
    let mut rest = quoted;
    loop {
        // Browsers do not escape a backslash, so it only counts before these two characters. The last quote
        // always ends the value, because a file name of a browser can end with a backslash.
        (value, rest) = match rest {
            [b'"', rest @ ..] => return Ok((value, rest)),
            [b'\\', b'\\', rest @ ..] => {
                value.push(b'\\');
                (value, rest)
            }
            [b'\\', b'"', rest @ ..] if rest.contains(&b'"') => {
                value.push(b'"');
                (value, rest)
            }
            [byte, rest @ ..] => {
                value.push(*byte);
                (value, rest)
            }
            [] => return Err(InvalidMultipart::Syntax),
        };
    }
}

/// Returns the parameter with this name. Two of them would have two meanings.
fn param(params: &Params<'_>, name: &str) -> Result<Option<Vec<u8>>, InvalidMultipart> {
    let mut values = params
        .iter()
        .filter(|(key, _)| key.eq_ignore_ascii_case(name.as_bytes()));
    match (values.next(), values.next()) {
        (value, None) => Ok(value.map(|(_, value)| value.clone())),
        _ => Err(InvalidMultipart::Syntax),
    }
}

/// Decodes the three characters that browsers encode in a name. They do not encode the percent sign, so
/// nothing else can be decoded.
fn decode_name(name: Vec<u8>) -> Result<String, InvalidMultipart> {
    let name = String::from_utf8(name).map_err(|_| InvalidMultipart::Encoding)?;
    Ok(name
        .replace("%0D", "\r")
        .replace("%0A", "\n")
        .replace("%22", "\""))
}

/// The error for a form that [`Multipart`] refuses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum InvalidMultipart {
    /// The `Content-Type` of the body is not `multipart/form-data`.
    ContentType,
    /// The form breaks a rule of RFC 7578, or has more than one meaning.
    Syntax,
    /// A name or a text is not UTF-8.
    Encoding,
    /// There are more parts than [`MultipartLimits::count`].
    Count,
    /// The headers of a part have more than 8 KiB.
    Headers,
    /// A part is larger than [`MultipartLimits::size`].
    Size,
    /// The form is larger than [`MultipartLimits::total`].
    Total,
    /// The form ends before its last boundary.
    Incomplete,
}

impl InvalidMultipart {
    /// Returns the status of the response for the client.
    pub const fn status(self) -> Status {
        match self {
            Self::ContentType => Status::UNSUPPORTED_MEDIA_TYPE,
            Self::Syntax | Self::Encoding | Self::Incomplete => Status::BAD_REQUEST,
            Self::Count | Self::Headers | Self::Size | Self::Total => Status::CONTENT_TOO_LARGE,
        }
    }

    fn into_error(self) -> crate::Error {
        crate::Error::http(self.status(), self.to_string())
    }
}

impl fmt::Display for InvalidMultipart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ContentType => "the content type is not multipart/form-data",
            Self::Syntax => "invalid or ambiguous form",
            Self::Encoding => "form text is not UTF-8",
            Self::Count => "too many parts in the form",
            Self::Headers => "the headers of a form part are too large",
            Self::Size => "a form part is too large",
            Self::Total => "the form is too large",
            Self::Incomplete => "the form is not complete",
        })
    }
}

impl Error for InvalidMultipart {}

#[cfg(test)]
mod tests {
    use super::find_return;

    /// A position that is too small gives the same parts, but it needs more time.
    #[test]
    fn find_return_gives_the_exact_position() {
        // These differ from a carriage return in the lowest bit, in the highest one, and in many.
        for other in [0x0c, 0x8d, 0xff] {
            let mut text = vec![other; 30];
            assert_eq!(find_return(&text), None);
            for at in (0..text.len()).rev() {
                text[at] = b'\r';
                assert_eq!(find_return(&text), Some(at));
            }
        }
    }
}
