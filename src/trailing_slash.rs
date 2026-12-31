use crate::{Context, Method, Next, Request, Response, Result, Status};

/// A middleware that redirects `/users/` to `/users`, if `/users/` gets the status 404.
///
/// It answers a request with the method `GET` or `HEAD` that gets the status 404, also from a handler.
/// The redirect has the status 301 and keeps the query. It removes every `/` at the end.
///
/// The redirect never leads to another host. A browser takes a path that starts with `//` for a host, so
/// such a path keeps its status 404.
///
/// Use this or [`append_trailing_slash`], but not both. To answer both paths without a redirect, use the
/// option [`strict`](crate::AppOptions::strict).
///
/// ```
/// use hokuchi::{App, trim_trailing_slash};
///
/// let mut app = App::new();
/// app.middleware("*", trim_trailing_slash);
/// app.get("/users", async |c| c.text("All users"));
/// ```
pub async fn trim_trailing_slash<S, V>(context: Context<S, V>, next: Next<S, V>) -> Result
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    let path = context.request().path();
    let trimmed = path.trim_end_matches('/');
    let location = (trimmed != path).then(|| trimmed.to_owned());
    redirect_missing(location, context, next).await
}

/// A middleware that redirects `/users` to `/users/`, if `/users` gets the status 404.
///
/// It is the opposite of [`trim_trailing_slash`], and follows the same rules.
///
/// ```
/// use hokuchi::{App, append_trailing_slash};
///
/// let mut app = App::new();
/// app.middleware("*", append_trailing_slash);
/// app.get("/users/", async |c| c.text("All users"));
/// ```
pub async fn append_trailing_slash<S, V>(context: Context<S, V>, next: Next<S, V>) -> Result
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    let path = context.request().path();
    let location = (!path.ends_with('/')).then(|| format!("{path}/"));
    redirect_missing(location, context, next).await
}

/// Runs the rest, and replaces a 404 with a redirect to the path.
async fn redirect_missing<S, V>(
    path: Option<String>,
    context: Context<S, V>,
    next: Next<S, V>,
) -> Result
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    let request = context.request();
    let is_read = matches!(request.method, Method::Get | Method::Head);
    let path = path.filter(|path| is_read && is_on_this_host(path));
    let location = path.map(|path| with_query(path, request));
    let response = next.run(context).await;
    match location {
        Some(location) if response.status == Status::NOT_FOUND => redirect_to(&location),
        _ => Ok(response),
    }
}

/// Adds the query of the request to another path.
pub(crate) fn with_query(mut path: String, request: &Request) -> String {
    if let Some(query) = request.query_string() {
        path.push('?');
        path += query;
    }
    path
}

pub(crate) fn redirect_to(location: &str) -> Result {
    Ok(Response::redirect(location)?.with_status(Status::MOVED_PERMANENTLY))
}

/// Whether a browser takes the text for a path. It reads `\` as `/`, and `//` starts a host.
fn is_on_this_host(path: &str) -> bool {
    path.starts_with('/') && !path[1..].starts_with(['/', '\\'])
}
