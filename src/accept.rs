use crate::{Request, Response};

/// What a client accepts, so that a handler can choose between several versions of a response.
///
/// It is one of the headers `Accept`, `Accept-Language` and `Accept-Encoding` of RFC 9110, section 12.5.
/// A part of the header that breaks the rules is ignored.
///
/// ```
/// use hokuchi::{Accept, App};
///
/// let mut app = App::new();
/// app.get("/", async |c| {
///     let types = Accept::types(c.request());
///     let mut response = match types.best(&["text/html", "application/json"]) {
///         Some("application/json") => c.json("Hello")?,
///         _ => c.html("<p>Hello</p>")?,
///     };
///     types.vary(&mut response);
///     Ok(response)
/// });
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Accept {
    kind: Kind,
    /// The values of the header with a `,` between them.
    ranges: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Types,
    Languages,
    Encodings,
}

/// How well a part of the header fits an offer, and the quality that it gives, in thousandths. The best
/// fit decides, so `text/html;q=0` refuses HTML although `*/*` allows it.
type Fit = (usize, usize, u16);

impl Accept {
    /// Reads `Accept`, which has media types such as `text/html`, `text/*` or `*/*`.
    pub fn types(request: &Request) -> Self {
        Self::read(request, Kind::Types)
    }

    /// Reads `Accept-Language`, which has languages such as `ja`, `en-US` or `*`.
    pub fn languages(request: &Request) -> Self {
        Self::read(request, Kind::Languages)
    }

    /// Reads `Accept-Encoding`, which has the names of compressions such as `gzip`, and `identity` for
    /// none.
    pub fn encodings(request: &Request) -> Self {
        Self::read(request, Kind::Encodings)
    }

    fn read(request: &Request, kind: Kind) -> Self {
        let values: Vec<_> = request.headers.get_all(kind.header()).collect();
        let ranges = values.join(&b","[..]);
        Self { kind, ranges }
    }

    /// Returns the offer that the client likes best, or `None` if it accepts none of them.
    ///
    /// Of two offers that the client likes the same, the first one wins. So start with your favorite,
    /// and use `unwrap_or` for a default.
    ///
    /// - Types: a parameter that the client asks for, as in `text/html;level=1`, must be in the offer
    ///   too. The offer can have more, such as `text/html; charset=UTF-8`. Without the header, the client
    ///   accepts every type.
    /// - Languages: `en` accepts the offer `en-US`. The offer `en` is also a fallback for `en-US`, unless
    ///   the client names `en` itself. Without the header, the client accepts every language.
    /// - Encodings: the client accepts the offer `identity` unless it refuses that, but likes everything
    ///   in the header more. Without the header, it accepts only `identity`.
    ///
    /// ```
    /// use hokuchi::{Accept, Method, Request};
    ///
    /// let mut request = Request::new(Method::Get, "/")?;
    /// request.headers.append("accept-language", "fr, en-US;q=0.8, ja;q=0.5")?;
    /// let languages = Accept::languages(&request);
    /// assert_eq!(languages.best(&["ja", "en"]), Some("en"));
    /// assert_eq!(languages.best(&["de"]).unwrap_or("ja"), "ja");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn best<'a>(&self, offers: &[&'a str]) -> Option<&'a str> {
        let mut best = None;
        let mut best_quality = 0;
        for offer in offers {
            let quality = self.quality(offer.as_bytes());
            if quality > best_quality {
                best = Some(*offer);
                best_quality = quality;
            }
        }
        best
    }

    /// Adds the name of the header to `Vary`, unless it is there already.
    ///
    /// Do this for every response that depends on the choice. A cache could otherwise give it to a client
    /// that accepts something else.
    pub fn vary(&self, response: &mut Response) {
        let name = self.kind.header().as_bytes();
        let is_listed = response.headers.get_all("vary").any(|value| {
            let mut names = value.split(|byte| *byte == b',').map(<[u8]>::trim_ascii);
            names.any(|listed| listed == b"*" || listed.eq_ignore_ascii_case(name))
        });
        if !is_listed {
            response.headers.push(b"vary".iter().copied(), name);
        }
    }

    /// Returns how much the client likes an offer, in thousandths.
    fn quality(&self, offer: &[u8]) -> u16 {
        let ranges = split(&self.ranges, b',');
        let fits = ranges.filter_map(|range| self.kind.fit(range, offer));
        match (fits.max(), self.kind) {
            (Some((_, _, quality)), _) => quality,
            (None, Kind::Encodings) => u16::from(offer.eq_ignore_ascii_case(b"identity")),
            (None, _) if self.ranges.is_empty() => 1000,
            (None, _) => 0,
        }
    }
}

