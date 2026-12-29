use std::borrow::Cow;

/// Decodes `%XX`, and `+` as a space where a form encodes it so.
///
/// An incomplete code stays as it is, and invalid UTF-8 becomes U+FFFD.
pub(crate) fn decode(text: &str, plus_is_space: bool) -> Cow<'_, str> {
    if !is_encoded(text, plus_is_space) {
        return Cow::Borrowed(text);
    }
    let mut decoded = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [byte, tail @ ..] = rest {
        rest = tail;
        decoded.push(match (byte, tail) {
            (b'+', _) if plus_is_space => b' ',
            (b'%', [high, low, after @ ..]) => match (hex(*high), hex(*low)) {
                (Some(high), Some(low)) => {
                    rest = after;
                    high * 16 + low
                }
                _ => b'%',
            },
            _ => *byte,
        });
    }
    Cow::Owned(String::from_utf8_lossy_owned(decoded))
}

/// Compares the decoded text. Most texts are not encoded, so they compare without a copy.
pub(crate) fn decodes_to(encoded: &str, text: &str, plus_is_space: bool) -> bool {
    if is_encoded(encoded, plus_is_space) {
        decode(encoded, plus_is_space) == text
    } else {
        encoded == text
    }
}

pub(crate) fn is_encoded(text: &str, plus_is_space: bool) -> bool {
    text.bytes()
        .any(|byte| byte == b'%' || (plus_is_space && byte == b'+'))
}

pub(crate) fn hex(byte: u8) -> Option<u8> {
    char::from(byte).to_digit(16).map(|digit| digit as u8)
}
