mod write;

use crate::percent::hex;
use std::{error::Error, fmt};

/// How deep arrays and objects can nest. The parser calls itself for each level, so a limit keeps a
/// small body from using up the stack.
const MAX_DEPTH: usize = 128;

/// A JSON value.
///
/// ```
/// use raden::Json;
///
/// let user = Json::parse(r#"{"name": "Mio", "age": 7}"#)?;
/// assert_eq!(user.get("name").and_then(Json::as_str), Some("Mio"));
/// assert_eq!(user.get("age").and_then(Json::as_u64), Some(7));
/// # Ok::<(), raden::InvalidJson>(())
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
/// use raden::Json;
///
/// let Json::Number(price) = Json::parse("12345678901234567890.10")? else { panic!() };
/// assert_eq!(price.to_string(), "12345678901234567890.10");
/// # Ok::<(), raden::InvalidJson>(())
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
        let mut parser = Parser {
            text: text.as_ref(),
            at: 0,
        };
        let value = parser.value(0)?;
        parser.skip_blanks();
        if parser.at < parser.text.len() {
            return Err(parser.expected("the end of the text"));
        }
        Ok(value)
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

struct Parser<'a> {
    text: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn value(&mut self, depth: usize) -> Result<Json, InvalidJson> {
        match self.peek() {
            Some(b'"') => Ok(Json::String(self.string()?)),
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'n') => self.word("null", Json::Null),
            Some(b't') => self.word("true", Json::Bool(true)),
            Some(b'f') => self.word("false", Json::Bool(false)),
            _ => self.number(),
        }
    }

    fn array(&mut self, depth: usize) -> Result<Json, InvalidJson> {
        self.enter(depth)?;
        let mut items = Vec::new();
        if !self.take(b']') {
            loop {
                items.push(self.value(depth + 1)?);
                if self.take(b']') {
                    break;
                }
                self.require(b',', "`,` or `]`")?;
            }
        }
        Ok(Json::Array(items))
    }

    fn object(&mut self, depth: usize) -> Result<Json, InvalidJson> {
        self.enter(depth)?;
        let mut members = Vec::new();
        if !self.take(b'}') {
            loop {
                if self.peek() != Some(b'"') {
                    return Err(self.expected("a name"));
                }
                let name = self.string()?;
                self.require(b':', "`:`")?;
                members.push((name, self.value(depth + 1)?));
                if self.take(b'}') {
                    break;
                }
                self.require(b',', "`,` or `}`")?;
            }
        }
        Ok(Json::Object(members))
    }

    /// Reads the bracket of an array or an object that has `depth` others around it.
    fn enter(&mut self, depth: usize) -> Result<(), InvalidJson> {
        if depth == MAX_DEPTH {
            return Err(self.expected("at most 128 levels"));
        }
        self.at += 1;
        Ok(())
    }

    fn word(&mut self, word: &str, value: Json) -> Result<Json, InvalidJson> {
        let end = self.at + word.len();
        if !self.text[self.at..].starts_with(word.as_bytes()) || !self.is_end(end) {
            return Err(self.expected("a value"));
        }
        self.at = end;
        Ok(value)
    }

    fn number(&mut self) -> Result<Json, InvalidJson> {
        let end = self.number_end().filter(|end| self.is_end(*end));
        let end = end.ok_or_else(|| self.expected("a value"))?;
        let digits = str::from_utf8(&self.text[self.at..end]).expect("numbers are ASCII");
        self.at = end;
        Ok(Json::Number(JsonNumber(
            match digits.parse().ok().filter(|_| digits != "-0") {
                Some(integer) => Digits::Integer(integer),
                None => Digits::Text(digits.into()),
            },
        )))
    }

    /// Returns where the number at the current byte ends, or `None` if there is no valid one.
    fn number_end(&self) -> Option<usize> {
        let mut at = self.at + usize::from(self.byte(self.at) == Some(b'-'));
        at = match self.byte(at) {
            Some(b'0') => at + 1,
            _ => self.digits_end(at)?,
        };
        if self.byte(at) == Some(b'.') {
            at = self.digits_end(at + 1)?;
        }
        if let Some(b'e' | b'E') = self.byte(at) {
            let has_sign = matches!(self.byte(at + 1), Some(b'+' | b'-'));
            at = self.digits_end(at + 1 + usize::from(has_sign))?;
        }
        Some(at)
    }

    /// Returns where the digits at `from` end, or `None` if there are none.
    fn digits_end(&self, from: usize) -> Option<usize> {
        let digits = self.text.get(from..)?.iter();
        let count = digits.take_while(|byte| byte.is_ascii_digit()).count();
        (count > 0).then_some(from + count)
    }

    /// Returns whether a number or a word can end at `at`.
    fn is_end(&self, at: usize) -> bool {
        matches!(
            self.byte(at),
            None | Some(b',' | b']' | b'}' | b' ' | b'\t' | b'\r' | b'\n')
        )
    }

    /// Reads the string at the current byte. Every error is at its first quote.
    fn string(&mut self) -> Result<String, InvalidJson> {
        let start = self.at + 1;
        let end = special_at(self.text, start);
        // Most strings have no escape, so they are copied once and need one allocation.
        let string = if self.byte(end) == Some(b'"') {
            let text = str::from_utf8(&self.text[start..end]);
            text.ok().map(|text| (text.to_owned(), end))
        } else {
            self.escaped_string(start, end)
        };
        let (text, end) = string.ok_or_else(|| self.expected("a valid string"))?;
        self.at = end + 1;
        Ok(text)
    }

    /// Reads the string from `start` whose first escape is at `at`, and returns where it ends.
    fn escaped_string(&self, start: usize, mut at: usize) -> Option<(String, usize)> {
        let mut text = self.text[start..at].to_vec();
        while self.byte(at)? != b'"' {
            if self.byte(at) != Some(b'\\') {
                return None;
            }
            let (character, end) = self.escape(at + 1)?;
            text.extend_from_slice(character.encode_utf8(&mut [0; 4]).as_bytes());
            at = special_at(self.text, end);
            text.extend_from_slice(&self.text[end..at]);
        }
        Some((String::from_utf8(text).ok()?, at))
    }

    /// Reads the escape after the backslash before `at`, and returns where it ends.
    fn escape(&self, at: usize) -> Option<(char, usize)> {
        let character = match self.byte(at)? {
            byte @ (b'"' | b'\\' | b'/') => char::from(byte),
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => return self.unicode_escape(at + 1),
            _ => return None,
        };
        Some((character, at + 1))
    }

    /// Reads four hex digits, and the escape after them if both are the halves of one character.
    fn unicode_escape(&self, at: usize) -> Option<(char, usize)> {
        let first = self.hex4(at)?;
        let end = at + 4;
        if (0xd800..0xdc00).contains(&first)
            && self.text[end..].starts_with(b"\\u")
            && let Some(second @ 0xdc00..0xe000) = self.hex4(end + 2)
        {
            let code = 0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00);
            return Some((char::from_u32(code)?, end + 6));
        }
        let character = char::from_u32(first).unwrap_or(char::REPLACEMENT_CHARACTER);
        Some((character, end))
    }

    fn hex4(&self, at: usize) -> Option<u32> {
        let mut digits = self.text.get(at..at + 4)?.iter();
        digits.try_fold(0, |code, digit| Some(code * 16 + u32::from(hex(*digit)?)))
    }

    /// Skips blanks and returns the byte after them.
    fn peek(&mut self) -> Option<u8> {
        self.skip_blanks();
        self.byte(self.at)
    }

    fn skip_blanks(&mut self) {
        while let Some(b' ' | b'\t' | b'\r' | b'\n') = self.byte(self.at) {
            self.at += 1;
        }
    }

    /// Reads `byte` if it is next.
    fn take(&mut self, byte: u8) -> bool {
        let is_next = self.peek() == Some(byte);
        self.at += usize::from(is_next);
        is_next
    }

    fn require(&mut self, byte: u8, expected: &'static str) -> Result<(), InvalidJson> {
        if self.take(byte) {
            Ok(())
        } else {
            Err(self.expected(expected))
        }
    }

    fn byte(&self, at: usize) -> Option<u8> {
        self.text.get(at).copied()
    }

    fn expected(&self, expected: &'static str) -> InvalidJson {
        InvalidJson {
            offset: self.at,
            expected,
        }
    }
}

/// Returns where the next quote, backslash or control character is, or the end of the text.
fn special_at(text: &[u8], from: usize) -> usize {
    let is_special = |byte: &u8| matches!(byte, b'"' | b'\\' | ..b' ');
    let rest = &text[from..];
    from + rest.iter().position(is_special).unwrap_or(rest.len())
}

/// The error for a text that is not JSON.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InvalidJson {
    offset: usize,
    expected: &'static str,
}

impl InvalidJson {
    /// Returns how many bytes come before the value or the character that is wrong.
    pub fn offset(&self) -> usize {
        self.offset
    }
}

impl fmt::Display for InvalidJson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { offset, expected } = self;
        write!(f, "invalid JSON: expected {expected} at byte {offset}")
    }
}

impl Error for InvalidJson {}
