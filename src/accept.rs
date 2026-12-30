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

/// How exactly a part of the header names an offer, the number of parameters that it asks for, and how
/// much the client likes the offer, in thousandths. The largest one decides.
type Fit = (usize, usize, Liking);

/// How much a client likes an offer, in thousandths, and whether the header accepts the offer directly. If
/// it has only `en-US`, `en` is a fallback, and loses to `en-US` although both have the same quality.
type Liking = (u16, bool);

/// The quality of a part of the header that names none.
const MAX_QUALITY: u16 = 1000;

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
    ///   another language in the header accepts it, such as `en`. Without the header, the client accepts
    ///   every language.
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
        let mut best_liking = (0, true);
        let mut unnamed = None;
        for offer in offers {
            match self.liking(offer.as_bytes()) {
                Some(liking) if liking > best_liking => {
                    best = Some(*offer);
                    best_liking = liking;
                }
                None if self.accepts_unnamed(offer) => unnamed = unnamed.or(Some(*offer)),
                _ => {}
            }
        }
        best.or(unnamed)
    }

    /// Adds the name of the header to `Vary`, unless it is there already.
    ///
    /// Do this for every response that depends on the choice. A cache could otherwise give it to a client
    /// that accepts something else.
    pub fn vary(&self, response: &mut Response) {
        add_vary(response, self.kind.header());
    }

    /// Returns whether the request has no such header, or an empty one.
    pub(crate) fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// Returns how much the client likes an offer, or `None` if no part of the header names it. The part
    /// that names it most exactly decides, so `text/html;q=0` refuses HTML although `*/*` allows it.
    fn liking(&self, offer: &[u8]) -> Option<Liking> {
        let ranges = split(&self.ranges, b',');
        let fits = ranges.filter_map(|range| self.kind.fit(range, offer));
        fits.max().map(|(_, _, liking)| liking)
    }

    /// Returns whether the client accepts an offer that no part of the header names.
    fn accepts_unnamed(&self, offer: &str) -> bool {
        match self.kind {
            Kind::Encodings => offer.eq_ignore_ascii_case("identity"),
            _ => self.is_empty(),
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

    /// Returns `None` if the range does not name the offer, or is invalid.
    fn fit(self, range: &[u8], offer: &[u8]) -> Option<Fit> {
        let mut parts = split(range, b';');
        // Only a media type has parameters.
        let mut offered = split(offer, b';');
        let (name, offered_name) = (parts.next()?, offered.next()?);
        let closeness = self.closeness(name, offered_name)?;
        let is_exact = offered_name.len() >= name.len();
        let mut params = 0;
        for param in parts {
            if let [b'q' | b'Q', b'=', quality @ ..] = param {
                let quality = parse_quality(quality)?;
                return Some((closeness, params, (quality, is_exact)));
            }
            if !param.is_empty() {
                if !offered.clone().any(|offered| is_same_param(offered, param)) {
                    return None;
                }
                params += 1;
            }
        }
        Some((closeness, params, (MAX_QUALITY, is_exact)))
    }

    /// Returns the length of the text that the range and the offer share, which is 0 for `*` and for a
    /// fallback. So the client likes `en` as much as the better one of `en-US` and `*`.
    fn closeness(self, range: &[u8], offer: &[u8]) -> Option<usize> {
        let any = match self {
            Self::Types => &b"*/*"[..],
            _ => b"*",
        };
        if range == any {
            return Some(0);
        }
        let class = range.strip_suffix(b"*").unwrap_or_default();
        let is_named = match self {
            Self::Types if class.ends_with(b"/") => {
                return has_prefix(offer, class).then_some(class.len());
            }
            Self::Languages if includes(offer, range) && offer.len() < range.len() => {
                return Some(0);
            }
            Self::Languages => includes(range, offer),
            _ => range.eq_ignore_ascii_case(offer),
        };
        is_named.then_some(range.len())
    }
}

/// Adds the name of a request header to `Vary`, unless it is there already.
pub(crate) fn add_vary(response: &mut Response, header: &str) {
    let name = header.as_bytes();
    let is_listed = response.headers.get_all("vary").any(|value| {
        split(value, b',').any(|listed| listed == b"*" || listed.eq_ignore_ascii_case(name))
    });
    if !is_listed {
        response.headers.push(b"vary".iter().copied(), name);
    }
}

/// Returns whether the second language is the first one or a variant of it, as `en-US` is of `en`.
fn includes(language: &[u8], other: &[u8]) -> bool {
    has_prefix(other, language) && matches!(other.get(language.len()), None | Some(b'-'))
}

fn has_prefix(text: &[u8], prefix: &[u8]) -> bool {
    let start = text.get(..prefix.len());
    start.is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// Splits at each separator that is not in double quotes, and removes the blanks around each part. In the
/// quotes, a `\` escapes the next character.
fn split(text: &[u8], separator: u8) -> impl Iterator<Item = &[u8]> + Clone {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let text = rest?;
        let end = find_unquoted(text, separator);
        rest = text.get(end + 1..);
        Some(text[..end].trim_ascii())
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

/// Compares two parameters. The quotes around a value make no difference, as in `charset="utf-8"`. Upper and
/// lower case make none either. RFC 9110 leaves that to each parameter, and a client gains nothing if a type is
/// refused for it.
fn is_same_param(param: &[u8], other: &[u8]) -> bool {
    let [param, other] =
        [param, other].map(|text| unquote(text).map(|byte| byte.to_ascii_lowercase()));
    param.eq(other)
}

fn unquote(text: &[u8]) -> impl Iterator<Item = u8> {
    let mut is_quoted = false;
    let mut bytes = text.iter().copied();
    std::iter::from_fn(move || {
        loop {
            match bytes.next()? {
                b'"' => is_quoted = !is_quoted,
                b'\\' if is_quoted => return bytes.next(),
                byte => return Some(byte),
            }
        }
    })
}

/// Parses a number from 0 to 1 with up to three decimals, in thousandths.
fn parse_quality(text: &[u8]) -> Option<u16> {
    let (whole, decimals) = match text {
        [whole] => (whole, &[][..]),
        [whole, b'.', decimals @ ..] if decimals.len() <= 3 => (whole, decimals),
        _ => return None,
    };
    let mut quality = 0;
    for digit in [whole].into_iter().chain(decimals).chain(b"000").take(4) {
        if !digit.is_ascii_digit() {
            return None;
        }
        quality = quality * 10 + u16::from(digit - b'0');
    }
    (quality <= MAX_QUALITY).then_some(quality)
}
