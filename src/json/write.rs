use super::{Digits, Json, JsonNumber, special_at};
use std::fmt::{self, Write};

/// The space that a text reserves at first. It fits most bodies, so they allocate only once.
const FIRST_BYTES: usize = 512;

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
        if !value.is_finite() {
            return Self::Null;
        }
        // Both forms have the shortest digits that give the same value again. The exponents follow
        // the rules of `std.json` in Blood, which `{:?}` breaks for these small values.
        let shortest = if (1e-5..1e-4).contains(&value.abs()) {
            value.to_string()
        } else {
            format!("{value:?}")
        };
        // Two texts of this length can be equally close. Blood takes the even one, as `{:.1}` does. A
        // power of two has closer neighbors below it, so there the even one can mean another value.
        let (digits, exponent) = shortest.split_once('e').unwrap_or((&shortest, ""));
        let precision = digits.split_once('.').map_or(0, |(_, after)| after.len());
        let even = if exponent.is_empty() {
            format!("{value:.precision$}")
        } else {
            format!("{value:.precision$e}")
        };
        let is_same = even.parse() == Ok(value);
        let text = if is_same { even } else { shortest };
        let text = text.replace('e', "e+").replace("+-", "-");
        Self::Number(JsonNumber(Digits::Text(text.into())))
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
/// use raden::Json;
///
/// let value = Json::Array(vec![1.into(), "a\n".into()]);
/// assert_eq!(value.to_string(), r#"[1,"a\n"]"#);
/// assert_eq!(format!("{value:#}"), "[\n  1,\n  \"a\\n\"\n]");
/// ```
impl fmt::Display for Json {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut text = String::with_capacity(FIRST_BYTES);
        self.write(&mut text);
        f.write_str(&if f.alternate() { indent(&text) } else { text })
    }
}

impl Json {
    fn write(&self, out: &mut String) {
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(true) => out.push_str("true"),
            Self::Bool(false) => out.push_str("false"),
            Self::Number(JsonNumber(Digits::Text(text))) => out.push_str(text),
            Self::Number(JsonNumber(Digits::Integer(integer))) => {
                write!(out, "{integer}").expect("a string takes every text");
            }
            Self::String(text) => write_string(text, out),
            Self::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            Self::Object(members) => {
                out.push('{');
                for (index, (name, value)) in members.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    write_string(name, out);
                    out.push(':');
                    value.write(out);
                }
                out.push('}');
            }
        }
    }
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

/// Adds line breaks and two spaces for each level to a valid text.
fn indent(json: &str) -> String {
    let mut out = String::with_capacity(json.len() * 2);
    let mut depth = 0;
    let mut is_after_open = false;
    let mut rest = json;
    while let Some(first) = rest.chars().next() {
        let is_close = matches!(first, ']' | '}');
        depth -= usize::from(is_close);
        if is_after_open != is_close {
            break_line(depth, &mut out);
        }
        is_after_open = matches!(first, '[' | '{');
        depth += usize::from(is_after_open);

        let token = match first {
            '"' => &rest[..string_len(rest)],
            _ => &rest[..first.len_utf8()],
        };
        out.push_str(token);
        match first {
            ',' => break_line(depth, &mut out),
            ':' => out.push(' '),
            _ => {}
        }
        rest = &rest[token.len()..];
    }
    out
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
