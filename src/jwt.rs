//! JSON Web Tokens with an HMAC, as RFC 7519 and RFC 7515 define them.

use crate::{
    Base64, FromJson, HmacSha256, HmacSha384, HmacSha512, InvalidJson, Json, ToJson, from_json,
    to_json,
};
use std::{error::Error, fmt};

/// A secret key that signs and checks JSON Web Tokens (JWT) with one algorithm.
///
/// The claims of a token are JSON. The signature shows that somebody with the key wrote them, but it does not
/// hide them: everybody who has the token can read it.
///
/// The key decides the algorithm. So a token cannot choose another one, and a token without a signature
/// (`"alg": "none"`) is never valid.
///
/// The secret must be random, for example from `openssl rand -hex 32`. Do not use a password: who has one
/// token can try many passwords in a short time. Nobody has audited this code for security.
///
/// ```
/// use hokuchi::{InvalidJwt, JwtKey, json_object};
///
/// struct Claims {
///     sub: String,
/// }
///
/// json_object!(Claims { sub });
///
/// let key = JwtKey::hs256("only an example, use a random one")?;
/// let token = key.sign(&Claims { sub: "mio".into() });
///
/// let claims: Claims = key.verify_signature(&token)?;
/// assert_eq!(claims.sub, "mio");
///
/// let other = JwtKey::hs256("another key, which is not random")?;
/// let result = other.verify_signature::<Claims>(&token);
/// assert_eq!(result.err(), Some(InvalidJwt::Signature));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone)]
pub struct JwtKey(Hmac);

/// The HMAC has taken in the secret already, so a token does not hash it again.
#[derive(Clone)]
enum Hmac {
    Sha256(HmacSha256),
    Sha384(HmacSha384),
    Sha512(HmacSha512),
}

impl JwtKey {
    /// Creates a key for the algorithm HS256, the usual choice. The secret needs at least 32 bytes.
    pub fn hs256(secret: impl AsRef<[u8]>) -> Result<Self, InvalidJwtKey> {
        let secret = long_enough(secret.as_ref(), 32)?;
        Ok(Self(Hmac::Sha256(HmacSha256::new(secret))))
    }

    /// Creates a key for the algorithm HS384. The secret needs at least 48 bytes.
    pub fn hs384(secret: impl AsRef<[u8]>) -> Result<Self, InvalidJwtKey> {
        let secret = long_enough(secret.as_ref(), 48)?;
        Ok(Self(Hmac::Sha384(HmacSha384::new(secret))))
    }

    /// Creates a key for the algorithm HS512. The secret needs at least 64 bytes.
    pub fn hs512(secret: impl AsRef<[u8]>) -> Result<Self, InvalidJwtKey> {
        let secret = long_enough(secret.as_ref(), 64)?;
        Ok(Self(Hmac::Sha512(HmacSha512::new(secret))))
    }

    /// Returns the name of the algorithm, such as `HS256`.
    pub fn algorithm(&self) -> &'static str {
        match self.0 {
            Hmac::Sha256(_) => "HS256",
            Hmac::Sha384(_) => "HS384",
            Hmac::Sha512(_) => "HS512",
        }
    }

    /// Creates a token with these claims, which must become a JSON object.
    pub fn sign<T: ToJson + ?Sized>(&self, claims: &T) -> String {
        let header = format!("{{\"alg\":\"{}\",\"typ\":\"JWT\"}}", self.algorithm());
        let mut token = Base64::UrlNoPad.encode(header);
        token.push('.');
        token += &Base64::UrlNoPad.encode(to_json(claims));
        let signature = self.0.sign(&token);
        token.push('.');
        token + &signature
    }

    /// Returns the claims of a token if this key has signed it.
    ///
    /// This checks nothing else. In particular, it also accepts a token that has expired. [`JwtRules::verify`](crate::JwtRules::verify) checks that too.
    pub fn verify_signature<T: FromJson>(&self, token: &str) -> Result<T, InvalidJwt> {
        from_json(self.open(token)?).map_err(InvalidJwt::Claims)
    }

    /// Returns the claims of a token as JSON if this key has signed it.
    pub(crate) fn open(&self, token: &str) -> Result<Vec<u8>, InvalidJwt> {
        let (signed, signature) = token.rsplit_once('.').ok_or(InvalidJwt::Syntax)?;
        let (header, claims) = signed.split_once('.').ok_or(InvalidJwt::Syntax)?;
        if claims.contains('.') {
            return Err(InvalidJwt::Syntax);
        }
        self.check_header(&decode(header)?)?;
        if !self.0.verify(signed, &decode(signature)?) {
            return Err(InvalidJwt::Signature);
        }
        decode(claims)
    }

    fn check_header(&self, header: &[u8]) -> Result<(), InvalidJwt> {
        let header = Json::parse(header).map_err(|_| InvalidJwt::Syntax)?;
        if header.get("alg").and_then(Json::as_str) != Some(self.algorithm()) {
            return Err(InvalidJwt::Algorithm);
        }
        // `crit` lists extensions that the reader must know, and hokuchi knows none.
        if header.get("crit").is_some() || header.get("typ").is_some_and(|name| !is_jwt(name)) {
            return Err(InvalidJwt::Header);
        }
        Ok(())
    }
}

