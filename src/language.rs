use crate::{
    Accept, Context, Next, Request, Result, accept::add_vary, percent::decode, router::segment_at,
};

/// Where [`detect_language`] looks for the language of a client.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LanguageSource<'a> {
    /// The part of the path with this index, such as 0 for `ja` in `/ja/about`.
    Path(usize),
    /// The query parameter with this name, such as `lang` in `/about?lang=ja`.
    Query(&'a str),
    /// The cookie with this name.
    Cookie(&'a str),
    /// The header `Accept-Language`, which [`Accept::languages`] describes.
    Header,
}

/// A middleware that finds the language of a client, and passes it to `set`, which stores it for the
/// handler.
///
/// It takes the first source that has one of the `languages`. If none has, it takes the first language.
/// The path, the query and the cookie must have the whole name, such as `en-US`, in any case.
///
/// It adds `Cookie` or `Accept-Language` to `Vary` if it had to look there. A cache then keeps one
/// response for each language. The path and the query are part of the URL, so they need no `Vary`.
///
/// ```
/// use hokuchi::{App, AppOptions, LanguageSource, detect_language};
///
/// #[derive(Default)]
/// struct Vars {
///     language: &'static str,
/// }
///
/// let mut app = App::<(), Vars>::with_state((), AppOptions::default());
/// app.middleware("*", async |c, next| {
///     let sources = [LanguageSource::Query("lang"), LanguageSource::Header];
///     detect_language(c, next, &sources, &["en", "ja"], |vars, language| {
///         vars.language = language;
///     })
///     .await
/// });
/// app.get("/", async |c| match c.vars.language {
///     "ja" => c.text("こんにちは"),
///     _ => c.text("Hello"),
/// });
/// ```
pub async fn detect_language<'a, S, V>(
    mut context: Context<S, V>,
    next: Next<S, V>,
    sources: &[LanguageSource<'_>],
    languages: &[&'a str],
    set: impl FnOnce(&mut V, &'a str),
) -> Result
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    let request = context.request();
    let mut sources_left = sources.iter();
    let found = sources_left.find_map(|source| source.find(request, languages));
    let tried = &sources[..sources.len() - sources_left.len()];
    if let Some(language) = found.or(languages.first().copied()) {
        set(&mut context.vars, language);
    }
    let mut response = next.run(context).await;
    for header in tried.iter().filter_map(LanguageSource::header) {
        add_vary(&mut response, header);
    }
    Ok(response)
}

impl LanguageSource<'_> {
    fn find<'a>(&self, request: &Request, languages: &[&'a str]) -> Option<&'a str> {
        let named = |name: &str| {
            let mut languages = languages.iter().copied();
            languages.find(|language| language.eq_ignore_ascii_case(name))
        };
        match *self {
            Self::Path(index) => {
                let part = segment_at(&request.path()[1..], index)?;
                named(&decode(part, false))
            }
            Self::Query(name) => named(&request.query(name)?),
            Self::Cookie(name) => named(request.cookie(name)?),
            Self::Header => {
                let accept = Accept::languages(request);
                // Without the header, the client accepts every language, but a later source can know more.
                (!accept.is_empty()).then(|| accept.best(languages))?
            }
        }
    }

    /// Returns the request header that has the language.
    fn header(&self) -> Option<&'static str> {
        match self {
            Self::Path(_) | Self::Query(_) => None,
            Self::Cookie(_) => Some("cookie"),
            Self::Header => Some("accept-language"),
        }
    }
}
