mod pretty;
mod read;
mod write;

pub use pretty::pretty_json;
pub use read::{FromJson, JsonReader, from_json};
pub(crate) use read::{Members, json_members};
pub use write::{ToJson, json_field_name, to_json, write_json_object};

use std::{error::Error, fmt};

/// A JSON value.
///
/// ```
/// use hokuchi::Json;
///
/// let user = Json::parse(r#"{"name": "Mio", "age": 7}"#)?;
/// assert_eq!(user.get("name").and_then(Json::as_str), Some("Mio"));
/// assert_eq!(user.get("age").and_then(Json::as_u64), Some(7));
/// # Ok::<(), hokuchi::InvalidJson>(())
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Json {
    /// `null`
    Null,
    /// `true` or `false`
    Bool(bool),
    /// A number of any size.
    Number(JsonNumber),
    /// A string.
    String(String),
    /// An array.
    Array(Vec<Json>),
    /// The names and values of an object, in the order of the text. A name can occur twice.
    Object(Vec<(String, Json)>),
}

/// A JSON number, which keeps the digits that the text has.
///
/// ```
/// use hokuchi::Json;
///
/// let Json::Number(price) = Json::parse("12345678901234567890.10")? else { panic!() };
/// assert_eq!(price.to_string(), "12345678901234567890.10");
/// # Ok::<(), hokuchi::InvalidJson>(())
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct JsonNumber(Digits);

#[derive(Clone, Debug, Eq, PartialEq)]
enum Digits {
    /// An integer whose digits are what `Display` writes for it. It needs no allocation.
    Integer(i64),
    Text(Box<str>),
}

impl Json {
    /// Reads a whole text, which must be UTF-8 and follow RFC 8259.
    ///
    /// Arrays and objects can nest 128 levels deep. An escaped surrogate without its other half
    /// becomes U+FFFD.
    pub fn parse(text: impl AsRef<[u8]>) -> Result<Self, InvalidJson> {
        from_json(text)
    }

    /// Returns the value of a name in an object. If the name occurs twice, the last value counts.
    pub fn get(&self, name: &str) -> Option<&Self> {
        let Self::Object(members) = self else {
            return None;
        };
        let mut members = members.iter().rev();
        members.find_map(|(key, value)| (key == name).then_some(value))
    }

    /// Returns the value of `true` or `false`.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the text of a string.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(text) => Some(text),
            _ => None,
        }
    }

    /// Returns a number that is written as an integer and fits.
    pub fn as_i64(&self) -> Option<i64> {
        match self.digits()? {
            Digits::Integer(integer) => Some(*integer),
            Digits::Text(text) => text.parse().ok(),
        }
    }

    /// Returns a number that is written as an integer without a sign and fits.
    pub fn as_u64(&self) -> Option<u64> {
        match self.digits()? {
            Digits::Integer(integer) => (*integer).try_into().ok(),
            Digits::Text(text) => text.parse().ok(),
        }
    }

    /// Returns the closest value to a number, unless that is infinite.
    pub fn as_f64(&self) -> Option<f64> {
        let value = match self.digits()? {
            Digits::Integer(integer) => *integer as f64,
            Digits::Text(text) => text.parse().ok()?,
        };
        value.is_finite().then_some(value)
    }

    fn digits(&self) -> Option<&Digits> {
        match self {
            Self::Number(JsonNumber(digits)) => Some(digits),
            _ => None,
        }
    }
}

impl fmt::Display for JsonNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Digits::Integer(integer) => write!(f, "{integer}"),
            Digits::Text(text) => f.write_str(text),
        }
    }
}

/// Returns where the next quote, backslash or control character is, or the end of the text.
fn special_at(text: &[u8], from: usize) -> usize {
    const SPECIAL: [bool; 256] = {
        let mut table = [false; 256];
        let mut byte = 0;
        while byte < b' ' {
            table[byte as usize] = true;
            byte += 1;
        }
        table[b'"' as usize] = true;
        table[b'\\' as usize] = true;
        table
    };
    let rest = &text[from..];
    let len = rest.iter().position(|byte| SPECIAL[*byte as usize]);
    from + len.unwrap_or(rest.len())
}

/// The error for a text that is not JSON, or that does not fit the type to read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InvalidJson {
    offset: usize,
    expected: &'static str,
    field: Option<String>,
}

impl InvalidJson {
    /// Returns how many bytes come before the value or the character that is wrong. For a missing
    /// field, that value is the object.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// Returns the name of the innermost field with the error, unless it is outside of all fields
    /// that the type has.
    pub fn field(&self) -> Option<&str> {
        self.field.as_deref()
    }

    /// Adds the name of the field that was read, unless a field inside it is wrong.
    fn in_field(mut self, name: &str) -> Self {
        self.field.get_or_insert_with(|| name.to_owned());
        self
    }
}

impl fmt::Display for InvalidJson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid JSON: ")?;
        if let Some(field) = &self.field {
            write!(f, "field `{field}`: ")?;
        }
        write!(f, "expected {} at byte {}", self.expected, self.offset)
    }
}

impl Error for InvalidJson {}
