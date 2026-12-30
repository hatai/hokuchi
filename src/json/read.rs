use super::{Digits, InvalidJson, Json, JsonNumber, special_at};
use crate::percent::hex;
use std::borrow::Cow;

/// How deep arrays and objects can nest. A reader calls itself for each level, so a limit keeps a
/// small body from using up the stack.
const MAX_DEPTH: usize = 128;

/// Reads a whole text into a type.
///
/// The text must be UTF-8 and follow RFC 8259. Arrays and objects can nest 128 levels deep. An
/// escaped surrogate without its other half becomes U+FFFD.
///
/// ```
/// let scores: Vec<u32> = hokuchi::from_json("[3, 5]")?;
/// assert_eq!(scores, [3, 5]);
/// # Ok::<(), hokuchi::InvalidJson>(())
/// ```
pub fn from_json<T: FromJson>(text: impl AsRef<[u8]>) -> Result<T, InvalidJson> {
    read_all(text.as_ref(), T::read_json)
}

/// The names of the members of a JSON object, and the text of each value.
pub(crate) type Members<'a> = Vec<(Cow<'a, str>, &'a [u8])>;

/// Returns the names of the members of an object, and the text of each value.
pub(crate) fn json_members(text: &[u8]) -> Result<Members<'_>, InvalidJson> {
    read_all(text, |reader| {
        let mut members = Vec::new();
        reader.members(|reader, name| {
            let start = reader.at;
            reader.skip()?;
            members.push((name, &reader.text[start..reader.at]));
            Ok(())
        })?;
        Ok(members)
    })
}

fn read_all<'a, T>(
    text: &'a [u8],
    read: impl FnOnce(&mut JsonReader<'a>) -> Result<T, InvalidJson>,
) -> Result<T, InvalidJson> {
    let mut reader = JsonReader {
        text,
        valid: match str::from_utf8(text) {
            Ok(valid) => valid,
            Err(error) => str::from_utf8(&text[..error.valid_up_to()]).unwrap_or_default(),
        },
        at: 0,
        last: 0,
        depth: 0,
    };
    let value = read(&mut reader)?;
    if reader.peek().is_some() {
        return Err(reader.unexpected("the end of the text"));
    }
    Ok(value)
}

/// A type that can be read from JSON.
///
/// [`json_object!`](crate::json_object) implements it for a struct. For another type, read a type that
/// has it already:
///
/// ```
/// use hokuchi::{FromJson, InvalidJson, JsonReader};
///
/// #[derive(Debug, PartialEq)]
/// enum Color {
///     Red,
///     Blue,
/// }
///
/// impl FromJson for Color {
///     fn read_json(reader: &mut JsonReader<'_>) -> Result<Self, InvalidJson> {
///         match String::read_json(reader)?.as_str() {
///             "red" => Ok(Self::Red),
///             "blue" => Ok(Self::Blue),
///             _ => Err(reader.error("a color")),
///         }
///     }
/// }
///
/// assert_eq!(hokuchi::from_json(r#""red""#), Ok(Color::Red));
/// ```
pub trait FromJson: Sized {
    /// Reads the next value.
    fn read_json(reader: &mut JsonReader<'_>) -> Result<Self, InvalidJson>;

    /// Returns the value of a field that an object does not have, or `None` if it must have it.
    /// [`Input::json_as`](crate::Input::json_as) reads `null` instead.
    fn missing() -> Option<Self> {
        None
    }
}

/// Reads JSON one value after the other, for [`FromJson`].
#[derive(Debug)]
pub struct JsonReader<'a> {
    text: &'a [u8],
    /// The part of `text` before the first byte that is not UTF-8. One check of the whole text is
    /// faster than one for each string.
    valid: &'a str,
    at: usize,
    /// Where the value or the name starts that was read last.
    last: usize,
    depth: usize,
}

impl<'a> JsonReader<'a> {
    /// Reads an array. `read` must read one item with each call.
    pub fn array(
        &mut self,
        mut read: impl FnMut(&mut Self) -> Result<(), InvalidJson>,
    ) -> Result<(), InvalidJson> {
        self.list(b'[', b']', ["an array", "`,` or `]`"], |reader| {
            read(reader)
        })
    }

