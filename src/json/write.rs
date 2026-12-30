use super::{Digits, Json, JsonNumber, special_at};
use std::fmt::{self, Write};

/// The space that a text reserves at first. It fits most bodies, so they allocate only once.
const FIRST_BYTES: usize = 512;

/// Writes a value as JSON without spaces.
///
/// ```
/// assert_eq!(hokuchi::to_json(&["a", "b"][..]), r#"["a","b"]"#);
/// ```
pub fn to_json(value: &(impl ToJson + ?Sized)) -> String {
    let mut out = String::with_capacity(FIRST_BYTES);
    value.write_json(&mut out);
    out
}

/// A type that can be written as JSON.
///
/// [`json_object!`](crate::json_object) implements it for a struct. For another type, write a type
/// that has it already:
///
/// ```
/// use hokuchi::ToJson;
///
/// enum Color {
///     Red,
///     Blue,
/// }
///
/// impl ToJson for Color {
///     fn write_json(&self, out: &mut String) {
///         let name = match self {
///             Self::Red => "red",
///             Self::Blue => "blue",
///         };
///         name.write_json(out);
///     }
/// }
///
/// assert_eq!(hokuchi::to_json(&vec![Color::Red, Color::Blue]), r#"["red","blue"]"#);
/// ```
pub trait ToJson {
    /// Adds the value to the end of `out`.
    fn write_json(&self, out: &mut String);
}

/// Implements [`ToJson`] and [`FromJson`](crate::FromJson) for a struct with named fields.
///
/// The list must have every field. A field has its own name in JSON, or the one after `=>`. When an
/// object is read, an `Option` can be missing, other fields cannot, and unknown names are skipped.
///
/// ```
/// use hokuchi::json_object;
///
/// struct User {
///     id: u32,
///     full_name: String,
///     email: Option<String>,
/// }
///
/// json_object!(User { id, full_name => "fullName", email });
///
/// let user: User = hokuchi::from_json(r#"{"id": 7, "fullName": "Mio"}"#)?;
/// assert_eq!(hokuchi::to_json(&user), r#"{"id":7,"fullName":"Mio","email":null}"#);
///
/// let error = hokuchi::from_json::<User>(r#"{"id": "7"}"#).err().expect("an error");
/// assert_eq!(error.field(), Some("id"));
/// # Ok::<(), hokuchi::InvalidJson>(())
/// ```
///
/// To implement only one of the traits, for example because a field borrows its value, name it:
///
/// ```
/// struct Page<'a> {
///     title: &'a str,
/// }
///
/// hokuchi::json_object!(ToJson for Page<'_> { title });
/// assert_eq!(hokuchi::to_json(&Page { title: "Home" }), r#"{"title":"Home"}"#);
/// ```
#[macro_export]
macro_rules! json_object {
    (ToJson for $type:ty { $($field:ident $(=> $name:literal)?),+ $(,)? }) => {
        impl $crate::ToJson for $type {
            fn write_json(&self, out: &mut ::std::string::String) {
                let Self { $($field),+ } = self;
                $crate::write_json_object(
                    &[$(($crate::json_object!(@name $field $($name)?), $field)),+],
                    out,
                );
            }
        }
    };
    (FromJson for $type:ty { $($field:ident $(=> $name:literal)?),+ $(,)? }) => {
        impl $crate::FromJson for $type {
            fn read_json(
                reader: &mut $crate::JsonReader<'_>,
            ) -> ::std::result::Result<Self, $crate::InvalidJson> {
                $(let mut $field = ::std::option::Option::None;)+
                reader.object(|reader, name| {
                    $(if name == $crate::json_object!(@name $field $($name)?) {
                        return reader.field(name, &mut $field);
                    })+
                    reader.skip()
                })?;
                ::std::result::Result::Ok(Self {
                    $($field: reader
                        .require($crate::json_object!(@name $field $($name)?), $field)?),+
                })
            }
        }
    };
    // A field such as `r#type` has the name `type`.
    (@name $field:ident) => {
        const { $crate::json_field_name(::std::stringify!($field)) }
    };
    (@name $field:ident $name:literal) => { $name };
    ($type:ty { $($fields:tt)+ }) => {
        $crate::json_object!(ToJson for $type { $($fields)+ });
        $crate::json_object!(FromJson for $type { $($fields)+ });
    };
}

