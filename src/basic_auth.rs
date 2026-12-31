use crate::{
    Base64, Context, Error, Next, Request, Response, Result, Status, constant_time_eq,
    middleware::BoxFuture,
};
use std::{fmt, sync::Arc};

/// The user name and the password from the header `Authorization` with the scheme `Basic`.
///
/// `{:?}` leaves out the password. That of a [`Request`] still shows the whole header, so do not log it.
///
/// ```
/// use hokuchi::{Method, Request};
///
/// let mut request = Request::new(Method::Get, "/")?;
/// request.headers.set("authorization", "Basic bWlvOnNlY3JldA==")?;
/// let login = request.basic_credentials().expect("credentials");
/// assert_eq!((&*login.username, &*login.password), ("mio", "secret"));
/// # Ok::<(), hokuchi::Error>(())
/// ```
#[derive(Clone, Eq, PartialEq)]
pub struct BasicCredentials {
    /// The user name. It never has a `:`.
    pub username: String,
    /// The password.
    pub password: String,
}

impl fmt::Debug for BasicCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BasicCredentials")
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

impl Request {
    /// Returns the user name and the password that the client sent, without a check.
    ///
    /// It is `None` without the header `Authorization`, with more than one, with another scheme, and if the
    /// text is not base64, not UTF-8, or has no `:`.
    pub fn basic_credentials(&self) -> Option<BasicCredentials> {
        let text = Base64::Standard.decode(self.authorization("basic")?).ok()?;
        let text = String::from_utf8(text).ok()?;
        let (username, password) = text.split_once(':')?;
        Some(BasicCredentials {
            username: username.into(),
            password: password.into(),
        })
    }

    /// Returns what follows the scheme in the header `Authorization`, or `None` for another scheme. The
    /// scheme has small letters here, but the client can write it in any way.
    ///
    /// With several headers it is `None` too, because a proxy could read another one than hokuchi.
    pub(crate) fn authorization(&self, scheme: &str) -> Option<&[u8]> {
        let mut values = self.headers.get_all("authorization");
        let (Some(value), None) = (values.next(), values.next()) else {
            return None;
        };
        let (given, rest) = value.split_at_checked(scheme.len())?;
        let is_whole = rest.first().is_none_or(|byte| *byte == b' ');
        (is_whole && given.eq_ignore_ascii_case(scheme.as_bytes())).then(|| rest.trim_ascii())
    }
}

/// Creates a middleware that asks for a user name and a password, and lets only these users pass.
///
/// Without the right ones, the client gets the status 401 and the header `WWW-Authenticate`, and a browser
/// then asks the user. The `realm` names the area that the password is for, and some browsers show it. The
/// refusal is an [`Error::http`], so a handler of [`App::on_error`](crate::App::on_error) can answer it.
/// Keep the header of its response, see [`Error::with_response`]. With a character in the realm that no
/// header can have, such as a line break, the client gets the status 500 instead.
///
/// Every request contains the password in clear text, so use this only with HTTPS. The comparison takes the
/// same time wherever a guess is wrong, but it can show how long the names and passwords are.
///
/// An empty password in the list is a password too: everybody who knows the name can pass. So check that the
/// environment variable is not empty, for example.
///
/// ```
/// use hokuchi::{App, basic_auth};
///
/// fn create_app(password: &str) -> App {
///     let mut app = App::new();
///     app.middleware("/admin/*", basic_auth("Admin", &[("mio", password)]));
///     app.get("/admin/users", async |c| c.text("Users"));
///     app
/// }
/// ```
///
/// [`basic_auth_with`] checks the password with a function instead.
pub fn basic_auth<S, V>(
    realm: &str,
    users: &[(&str, &str)],
) -> impl Fn(Context<S, V>, Next<S, V>) -> BoxFuture + Clone + use<S, V>
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    let users: Vec<(String, String)> = users
        .iter()
        .map(|&(name, password)| (name.into(), password.into()))
        .collect();
    basic_auth_with(realm, move |context, login: BasicCredentials| {
        // Each user takes the same time, so the time does not show which names exist.
        let is_right = users.iter().fold(false, |found, (name, password)| {
            let is_name = constant_time_eq(name, &login.username);
            found | (is_name & constant_time_eq(password, &login.password))
        });
        std::future::ready(Ok(is_right.then_some(context)))
    })
}

/// Creates a middleware like [`basic_auth`] that asks a function if the password is right.
///
/// The function returns the context to let the request pass, and `None` to refuse it. It can put the user into
/// [`Context::vars`] for the handler. It should do that only if it accepts the password, because
/// [`some`](crate::some) keeps the value for its next part. An error of the function is the error of the request.
///
/// ```
/// use hokuchi::{App, AppOptions, BasicCredentials, Context, basic_auth_with, constant_time_eq};
///
/// #[derive(Default)]
/// struct User {
///     name: String,
/// }
///
/// // This can ask a database, for example.
/// async fn is_right(login: &BasicCredentials, password: &str) -> bool {
///     // Both comparisons always run, so the time does not show which names exist.
///     constant_time_eq(&login.username, "mio") & constant_time_eq(&login.password, password)
/// }
///
/// fn create_app(password: String) -> App<String, User> {
///     let mut app = App::<String, User>::with_state(password, AppOptions::default());
///     app.middleware("*", basic_auth_with("Notes", async |mut c: Context<String, User>, login| {
///         if !is_right(&login, c.state()).await {
///             return Ok(None);
///         }
///         c.vars.name = login.username;
///         Ok(Some(c))
///     }));
///     app.get("/", async |c| c.text(format!("The notes of {}", c.vars.name)));
///     app
/// }
/// ```
pub fn basic_auth_with<S, V, F, R>(
    realm: &str,
    check: F,
) -> impl Fn(Context<S, V>, Next<S, V>) -> BoxFuture + Clone + use<S, V, F, R>
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
    F: Fn(Context<S, V>, BasicCredentials) -> R + Send + Sync + 'static,
    R: Future<Output = Result<Option<Context<S, V>>>> + Send + 'static,
{
    // The charset tells browsers to send UTF-8.
    let challenge = format!("Basic realm={}, charset=\"UTF-8\"", quote(realm));
    let shared = Arc::new((check, challenge));
    move |context, next| {
        let shared = Arc::clone(&shared);
        Box::pin(async move {
            let (check, challenge) = &*shared;
            if let Some(login) = context.request().basic_credentials()
                && let Some(context) = check(context, login).await?
            {
                return Ok(next.run(context).await);
            }
            Err(refuse(Status::UNAUTHORIZED, challenge))
        })
    }
}

/// Creates the error for a client that has no access, with the header `WWW-Authenticate`. If the app chose
/// a realm that no header can have, this is the error instead.
pub(crate) fn refuse(status: Status, challenge: &str) -> Error {
    let mut response = Response::text(status.reason());
    match response.headers.set("www-authenticate", challenge) {
        Ok(()) => Error::http(status, status.reason()).with_response(response),
        Err(error) => error.into(),
    }
}

/// Writes a text between quotes, as a parameter of a header has it.
pub(crate) fn quote(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}