impl fmt::Debug for JwtKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("JwtKey").field(&self.algorithm()).finish()
    }
}

impl Hmac {
    fn sign(&self, text: &str) -> String {
        macro_rules! sign {
            ($hmac:expr) => {{
                let mut hmac = $hmac.clone();
                hmac.update(text);
                Base64::UrlNoPad.encode(hmac.finish())
            }};
        }
        match self {
            Self::Sha256(hmac) => sign!(hmac),
            Self::Sha384(hmac) => sign!(hmac),
            Self::Sha512(hmac) => sign!(hmac),
        }
    }

    fn verify(&self, text: &str, signature: &[u8]) -> bool {
        macro_rules! verify {
            ($hmac:expr) => {{
                let mut hmac = $hmac.clone();
                hmac.update(text);
                hmac.verify(signature)
            }};
        }
        match self {
            Self::Sha256(hmac) => verify!(hmac),
            Self::Sha384(hmac) => verify!(hmac),
            Self::Sha512(hmac) => verify!(hmac),
        }
    }
}

/// RFC 7518 demands a secret that is at least as long as the hash. This also refuses an empty one, such as
/// from an environment variable that is not set.
fn long_enough(secret: &[u8], len: usize) -> Result<&[u8], InvalidJwtKey> {
    (secret.len() >= len).then_some(secret).ok_or(InvalidJwtKey)
}

fn decode(part: &str) -> Result<Vec<u8>, InvalidJwt> {
    Base64::UrlNoPad
        .decode(part)
        .map_err(|_| InvalidJwt::Syntax)
}

/// The type is a media type, which can go without `application/`.
fn is_jwt(name: &Json) -> bool {
    let name = name.as_str().unwrap_or_default();
    name.eq_ignore_ascii_case("JWT") || name.eq_ignore_ascii_case("application/jwt")
}

/// The error for a secret that is too short for the algorithm of a [`JwtKey`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidJwtKey;

impl fmt::Display for InvalidJwtKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the secret of a JWT key is too short")
    }
}

impl Error for InvalidJwtKey {}

/// The error for a token that is not valid.
///
/// Tell the client only that the token is wrong, and not why.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InvalidJwt {
    /// The text is not three parts in base64, or the first part is not JSON.
    Syntax,
    /// The token names another algorithm than the key has.
    Algorithm,
    /// The token has another type (`typ`) than `JWT`, or it needs an extension (`crit`).
    Header,
    /// Another key has signed the token, or somebody has changed it.
    Signature,
    /// The claims do not fit the type to read.
    Claims(InvalidJson),
    /// The token has expired, or it does not say when it does (`exp`).
    Expired,
    /// The token is not valid yet (`nbf`).
    NotYetValid,
    /// Another issuer than [`JwtRules::issuer`](crate::JwtRules::issuer) has made the token (`iss`).
    Issuer,
    /// The token is for others than [`JwtRules::audience`](crate::JwtRules::audience) (`aud`).
    Audience,
}

impl fmt::Display for InvalidJwt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid JWT: ")?;
        match self {
            Self::Syntax => f.write_str("wrong syntax"),
            Self::Algorithm => f.write_str("wrong algorithm"),
            Self::Header => f.write_str("unknown type or extension"),
            Self::Signature => f.write_str("wrong signature"),
            Self::Claims(error) => write!(f, "wrong claims, {error}"),
            Self::Expired => f.write_str("expired"),
            Self::NotYetValid => f.write_str("not valid yet"),
            Self::Issuer => f.write_str("wrong issuer"),
            Self::Audience => f.write_str("wrong audience"),
        }
    }
}

impl Error for InvalidJwt {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Claims(error) => Some(error),
            _ => None,
        }
    }
}
