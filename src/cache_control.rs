use std::fmt;

/// The header `Cache-Control`, which says how long browsers and proxies can use a response again.
///
/// The default says nothing, and its text is empty.
///
/// ```
/// use hokuchi::{CacheControl, Response};
///
/// let cache = CacheControl { public: true, max_age: Some(3600), ..CacheControl::default() };
/// let mut response = Response::text("Hello");
/// response.headers.set("cache-control", &cache.to_string())?;
/// assert_eq!(response.headers.get("cache-control"), Some(&b"public, max-age=3600"[..]));
/// # Ok::<(), hokuchi::InvalidHeader>(())
/// ```
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CacheControl {
    /// Only the browser of the user can store the response, and no cache that several users share.
    pub private: bool,
    /// A shared cache can store the response, also if the request had the header `Authorization`.
    pub public: bool,
    /// No cache can store the response.
    pub no_store: bool,
    /// A cache can store the response, but asks the server each time whether it is still right.
    pub no_cache: bool,
    /// A cache cannot use an old response, also if it does not reach the server.
    pub must_revalidate: bool,
    /// The content at this path never changes, so a browser does not ask again when the user reloads the page.
    pub immutable: bool,
    /// For how many seconds the response is new enough.
    pub max_age: Option<u64>,
    /// The same as `max_age`, but only for shared caches.
    pub shared_max_age: Option<u64>,
    /// For how many seconds after that a cache can use the old response while it asks for a new one.
    pub stale_while_revalidate: Option<u64>,
}

impl CacheControl {
    /// For a file whose name changes with its content, such as `app-3f2a.js`. A cache keeps it for a year.
    /// Without `public`, a shared cache does not keep the answer to a request with `Authorization`.
    pub const FOREVER: Self = Self {
        immutable: true,
        max_age: Some(31_536_000),
        ..Self::NOTHING
    };
    /// For a file whose name stays, such as `index.html`. With an `ETag`, a client that has the file only gets the
    /// status 304.
    pub const ALWAYS_ASK: Self = Self {
        no_cache: true,
        ..Self::NOTHING
    };
    /// `Default::default` is not `const`.
    const NOTHING: Self = Self {
        private: false,
        public: false,
        no_store: false,
        no_cache: false,
        must_revalidate: false,
        immutable: false,
        max_age: None,
        shared_max_age: None,
        stale_while_revalidate: None,
    };
}

impl fmt::Display for CacheControl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let flags = [
            (self.private, "private"),
            (self.public, "public"),
            (self.no_store, "no-store"),
            (self.no_cache, "no-cache"),
            (self.must_revalidate, "must-revalidate"),
            (self.immutable, "immutable"),
        ];
        let times = [
            (self.max_age, "max-age"),
            (self.shared_max_age, "s-maxage"),
            (self.stale_while_revalidate, "stale-while-revalidate"),
        ];
        let mut separator = "";
        for (_, name) in flags.iter().filter(|(is_set, _)| *is_set) {
            write!(f, "{separator}{name}")?;
            separator = ", ";
        }
        for (seconds, name) in times {
            if let Some(seconds) = seconds {
                write!(f, "{separator}{name}={seconds}")?;
                separator = ", ";
            }
        }
        Ok(())
    }
}