    /// Reads an object. `read` gets the name of a member, and must read its value.
    ///
    /// ```
    /// use hokuchi::{FromJson, InvalidJson, JsonReader};
    ///
    /// struct Size {
    ///     width: u32,
    /// }
    ///
    /// // `json_object!` writes this code.
    /// impl FromJson for Size {
    ///     fn read_json(reader: &mut JsonReader<'_>) -> Result<Self, InvalidJson> {
    ///         let mut width = None;
    ///         reader.object(|reader, name| match name {
    ///             "width" => reader.field(name, &mut width),
    ///             _ => reader.skip(),
    ///         })?;
    ///         Ok(Self {
    ///             width: reader.require("width", width)?,
    ///         })
    ///     }
    /// }
    ///
    /// let size: Size = hokuchi::from_json(r#"{"width": 7}"#)?;
    /// assert_eq!(size.width, 7);
    /// # Ok::<(), hokuchi::InvalidJson>(())
    /// ```
    pub fn object(
        &mut self,
        mut read: impl FnMut(&mut Self, &str) -> Result<(), InvalidJson>,
    ) -> Result<(), InvalidJson> {
        self.members(|reader, name| read(reader, &name))
    }

    /// Does the same as [`object`](Self::object), and gives each name away, which mostly needs no copy.
    fn members(
        &mut self,
        mut read: impl FnMut(&mut Self, Cow<'a, str>) -> Result<(), InvalidJson>,
    ) -> Result<(), InvalidJson> {
        self.list(b'{', b'}', ["an object", "`,` or `}`"], |reader| {
            let name = reader.string("a name")?;
            if !reader.take(b':') {
                return Err(reader.unexpected("`:`"));
            }
            read(reader, name)
        })
    }

    /// Reads the value of a field into `slot`. A field that occurs twice is an error.
    pub fn field<T: FromJson>(
        &mut self,
        name: &str,
        slot: &mut Option<T>,
    ) -> Result<(), InvalidJson> {
        if slot.is_some() {
            return Err(self.error("each field once").in_field(name));
        }
        let value = T::read_json(self).map_err(|error| error.in_field(name))?;
        *slot = Some(value);
        Ok(())
    }

    /// Returns the value of a field of the object that was read last. A field that the object must
    /// have and that it does not have is an error.
    pub fn require<T: FromJson>(&self, name: &str, slot: Option<T>) -> Result<T, InvalidJson> {
        slot.or_else(T::missing)
            .ok_or_else(|| self.error("a value").in_field(name))
    }

    /// Reads any value and forgets it.
    pub fn skip(&mut self) -> Result<(), InvalidJson> {
        match self.peek() {
            Some(b'"') => self.string("a value").map(drop),
            Some(b'{') => self.object(|reader, _| reader.skip()),
            Some(b'[') => self.array(Self::skip),
            Some(b'n' | b't' | b'f') => self.word().map(drop),
            _ => self.number("a value").map(drop),
        }
    }

    /// Creates an error for the value that was read last. `expected` tells what should be there.
    pub fn error(&self, expected: &'static str) -> InvalidJson {
        InvalidJson {
            offset: self.last,
            expected,
            field: None,
        }
    }

    /// Creates an error for what comes next.
    fn unexpected(&self, expected: &'static str) -> InvalidJson {
        InvalidJson {
            offset: self.at,
            ..self.error(expected)
        }
    }

    /// Reads values between two brackets. `expected` names the list, and what follows a value.
    fn list(
        &mut self,
        open: u8,
        close: u8,
        expected: [&'static str; 2],
        mut read: impl FnMut(&mut Self) -> Result<(), InvalidJson>,
    ) -> Result<(), InvalidJson> {
        if self.peek() != Some(open) {
            return Err(self.unexpected(expected[0]));
        }
        if self.depth == MAX_DEPTH {
            return Err(self.unexpected("at most 128 levels"));
        }
        let start = self.at;
        self.at += 1;
        self.depth += 1;
        if !self.take(close) {
            loop {
                read(self)?;
                if self.take(close) {
                    break;
                }
                if !self.take(b',') {
                    return Err(self.unexpected(expected[1]));
                }
            }
        }
        self.depth -= 1;
        self.last = start;
        Ok(())
    }

    /// Reads `null`, `true` or `false`.
    fn word(&mut self) -> Result<Option<bool>, InvalidJson> {
        self.skip_blanks();
        let rest = &self.text[self.at..];
        for (word, value) in [("null", None), ("true", Some(true)), ("false", Some(false))] {
            let end = self.at + word.len();
            if rest.starts_with(word.as_bytes()) && self.is_end(end) {
                self.last = self.at;
                self.at = end;
                return Ok(value);
            }
        }
        Err(self.unexpected("a value"))
    }

    /// Returns the digits of a number.
    fn number(&mut self, expected: &'static str) -> Result<&'a str, InvalidJson> {
        self.skip_blanks();
        let end = self.number_end().filter(|end| self.is_end(*end));
        let digits = end.and_then(|end| self.valid.get(self.at..end));
        let digits = digits.ok_or_else(|| self.unexpected(expected))?;
        self.last = self.at;
        self.at += digits.len();
        Ok(digits)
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

    /// Reads a string. Every error is at its first quote.
    fn string(&mut self, expected: &'static str) -> Result<Cow<'a, str>, InvalidJson> {
        if self.peek() != Some(b'"') {
            return Err(self.unexpected(expected));
        }
        let start = self.at + 1;
        let end = special_at(self.text, start);
        // Most strings have no escape, so they need no copy here.
        let string = if self.byte(end) == Some(b'"') {
            let text = self.valid.get(start..end);
            text.map(|text| (Cow::Borrowed(text), end))
        } else {
            let string = self.escaped_string(start, end);
            string.map(|(text, end)| (Cow::Owned(text), end))
        };
        let (text, end) = string.ok_or_else(|| self.unexpected("a valid string"))?;
        self.last = self.at;
        self.at = end + 1;
        Ok(text)
    }

    /// Reads the string from `start` whose first escape is at `at`, and returns where it ends.
    fn escaped_string(&self, start: usize, mut at: usize) -> Option<(String, usize)> {
        let mut text = self.valid.get(start..at)?.to_owned();
        while self.byte(at)? != b'"' {
            if self.byte(at) != Some(b'\\') {
                return None;
            }
            let (character, end) = self.escape(at + 1)?;
            text.push(character);
            at = special_at(self.text, end);
            text.push_str(self.valid.get(end..at)?);
        }
        Some((text, at))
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

    fn byte(&self, at: usize) -> Option<u8> {
        self.text.get(at).copied()
    }
}

impl FromJson for Json {
    fn read_json(reader: &mut JsonReader<'_>) -> Result<Self, InvalidJson> {
        match reader.peek() {
            Some(b'"') => Ok(Self::String(String::read_json(reader)?)),
            Some(b'{') => {
                let mut members = Vec::new();
                reader.object(|reader, name| {
                    members.push((name.to_owned(), Self::read_json(reader)?));
                    Ok(())
                })?;
                Ok(Self::Object(members))
            }
            Some(b'[') => Ok(Self::Array(Vec::read_json(reader)?)),
            Some(b'n' | b't' | b'f') => Ok(reader.word()?.map_or(Self::Null, Self::Bool)),
            _ => {
                let digits = reader.number("a value")?;
                let integer = digits.parse().ok().filter(|_| digits != "-0");
                Ok(Self::Number(JsonNumber(match integer {
                    Some(integer) => Digits::Integer(integer),
                    None => Digits::Text(digits.into()),
                })))
            }
        }
    }
}

impl FromJson for bool {
    fn read_json(reader: &mut JsonReader<'_>) -> Result<Self, InvalidJson> {
        match reader.peek() {
            Some(b't' | b'f') => Ok(reader.word()? == Some(true)),
            _ => Err(reader.unexpected("true or false")),
        }
    }
}

impl FromJson for String {
    fn read_json(reader: &mut JsonReader<'_>) -> Result<Self, InvalidJson> {
        Ok(reader.string("a string")?.into_owned())
    }
}

/// `null` and a missing field are `None`.
impl<T: FromJson> FromJson for Option<T> {
    fn read_json(reader: &mut JsonReader<'_>) -> Result<Self, InvalidJson> {
        match reader.peek() {
            Some(b'n') => reader.word().map(|_| None),
            _ => T::read_json(reader).map(Some),
        }
    }

    fn missing() -> Option<Self> {
        Some(None)
    }
}

impl<T: FromJson> FromJson for Vec<T> {
    fn read_json(reader: &mut JsonReader<'_>) -> Result<Self, InvalidJson> {
        let mut items = Self::new();
        reader.array(|reader| {
            items.push(T::read_json(reader)?);
            Ok(())
        })?;
        Ok(items)
    }
}

/// A number whose closest value is infinite is an error.
impl FromJson for f64 {
    fn read_json(reader: &mut JsonReader<'_>) -> Result<Self, InvalidJson> {
        let value = reader.number("a number")?.parse().ok();
        let value = value.filter(|value: &Self| value.is_finite());
        value.ok_or_else(|| reader.error("a number that fits"))
    }
}

macro_rules! integers_from_json {
    ($($integer:ty)*) => {$(
        /// A number with a fraction or an exponent is an error.
        impl FromJson for $integer {
            fn read_json(reader: &mut JsonReader<'_>) -> Result<Self, InvalidJson> {
                let value = reader.number("an integer")?.parse();
                value.map_err(|_| reader.error("an integer that fits"))
            }
        }
    )*};
}

integers_from_json!(i8 i16 i32 i64 isize u8 u16 u32 u64 usize);