/// Returns the name of a field without the `r#` that a keyword needs in Rust.
#[doc(hidden)]
pub const fn json_field_name(field: &'static str) -> &'static str {
    match field.as_bytes() {
        [b'r', b'#', ..] => field.split_at(2).1,
        _ => field,
    }
}

impl From<bool> for Json {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<&str> for Json {
    fn from(text: &str) -> Self {
        Self::String(text.to_owned())
    }
}

impl From<String> for Json {
    fn from(text: String) -> Self {
        Self::String(text)
    }
}

/// NaN and the infinities become `null`, because JSON has no text for them.
impl From<f64> for Json {
    fn from(value: f64) -> Self {
        if value.is_finite() {
            Self::Number(JsonNumber(Digits::Text(to_json(&value).into())))
        } else {
            Self::Null
        }
    }
}

macro_rules! from_integers {
    ($($integer:ty)*) => {$(
        impl From<$integer> for Json {
            fn from(value: $integer) -> Self {
                Self::Number(JsonNumber(match value.try_into() {
                    Ok(integer) => Digits::Integer(integer),
                    Err(_) => Digits::Text(value.to_string().into()),
                }))
            }
        }
    )*};
}

from_integers!(i32 i64 u32 u64 usize);

/// Writes the value without spaces, or with line breaks and indentation for `{:#}`.
///
/// ```
/// use hokuchi::Json;
///
/// let value = Json::Array(vec![1.into(), "a\n".into()]);
/// assert_eq!(value.to_string(), r#"[1,"a\n"]"#);
/// assert_eq!(format!("{value:#}"), "[\n  1,\n  \"a\\n\"\n]");
/// ```
impl fmt::Display for Json {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = to_json(self);
        let indented = f.alternate().then(|| indent(&text, usize::MAX));
        f.write_str(&indented.flatten().unwrap_or(text))
    }
}

impl ToJson for Json {
    fn write_json(&self, out: &mut String) {
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(value) => value.write_json(out),
            Self::Number(JsonNumber(Digits::Text(text))) => out.push_str(text),
            Self::Number(JsonNumber(Digits::Integer(integer))) => integer.write_json(out),
            Self::String(text) => text.write_json(out),
            Self::Array(items) => items.write_json(out),
            Self::Object(members) => {
                let members = members.iter();
                let members = members.map(|(name, value)| (name.as_str(), value as &dyn ToJson));
                write_members(members, out);
            }
        }
    }
}

impl ToJson for bool {
    fn write_json(&self, out: &mut String) {
        out.push_str(if *self { "true" } else { "false" });
    }
}

impl ToJson for str {
    fn write_json(&self, out: &mut String) {
        write_string(self, out);
    }
}

impl ToJson for String {
    fn write_json(&self, out: &mut String) {
        write_string(self, out);
    }
}

impl<T: ToJson + ?Sized> ToJson for &T {
    fn write_json(&self, out: &mut String) {
        (**self).write_json(out);
    }
}

/// `None` is `null`.
impl<T: ToJson> ToJson for Option<T> {
    fn write_json(&self, out: &mut String) {
        match self {
            Some(value) => value.write_json(out),
            None => out.push_str("null"),
        }
    }
}

impl<T: ToJson> ToJson for Vec<T> {
    fn write_json(&self, out: &mut String) {
        self.as_slice().write_json(out);
    }
}

impl<T: ToJson> ToJson for [T] {
    fn write_json(&self, out: &mut String) {
        out.push('[');
        for (index, item) in self.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            item.write_json(out);
        }
        out.push(']');
    }
}

/// NaN and the infinities are `null`, because JSON has no text for them.
impl ToJson for f64 {
    fn write_json(&self, out: &mut String) {
        if self.is_finite() {
            write_float(*self, out);
        } else {
            out.push_str("null");
        }
    }
}

macro_rules! integers_to_json {
    ($($integer:ty)*) => {$(
        impl ToJson for $integer {
            fn write_json(&self, out: &mut String) {
                write!(out, "{self}").expect("a string takes every text");
            }
        }
    )*};
}

