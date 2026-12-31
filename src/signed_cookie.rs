use crate::{Base64, Cookie, HmacSha256, InvalidCookie, Request, Response, headers::is_name};
use std::{error::Error, fmt};

/// The bytes of a tag, because a shorter key would be easier to guess than the tag.
const MIN_KEY_BYTES: usize = 32;

/// The `.` after the value, and the 32 bytes of the tag in base64.
const SIGNATURE_CHARS: usize = 44;

/// The secret keys that sign cookies, for [`Response::set_signed_cookie`] and
/// [`Request::signed_cookie`].
///
/// A signature shows that the client has not changed the value. It does not hide the value, so the
/// client can read it. It also does not expire. Everybody who gets the cookie can send it until you
/// remove the key.
///
/// Create the keys once, and keep them in the state of the app:
///
/// ```
/// use hokuchi::{App, AppOptions, Cookie, CookieKeys, SameSite};
///
/// struct State {
///     keys: CookieKeys,
/// }
///
/// // Read the key from the configuration of the server, and not from the source code.
/// let keys = CookieKeys::new("only an example of a key, not a secret")?;
/// let mut app: App<State> = App::with_state(State { keys }, AppOptions::default());
/// app.get("/", async |c| {
///     let user = c.request().signed_cookie("__Host-user", &c.state().keys);
///     c.text(user.unwrap_or("nobody"))
/// });
/// app.post("/login", async |c| {
///     let mut cookie = Cookie::new("__Host-user", "42");
///     cookie.secure = true;
///     cookie.http_only = true;
///     cookie.same_site = Some(SameSite::Lax);
///     let mut response = c.text("Welcome")?;
///     response.set_signed_cookie(&cookie, &c.state().keys)?;
///     Ok(response)
/// });
/// # Ok::<(), hokuchi::ShortCookieKey>(())
/// ```
#[derive(Clone)]
pub struct CookieKeys {
    /// Each one has taken in its key and no data. The first one signs.
    keys: Vec<HmacSha256>,
}

impl CookieKeys {
    /// Takes the key that signs new cookies. It must be random and secret, and have at least 32 bytes.
    pub fn new(key: impl AsRef<[u8]>) -> Result<Self, ShortCookieKey> {
        let mut keys = Self { keys: Vec::new() };
        keys.accept(key)?;
        Ok(keys)
    }

    /// Also accepts the cookies that an older key signed. New cookies do not use it.
    ///
    /// To replace a key without logging everyone out, pass the new key to [`new`](Self::new) and the old
    /// one to this method. Remove the old one when its cookies have expired. If somebody has stolen the old
    /// key, remove it at once.
    pub fn accept(&mut self, old_key: impl AsRef<[u8]>) -> Result<(), ShortCookieKey> {
        let key = old_key.as_ref();
        if key.len() < MIN_KEY_BYTES {
            return Err(ShortCookieKey);
        }
        self.keys.push(HmacSha256::new(key));
        Ok(())
    }

    /// Returns the value, a `.`, and the tag in base64.
    fn sign(&self, name: &str, value: &str) -> String {
        let tag = add_cookie(&self.keys[0], name, value).finish();
        format!("{value}.{}", Base64::UrlNoPad.encode(tag))
    }

    /// Returns the value if one of the keys signed it for this name.
    fn verify<'a>(&self, name: &str, signed: &'a str) -> Option<&'a str> {
        let (value, tag) = signed.split_at_checked(signed.len().checked_sub(SIGNATURE_CHARS)?)?;
        let tag = Base64::UrlNoPad.decode(tag.strip_prefix('.')?).ok()?;
        let mut keys = self.keys.iter();
        keys.any(|key| add_cookie(key, name, value).verify(&tag))
            .then_some(value)
    }
}

/// The name is a part of the data, so the tag fits no other cookie. A valid name has no `=`, so two
/// different cookies never give the same data.
fn add_cookie(key: &HmacSha256, name: &str, value: &str) -> HmacSha256 {
    let mut hmac = key.clone();
    for part in [name, "=", value] {
        hmac.update(part);
    }
    hmac
}

impl Response {
    /// Adds a `Set-Cookie` header with a signature after the value. An error changes nothing.
    ///
    /// The client can read the value, but [`Request::signed_cookie`] notices a change. The signature covers
    /// the name and the value, but not the attributes. It adds 44 characters to the value.
    ///
    /// [`delete_cookie`](Self::delete_cookie) also deletes a signed cookie.
    pub fn set_signed_cookie(
        &mut self,
        cookie: &Cookie,
        keys: &CookieKeys,
    ) -> Result<(), InvalidCookie> {
        self.set_cookie(&Cookie {
            value: keys.sign(&cookie.name, &cookie.value),
            ..cookie.clone()
        })
    }
}

impl Request {
    /// Returns the value of a cookie from [`Response::set_signed_cookie`], without the signature.
    ///
    /// It is `None` if the cookie is missing, if the client changed the value, if the value belongs to
    /// a cookie with another name, or if none of the keys signed it. If the browser sends several cookies with
    /// the name, this returns the first one with a valid signature.
    pub fn signed_cookie(&self, name: &str, keys: &CookieKeys) -> Option<&str> {
        if !is_name(name.as_bytes()) {
            return None;
        }
        self.cookies(name)
            .find_map(|signed| keys.verify(name, signed))
    }
}

/// The error for a key with fewer than 32 bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ShortCookieKey;

impl fmt::Display for ShortCookieKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a key for cookies needs at least 32 bytes")
    }
}

impl Error for ShortCookieKey {}
