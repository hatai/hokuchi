use crate::{Context, Error, Method, Next, Request, Status, middleware::BoxFuture};
use std::sync::Arc;

/// Creates a middleware that refuses requests that a page of another origin makes in the name of the user,
/// with the status 403. The handler then does not run.
///
/// Such a page can send a form to this app, and the browser adds the cookies of the user (CSRF). The
/// middleware compares where the request comes from with where it goes, so forms need no token. The pages of
/// `trusted_origins`, such as `https://admin.example.com`, can send requests too.
///
/// It only checks methods that can change something, such as `POST`. So a handler for `GET`, `HEAD`,
/// `OPTIONS`, `TRACE` or `QUERY` must change nothing.
///
/// 1. A request from a trusted origin is allowed.
/// 2. If the browser sends `Sec-Fetch-Site`, this must be `same-origin`, or `none` for a request that no
///    page made.
/// 3. Without it, the host in `Origin` must be the one in `Host`.
/// 4. A request with neither header is allowed. It does not come from a browser of the last years, and other
///    clients do not send the cookies of a user for a page.
///
/// A trusted page with `Referrer-Policy: no-referrer`, the default of
/// [`secure_headers`](crate::secure_headers()), sends `Origin: null` and is refused. Give it `strict-origin`.
/// Never trust the origin `null`, because every site can send it.
///
/// The refusal is an [`Error::http`], so a handler of [`App::on_error`](crate::App::on_error) can answer
/// it.
///
/// ```
/// use hokuchi::{App, csrf};
///
/// let mut app = App::new();
/// app.middleware("*", csrf(&["https://admin.example.com"]));
/// app.post("/posts", async |c| c.text("Created"));
/// ```
pub fn csrf<S, V>(
    trusted_origins: &[&str],
) -> impl Fn(Context<S, V>, Next<S, V>) -> BoxFuture + Clone + use<S, V>
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    let trusted: Arc<[String]> = trusted_origins
        .iter()
        .map(|&origin| origin.into())
        .collect();
    move |context, next| {
        let trusted = Arc::clone(&trusted);
        Box::pin(async move {
            if !is_allowed(context.request(), &trusted) {
                return Err(Error::http(Status::FORBIDDEN, "Forbidden"));
            }
            Ok(next.run(context).await)
        })
    }
}

fn is_allowed(request: &Request, trusted: &[String]) -> bool {
    use Method::{Get, Head, Options, Query, Trace};
    if matches!(request.method, Get | Head | Options | Trace | Query) {
        return true;
    }
    let origin = request.headers.get("origin");
    if origin.is_some_and(|origin| trusted.iter().any(|known| known.as_bytes() == origin)) {
        return true;
    }
    match (request.headers.get("sec-fetch-site"), origin) {
        (Some(site), _) => site == b"same-origin" || site == b"none",
        // Without a trusted proxy, the server does not know if the client uses HTTPS, so the scheme never counts.
        (None, Some(origin)) => {
            host_of(origin).is_some_and(|host| request.headers.get("host") == Some(host))
        }
        (None, None) => true,
    }
}

/// Returns the host and the port of an origin. The origin `null` has none.
fn host_of(origin: &[u8]) -> Option<&[u8]> {
    let schemes = [&b"https://"[..], b"http://"];
    schemes
        .iter()
        .find_map(|scheme| origin.strip_prefix(*scheme))
}
