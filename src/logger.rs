use crate::{
    Context, Next, Result,
    log::{log, milliseconds},
};
use std::time::Instant;

/// A middleware that writes a line to stderr for each request, such as
/// `hokuchi: GET /users/7 200 0.042ms`.
///
/// The line has the method, the path, the status of the response, and the time until the response was
/// ready. It leaves out the query, because a query can contain secrets. It keeps the path, so do not put
/// secrets there.
///
/// Add it first, so that it also measures the other middleware.
///
/// ```
/// use hokuchi::{App, logger};
///
/// let mut app = App::new();
/// app.middleware("*", logger);
/// app.get("/", async |c| c.text("Hello"));
/// ```
pub async fn logger<S, V>(context: Context<S, V>, next: Next<S, V>) -> Result
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    let request = context.request();
    let text = format!("{} {}", request.method.as_str(), request.path());
    let start = Instant::now();
    let response = next.run(context).await;
    let time = milliseconds(start.elapsed());
    log(&format!("{text} {} {time}ms", response.status.code()));
    Ok(response)
}
