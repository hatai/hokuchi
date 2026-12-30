use std::{error::Error, fmt};

/// The headers of a request or a response.
///
/// Names compare without case and are stored in lower case. One name can have several values.
///
/// ```
/// use hokuchi::Headers;
///
/// let mut headers = Headers::new();
/// headers.append("Set-Cookie", "a=1")?;
/// headers.append("Set-Cookie", "b=2")?;
/// assert_eq!(headers.get("set-cookie"), Some(&b"a=1"[..]));
/// assert_eq!(headers.get_all("set-cookie").count(), 2);
/// # Ok::<(), hokuchi::InvalidHeader>(())
/// ```
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Headers {
    /// Each name followed by its value, in insertion order and without gaps.
    bytes: Vec<u8>,
    spans: Vec<Span>,
}

/// Where a name and its value are in [`Headers::bytes`]. The value starts at the end of the name.
#[derive(Clone, Copy, Eq, PartialEq)]
struct Span {
    start: usize,
    name_end: usize,
    end: usize,
}

/// The space that the first header reserves. It fits most messages, so they allocate only twice.
const FIRST_BYTES: usize = 512;
const FIRST_SPANS: usize = 16;

impl Headers {
    /// Creates an empty list of headers.
    pub const fn new() -> Self {
        Self {
            bytes: Vec::new(),
            spans: Vec::new(),
        }
    }

    /// Returns the number of values.
    pub fn len(&self) -> usize {
        self.spans.len()
    }

    /// Returns whether there are no headers.
    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    /// Returns the first value of a header.
    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.get_all(name).next()
    }

    /// Returns every value of a header, in insertion order.
    pub fn get_all<'a, 'n>(
        &'a self,
        name: &'n str,
    ) -> impl Iterator<Item = &'a [u8]> + use<'a, 'n> {
        self.spans
            .iter()
            .filter(move |span| self.has_name(span, name))
            .map(|span| &self.bytes[span.name_end..span.end])
    }

    /// Adds a value and keeps the values that the header already has.
    ///
    /// Spaces and tabs around the value are removed.
    pub fn append(&mut self, name: &str, value: impl AsRef<[u8]>) -> Result<(), InvalidHeader> {
        self.append_bytes(name.as_bytes(), value.as_ref())
    }

    /// Does the same as [`append`](Self::append) for a name that may not be text.
    pub(crate) fn append_bytes(&mut self, name: &[u8], value: &[u8]) -> Result<(), InvalidHeader> {
        if !is_name(name) {
            return Err(InvalidHeader::Name);
        }
        if !is_value(value) {
            return Err(InvalidHeader::Value);
        }
        self.push(name.iter().copied().map(lower), trim(value));
        Ok(())
    }

    /// Replaces every value of a header with one value.
    ///
    /// The header keeps the position of its first value. An error changes nothing.
    pub fn set(&mut self, name: &str, value: impl AsRef<[u8]>) -> Result<(), InvalidHeader> {
        let value = value.as_ref();
        let mut next = Self::new();
        let mut placed = false;
        for span in &self.spans {
            if !self.has_name(span, name) {
                next.copy_from(self, span);
            } else if !placed {
                next.append(name, value)?;
                placed = true;
            }
        }
        if !placed {
            next.append(name, value)?;
        }
        *self = next;
        Ok(())
    }

    /// Removes every value of a header.
    pub fn remove(&mut self, name: &str) {
        let mut next = Self::new();
        for span in self.spans.iter().filter(|span| !self.has_name(span, name)) {
            next.copy_from(self, span);
        }
        *self = next;
    }

    /// Keeps only the headers whose name in lower case passes the test.
    pub(crate) fn retain(&mut self, keep: impl Fn(&[u8]) -> bool) {
        let mut next = Self::new();
        for span in &self.spans {
            if keep(&self.bytes[span.start..span.name_end]) {
                next.copy_from(self, span);
            }
        }
        *self = next;
    }

    /// Returns each name with its value, in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.spans.iter().map(|span| {
            let name = str::from_utf8(&self.bytes[span.start..span.name_end]);
            let value = &self.bytes[span.name_end..span.end];
            (name.expect("names are ASCII"), value)
        })
    }

    /// Compares lengths first, because most names differ there and the bytes are then not read.
    #[inline]
    fn has_name(&self, span: &Span, name: &str) -> bool {
        span.name_end - span.start == name.len()
            && self.bytes[span.start..span.name_end]
                .iter()
                .zip(name.bytes())
                .all(|(stored, byte)| *stored == lower(byte))
    }

    /// Adds the header at `span` of `source`, which is already valid.
    fn copy_from(&mut self, source: &Self, span: &Span) {
        let name = &source.bytes[span.start..span.name_end];
        let value = &source.bytes[span.name_end..span.end];
        self.push(name.iter().copied(), value);
    }

    /// Adds a header whose name is valid and in lower case, and whose value is valid and trimmed.
    pub(crate) fn push(&mut self, name: impl Iterator<Item = u8>, value: &[u8]) {
        if self.spans.is_empty() {
            self.bytes.reserve(FIRST_BYTES);
            self.spans.reserve(FIRST_SPANS);
        }
        let start = self.bytes.len();
        self.bytes.extend(name);
        let name_end = self.bytes.len();
        self.bytes.extend_from_slice(value);
        let end = self.bytes.len();
        self.spans.push(Span {
            start,
            name_end,
            end,
        });
    }
}

impl fmt::Debug for Headers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = |value| String::from_utf8_lossy(value);
        f.debug_list()
            .entries(self.iter().map(|(name, value)| (name, text(value))))
            .finish()
    }
}

/// Returns the lower case of a `tchar` of RFC 9110, section 5.6.2, and 0 for every other byte.
#[inline]
fn lower(byte: u8) -> u8 {
    const TABLE: [u8; 256] = {
        let mut table = [0; 256];
        let allowed = b"!#$%&'*+-.^_`|~0123456789abcdefghijklmnopqrstuvwxyz";
        let mut index = 0;
        while index < allowed.len() {
            let byte = allowed[index];
            table[byte as usize] = byte;
            table[byte.to_ascii_uppercase() as usize] = byte;
            index += 1;
        }
        table
    };
    TABLE[byte as usize]
}

/// Methods are also made of these characters.
pub(crate) fn is_name(name: &[u8]) -> bool {
    !name.is_empty() && name.iter().all(|byte| lower(*byte) != 0)
}

/// Control characters could end the header line, so only the tab is allowed.
/// The loop has no early exit, so that the compiler can check many bytes at once.
pub(crate) fn is_value(value: &[u8]) -> bool {
    value.iter().fold(true, |valid, byte| {
        valid & (*byte == b'\t' || !byte.is_ascii_control())
    })
}

pub(crate) fn trim(mut value: &[u8]) -> &[u8] {
    while let [b' ' | b'\t', rest @ ..] | [rest @ .., b' ' | b'\t'] = value {
        value = rest;
    }
    value
}

/// The error for a header that cannot be sent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvalidHeader {
    /// The name is empty or has a character that names cannot have.
    Name,
    /// The value has a control character, such as a line break.
    Value,
}

impl fmt::Display for InvalidHeader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Name => "invalid header name",
            Self::Value => "invalid header value",
        })
    }
}

impl Error for InvalidHeader {}
