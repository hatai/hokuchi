use crate::{Request, percent::decode_bytes};
use std::{borrow::Cow, error::Error, fmt};

/// The names and values that a query string or a form sends, in its order. A name can occur twice.
///
/// ```
/// use hokuchi::{FieldLimits, Method, Request};
///
/// let request = Request::new(Method::Get, "/search?tag=shell&tag=mother+of%20pearl&page=2")?;
/// let fields = request.query_fields(FieldLimits::default())?;
/// assert_eq!(fields.get("page"), Some("2"));
/// assert!(fields.get_all("tag").eq(["shell", "mother of pearl"]));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fields<'a> {
    fields: Vec<(Cow<'a, str>, Cow<'a, str>)>,
}

/// The most that [`Fields`] accept.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct FieldLimits {
    /// The number of fields. The default is 1000.
    pub count: usize,
    /// The bytes of one field before decoding, with its name and the `=`. The default is 1 MiB.
    pub size: usize,
}

impl Default for FieldLimits {
    fn default() -> Self {
        Self {
            count: 1000,
            size: 1024 * 1024,
        }
    }
}

impl<'a> Fields<'a> {
    fn parse(text: &'a [u8], limits: FieldLimits) -> Result<Self, InvalidFields> {
        let mut fields = Vec::new();
        for field in text.split(|byte| *byte == b'&') {
            if field.is_empty() {
                continue;
            }
            if fields.len() == limits.count {
                return Err(InvalidFields::Count);
            }
            if field.len() > limits.size {
                return Err(InvalidFields::Size);
            }
            let name_end = field.iter().position(|byte| *byte == b'=');
            let name_end = name_end.unwrap_or(field.len());
            let value = field.get(name_end + 1..).unwrap_or_default();
            fields.push((decode(&field[..name_end])?, decode(value)?));
        }
        Ok(Self { fields })
    }

    /// Returns the number of fields.
    pub fn len(&self) -> usize {
        self.fields.len()
    }

    /// Returns whether there are no fields.
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// Returns the first value of a name.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.get_all(name).next()
    }

    /// Returns every value of a name.
    pub fn get_all<'n>(&self, name: &'n str) -> impl Iterator<Item = &str> + use<'_, 'a, 'n> {
        self.iter()
            .filter_map(move |(key, value)| (key == name).then_some(value))
    }

    /// Returns each name with its value.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.fields.iter().map(|(name, value)| (&**name, &**value))
    }
}

fn decode(text: &[u8]) -> Result<Cow<'_, str>, InvalidFields> {
    let decoded = match decode_bytes(text, true) {
        Cow::Borrowed(text) => str::from_utf8(text).ok().map(Cow::Borrowed),
        Cow::Owned(text) => String::from_utf8(text).ok().map(Cow::Owned),
    };
    decoded.ok_or(InvalidFields::Encoding)
}

impl Request {
    /// Returns every field of the query string.
    ///
    /// The names and values are decoded like those of [`query`](Self::query), but invalid UTF-8 is an
    /// error. A target without a query has no fields.
    pub fn query_fields(&self, limits: FieldLimits) -> Result<Fields<'_>, InvalidFields> {
        Fields::parse(self.query_string().unwrap_or_default().as_bytes(), limits)
    }

    /// Returns every field of a form in the body, decoded like
    /// [`query_fields`](Self::query_fields).
    ///
    /// The `Content-Type` must be `application/x-www-form-urlencoded`, which browsers send by default.
    /// Its parameters are ignored, and text that is not UTF-8 is an error. Browsers send UTF-8 from a
    /// UTF-8 page, unless the form has another `accept-charset`.
    ///
    /// ```
    /// use hokuchi::{FieldLimits, Method, Request};
    ///
    /// let mut request = Request::new(Method::Post, "/contact")?;
    /// request.headers.append("content-type", "application/x-www-form-urlencoded")?;
    /// request.body = b"name=Mio&message=Hello%21".to_vec();
    /// assert_eq!(request.form(FieldLimits::default())?.get("message"), Some("Hello!"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn form(&self, limits: FieldLimits) -> Result<Fields<'_>, InvalidFields> {
        let content_type = self.headers.get("content-type").unwrap_or_default();
        let mut parts = content_type.split(|byte| *byte == b';');
        let media_type = parts.next().unwrap_or_default().trim_ascii();
        if !media_type.eq_ignore_ascii_case(b"application/x-www-form-urlencoded") {
            return Err(InvalidFields::ContentType);
        }
        Fields::parse(&self.body, limits)
    }
}

/// The error for text that [`Fields`] refuse.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvalidFields {
    /// A decoded name or value is not UTF-8.
    Encoding,
    /// There are more fields than [`FieldLimits::count`].
    Count,
    /// A field is larger than [`FieldLimits::size`].
    Size,
    /// The `Content-Type` of the body is not `application/x-www-form-urlencoded`.
    ContentType,
}

impl fmt::Display for InvalidFields {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Encoding => "field is not UTF-8",
            Self::Count => "too many fields",
            Self::Size => "field too large",
            Self::ContentType => "the content type is not application/x-www-form-urlencoded",
        })
    }
}

impl Error for InvalidFields {}
