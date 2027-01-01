use crate::{
    Context, Error, Next, Request, Result, Status,
    basic_auth::{quote, refuse},
    constant_time_eq,
    middleware::BoxFuture,
};
use std::sync::Arc;

/// What a request has in the header `Authorization`, for the scheme `Bearer`.
enum Bearer<'a> {
    Missing,
    Malformed,
    Token(&'a str),
}

fn bearer(request: &Request) -> Bearer<'_> {
    let Some(token) = request.authorization("bearer") else {
        return Bearer::Missing;
    };
    let end = token.iter().rposition(|byte| *byte != b'=');
    let is_valid = end.is_some_and(|end| {
        let mut bytes = token[..=end].iter();
        bytes.all(|byte| byte.is_ascii_alphanumeric() || b"-._~+/".contains(byte))
    });
    match str::from_utf8(token) {
        Ok(token) if is_valid => Bearer::Token(token),
        _ => Bearer::Malformed,
    }
}

/// Creates a middleware that lets only requests with one of these tokens pass, as RFC 6750 describes.
///
/// The client sends the token in the header `Authorization: Bearer TOKEN`. Otherwise it gets the header
/// `WWW-Authenticate` with the reason:
///
/// | Request | Status | `error` |
/// | --- | --- | --- |
/// | No token, or another scheme | 401 | None |
/// | An empty token, or a text that cannot be one | 400 | `invalid_request` |
/// | A wrong token | 401 | `invalid_token` |
///
/// A token can only have letters, digits, `-`, `.`, `_`, `~`, `+` and `/`, and `=` at its end. One with
/// other characters never matches.
///
/// The refusal is an [`Error::http`], so a handler of [`App::on_error`](crate::App::on_error) can answer it.
/// Keep the header of its response, see [`Error::with_response`]. With a character in the realm that no
/// header can have, such as a line break, the client gets the status 500 instead.
///
/// Everybody who reads a request can use its token, so use this only with HTTPS. The comparison takes the
/// same time wherever a guess is wrong, but it can show how long the tokens are.
///
/// ```
/// use hokuchi::{App, bearer_auth};
///
/// fn create_app(token: &str) -> App {
///     let mut app = App::new();
///     app.middleware("/api/*", bearer_auth("API", &[token]));
///     app.get("/api/users", async |c| c.text("Users"));
///     app
/// }
/// ```
///
/// [`bearer_auth_with`] checks the token with a function instead.
pub fn bearer_auth<S, V>(
    realm: &str,
    tokens: &[&str],
) -> impl Fn(Context<S, V>, Next<S, V>) -> BoxFuture + Clone + use<S, V>
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    let tokens: Vec<String> = tokens.iter().map(|&token| token.into()).collect();
    bearer_auth_with(realm, move |context, given: String| {
        let is_right = tokens.iter().fold(false, |found, token| {
            found | constant_time_eq(token, &given)
        });
        std::future::ready(Ok(is_right.then_some(context)))
    })
}

/// Creates a middleware like [`bearer_auth`] that asks a function if the token is right.
///
/// The function returns the context to let the request pass, and `None` to refuse the token. It can put the
/// user into [`Context::vars`] for the handler. It should do that only if it accepts the token, because
/// [`some`](crate::some) keeps the value for its next part. An error of the function is the error of the request. For a
/// token that is valid, but not for this request, return [`insufficient_scope`].
///
/// ```
/// use hokuchi::{App, AppOptions, Context, Method, bearer_auth_with, constant_time_eq, insufficient_scope};
///
/// #[derive(Default)]
/// struct User {
///     name: String,
/// }
///
/// // This can ask a database, for example.
/// async fn find_user(given: &str, token: &str) -> Option<String> {
///     constant_time_eq(given, token).then(|| "mio".into())
/// }
///
/// fn create_app(token: String) -> App<String, User> {
///     let mut app = App::<String, User>::with_state(token, AppOptions::default());
///     app.middleware("*", bearer_auth_with("API", async |mut c: Context<String, User>, given| {
///         let Some(name) = find_user(&given, c.state()).await else {
///             return Ok(None);
///         };
///         if c.request().method != Method::Get && name != "admin" {
///             return Err(insufficient_scope("API", "write"));
///         }
///         c.vars.name = name;
///         Ok(Some(c))
///     }));
///     app.get("/", async |c| c.text(format!("Hello, {}!", c.vars.name)));
///     app
/// }
/// ```
pub fn bearer_auth_with<S, V, F, R>(
    realm: &str,
    check: F,
) -> impl Fn(Context<S, V>, Next<S, V>) -> BoxFuture + Clone + use<S, V, F, R>
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
    F: Fn(Context<S, V>, String) -> R + Send + Sync + 'static,
    R: Future<Output = Result<Option<Context<S, V>>>> + Send + 'static,
{
    let shared = Arc::new((check, format!("Bearer realm={}", quote(realm))));
    move |context, next| {
        let shared = Arc::clone(&shared);
        Box::pin(async move {
            let (check, challenge) = &*shared;
            let token = match bearer(context.request()) {
                Bearer::Token(token) => token.to_owned(),
                Bearer::Missing => return Err(refuse(Status::UNAUTHORIZED, challenge)),
                Bearer::Malformed => {
                    let challenge = format!("{challenge}, error=\"invalid_request\"");
                    return Err(refuse(Status::BAD_REQUEST, &challenge));
                }
            };
            if let Some(context) = check(context, token).await? {
                return Ok(next.run(context).await);
            }
            let challenge = format!("{challenge}, error=\"invalid_token\"");
            Err(refuse(Status::UNAUTHORIZED, &challenge))
        })
    }
}

/// Creates the error for a valid token that does not allow this request, with the status 403.
///
/// The header `WWW-Authenticate` has the error `insufficient_scope` and the scope that a token needs, such as
/// `read write`. [`bearer_auth_with`] shows an example.
pub fn insufficient_scope(realm: &str, scope: &str) -> Error {
    let (realm, scope) = (quote(realm), quote(scope));
    let challenge = format!("Bearer realm={realm}, error=\"insufficient_scope\", scope={scope}");
    refuse(Status::FORBIDDEN, &challenge)
}