impl Kind {
    fn header(self) -> &'static str {
        match self {
            Self::Types => "accept",
            Self::Languages => "accept-language",
            Self::Encodings => "accept-encoding",
        }
    }

    /// Returns `None` if the range does not fit the offer, or is invalid.
    fn fit(self, range: &[u8], offer: &[u8]) -> Option<Fit> {
        let mut parts = split(range, b';').map(<[u8]>::trim_ascii);
        let closeness = self.closeness(parts.next()?, offer)?;
        let mut params = 0;
        for param in parts {
            if let [b'q' | b'Q', b'=', quality @ ..] = param {
                let quality = parse_quality(quality)?;
                // A client that refuses `en-US` can still accept `en`.
                let is_refused_fallback = quality == 0 && self.is_fallback(closeness);
                return (!is_refused_fallback).then_some((closeness, params, quality));
            }
            if !param.is_empty() {
                let mut offered = split(offer, b';').skip(1).map(<[u8]>::trim_ascii);
                if !offered.any(|offered| offered.eq_ignore_ascii_case(param)) {
                    return None;
                }
                params += 1;
            }
        }
        Some((closeness, params, 1000))
    }

    /// Returns a larger number for a range that names the offer more exactly, and 0 for `*`.
    fn closeness(self, range: &[u8], offer: &[u8]) -> Option<usize> {
        match self {
            Self::Types => {
                let offer = split(offer, b';').next()?.trim_ascii();
                match range {
                    b"*/*" => Some(0),
                    [class @ .., b'*'] if class.ends_with(b"/") => {
                        has_prefix(offer, class).then_some(1)
                    }
                    _ => range.eq_ignore_ascii_case(offer).then_some(2),
                }
            }
            Self::Languages if range == b"*" => Some(0),
            Self::Languages if includes(range, offer) => Some(range.len() + FALLBACK),
            Self::Languages => includes(offer, range).then_some(FALLBACK),
            Self::Encodings if range == b"*" => Some(0),
            Self::Encodings => range.eq_ignore_ascii_case(offer).then_some(1),
        }
    }

    fn is_fallback(self, closeness: usize) -> bool {
        self == Self::Languages && closeness == FALLBACK
    }
}

/// The closeness of a language to one of its variants, such as the offer `en` to the range `en-US`.
const FALLBACK: usize = 1;

/// Returns whether the second language is the first one or a variant of it, as `en-US` is of `en`.
fn includes(language: &[u8], other: &[u8]) -> bool {
    has_prefix(other, language) && matches!(other.get(language.len()), None | Some(b'-'))
}

fn has_prefix(text: &[u8], prefix: &[u8]) -> bool {
    let start = text.get(..prefix.len());
    start.is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// Splits at each separator that is not in double quotes. In them, a `\` escapes the next character.
fn split(text: &[u8], separator: u8) -> impl Iterator<Item = &[u8]> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let text = rest?;
        let end = find_unquoted(text, separator);
        rest = text.get(end + 1..);
        Some(&text[..end])
    })
}

/// Returns the index of the first separator that is not in double quotes, or the length.
fn find_unquoted(text: &[u8], separator: u8) -> usize {
    let mut is_quoted = false;
    let mut at = 0;
    while let Some(byte) = text.get(at) {
        match byte {
            b'"' => is_quoted = !is_quoted,
            b'\\' if is_quoted => at += 1,
            _ if !is_quoted && *byte == separator => return at,
            _ => {}
        }
        at += 1;
    }
    text.len()
}

/// Parses a number from 0 to 1 with up to three decimals, in thousandths.
fn parse_quality(text: &[u8]) -> Option<u16> {
    let (whole, decimals) = match text {
        [whole @ (b'0' | b'1')] => (whole, &[][..]),
        [whole @ (b'0' | b'1'), b'.', decimals @ ..] if decimals.len() <= 3 => (whole, decimals),
        _ => return None,
    };
    let mut quality = u16::from(whole - b'0');
    for index in 0..3 {
        let digit = decimals.get(index).unwrap_or(&b'0');
        if !digit.is_ascii_digit() {
            return None;
        }
        quality = quality * 10 + u16::from(digit - b'0');
    }
    (quality <= 1000).then_some(quality)
}
