//! Base64, as RFC 4648 defines it.

use std::{error::Error, fmt};

/// The four ways to write bytes as base64 text.
///
/// They differ in the characters for the values 62 and 63, and in the `=` that fills the last group of
/// four characters.
///
/// Base64 does not encrypt. Everybody can decode the text.
///
/// ```
/// use hokuchi::Base64;
///
/// assert_eq!(Base64::Standard.encode("Hi?>"), "SGk/Pg==");
/// assert_eq!(Base64::UrlNoPad.encode("Hi?>"), "SGk_Pg");
/// assert_eq!(Base64::UrlNoPad.decode("SGk_Pg")?, b"Hi?>");
/// # Ok::<(), hokuchi::InvalidBase64>(())
/// ```
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Base64 {
    /// `+` and `/`, with padding.
    Standard,
    /// `+` and `/`, without padding.
    StandardNoPad,
    /// `-` and `_`, which need no escape in a URL, with padding.
    Url,
    /// `-` and `_`, which need no escape in a URL, without padding.
    UrlNoPad,
}

impl Base64 {
    /// Writes the bytes as text.
    pub fn encode(self, data: impl AsRef<[u8]>) -> String {
        let data = data.as_ref();
        let alphabet = self.alphabet();
        let count = data.len().div_ceil(3);
        let mut text = vec![b'='; count * 4];
        let (groups, rest) = data.as_chunks();
        let (chars, _) = text.as_chunks_mut();
        for (chars, group) in chars.iter_mut().zip(groups) {
            *chars = alphabet.encode(*group);
        }
        if let Some(last) = chars.get_mut(groups.len()) {
            let mut group = [0; 3];
            group[..rest.len()].copy_from_slice(rest);
            last[..=rest.len()].copy_from_slice(&alphabet.encode(group)[..=rest.len()]);
        }
        if !self.pads() {
            // Each group adds one character to the number of its bytes.
            text.truncate(count + data.len());
        }
        String::from_utf8(text).expect("base64 is ASCII")
    }

    /// Reads the bytes from a text that [`encode`](Self::encode) can return for the same variant.
    ///
    /// Everything else is an error: missing or extra padding, a space or a line break, a character of the
    /// other alphabet, and a last character with bits that belong to no byte. So two different texts of one
    /// variant never give the same bytes.
    pub fn decode(self, text: impl AsRef<[u8]>) -> Result<Vec<u8>, InvalidBase64> {
        let text = self.strip_padding(text.as_ref())?;
        let alphabet = self.alphabet();
        let (groups, rest) = text.as_chunks();
        let mut data = Vec::with_capacity(text.len().div_ceil(4) * 3);
        for group in groups {
            data.extend_from_slice(&alphabet.decode(*group)?);
        }
        if let Some(count) = rest.len().checked_sub(1) {
            let mut group = [b'A'; 4];
            group[..rest.len()].copy_from_slice(rest);
            let bytes = alphabet.decode(group)?;
            let (bytes, unused) = bytes.split_at(count);
            // One character has too few bits for a byte.
            if bytes.is_empty() || unused.iter().any(|byte| *byte != 0) {
                return Err(InvalidBase64);
            }
            data.extend_from_slice(bytes);
        }
        Ok(data)
    }

    fn pads(self) -> bool {
        matches!(self, Self::Standard | Self::Url)
    }

    fn alphabet(self) -> &'static Alphabet {
        match self {
            Self::Standard | Self::StandardNoPad => &STANDARD,
            Self::Url | Self::UrlNoPad => &URL,
        }
    }

    /// Removes up to two `=`. No alphabet has this character, so any other one is an error later.
    fn strip_padding(self, text: &[u8]) -> Result<&[u8], InvalidBase64> {
        if !self.pads() {
            return Ok(text);
        }
        if !text.len().is_multiple_of(4) {
            return Err(InvalidBase64);
        }
        let stripped = text.strip_suffix(b"==").or(text.strip_suffix(b"="));
        Ok(stripped.unwrap_or(text))
    }
}

static STANDARD: Alphabet =
    Alphabet::new(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/");
static URL: Alphabet =
    Alphabet::new(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_");

struct Alphabet {
    chars: [u8; 64],
    /// The value of each byte, or 255 if the byte is not in the alphabet.
    values: [u8; 256],
}

impl Alphabet {
    const fn new(chars: &[u8; 64]) -> Self {
        let mut values = [255; 256];
        let mut value = 0;
        while value < chars.len() {
            values[chars[value] as usize] = value as u8;
            value += 1;
        }
        Self {
            chars: *chars,
            values,
        }
    }

    fn encode(&self, [a, b, c]: [u8; 3]) -> [u8; 4] {
        let bits = u32::from_be_bytes([0, a, b, c]);
        [18, 12, 6, 0].map(|shift| self.chars[(bits >> shift) as usize % 64])
    }

    fn decode(&self, chars: [u8; 4]) -> Result<[u8; 3], InvalidBase64> {
        let values = chars.map(|char| self.values[usize::from(char)]);
        if values.contains(&255) {
            return Err(InvalidBase64);
        }
        let bits = (values.iter()).fold(0, |bits, value| bits * 64 + u32::from(*value));
        let [_, bytes @ ..] = bits.to_be_bytes();
        Ok(bytes)
    }
}

/// The error for a text that is not base64 of the chosen variant.
///
/// It does not contain the text, because that can be a secret.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidBase64;

impl fmt::Display for InvalidBase64 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid base64")
    }
}

impl Error for InvalidBase64 {}