integers_to_json!(i8 i16 i32 i64 isize u8 u16 u32 u64 usize);

/// Writes an object, for an implementation of [`ToJson`]. Its names must differ.
pub fn write_json_object(members: &[(&str, &dyn ToJson)], out: &mut String) {
    write_members(members.iter().copied(), out);
}

fn write_members<'a>(members: impl Iterator<Item = (&'a str, &'a dyn ToJson)>, out: &mut String) {
    out.push('{');
    for (index, (name, value)) in members.enumerate() {
        if index > 0 {
            out.push(',');
        }
        write_string(name, out);
        out.push(':');
        value.write_json(out);
    }
    out.push('}');
}

/// Writes the shortest digits that give the same value again, in the same form as `std.json` of Blood.
fn write_float(value: f64, out: &mut String) {
    let start = out.len();
    // `{:?}` writes an exponent for these small values, unlike Blood.
    let written = if (1e-5..1e-4).contains(&value.abs()) {
        write!(out, "{value}")
    } else {
        write!(out, "{value:?}")
    };
    written.expect("a string takes every text");
    if let Some(even) = even_digits(value, &out[start..]) {
        out.truncate(start);
        out.push_str(&even);
    }
    // Rust writes `1e16`, and Blood writes `1e+16`.
    if let Some((_, exponent)) = out[start..].split_once('e')
        && !exponent.starts_with('-')
    {
        out.insert(out.len() - exponent.len(), '+');
    }
}

/// Returns the other text of the same length if it is as close to the value and its last digit is
/// even, because Blood chooses that one.
fn even_digits(value: f64, shortest: &str) -> Option<String> {
    // Decimals of up to 15 digits are too far apart for this, and a longer one also has a point.
    if matches!(shortest.len(), ..17) {
        return None;
    }
    let (digits, exponent) = shortest.split_once('e').unwrap_or((shortest, ""));
    let precision = digits.split_once('.').map_or(0, |(_, after)| after.len());
    let even = if exponent.is_empty() {
        format!("{value:.precision$}")
    } else {
        format!("{value:.precision$e}")
    };
    // The values below a power of two are closer to it than the ones above, so there the even text
    // can mean another value.
    (even.parse() == Ok(value)).then_some(even)
}

fn write_string(text: &str, out: &mut String) {
    out.push('"');
    let mut from = 0;
    loop {
        let at = special_at(text.as_bytes(), from);
        out.push_str(&text[from..at]);
        let Some(byte) = text.as_bytes().get(at) else {
            break;
        };
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            8 => out.push_str("\\b"),
            12 => out.push_str("\\f"),
            _ => out.push_str(&format!("\\u{byte:04x}")),
        }
        from = at + 1;
    }
    out.push('"');
}

/// Replaces the blanks of a valid text with line breaks and two spaces for each level. It is `None`
/// if the result would have more than `limit` bytes.
pub(super) fn indent(json: &str, limit: usize) -> Option<String> {
    let mut out = String::with_capacity(json.len() * 2);
    let mut depth = 0;
    let mut is_after_open = false;
    let mut rest = json.trim_ascii_start();
    while let Some(first) = rest.chars().next() {
        let is_close = matches!(first, ']' | '}');
        depth -= usize::from(is_close);
        if is_after_open != is_close {
            break_line(depth, &mut out);
        }
        is_after_open = matches!(first, '[' | '{');
        depth += usize::from(is_after_open);

        let token = match first {
            '"' => string_len(rest),
            _ => first.len_utf8(),
        };
        out.push_str(&rest[..token]);
        match first {
            ',' => break_line(depth, &mut out),
            ':' => out.push(' '),
            _ => {}
        }
        rest = rest[token..].trim_ascii_start();
        if out.len() > limit {
            return None;
        }
    }
    Some(out)
}

/// Returns the length of the string that a valid text starts with, with its quotes.
fn string_len(json: &str) -> usize {
    let mut at = special_at(json.as_bytes(), 1);
    while json.as_bytes()[at] == b'\\' {
        at = special_at(json.as_bytes(), at + 2);
    }
    at + 1
}

fn break_line(depth: usize, out: &mut String) {
    out.push('\n');
    for _ in 0..depth {
        out.push_str("  ");
    }
}
