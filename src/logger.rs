use crate::{Context, LogLevel, LogValue, Next, Result, log::TARGET};
use std::time::Instant;

/// A middleware that adds a record to the log for each request, such as
/// `info hokuchi request method=GET path=/users/7 status=200 duration_ms=0.042`.
///
/// The field `duration_ms` is the time until the response was ready. The record leaves out the query,
/// because a query can contain secrets. It keeps the path, so do not put secrets there. It also has the
/// ID from the middleware [`request_id`](crate::request_id()).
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
    let (method, path) = (request.method, request.path().to_owned());
    let log = context.log_handle();
    let start = Instant::now();
    let response = next.run(context).await;
    let time = start.elapsed().as_micros() as f64 / 1000.0;
    let fields = [
        ("method", LogValue::from(method.as_str())),
        ("path", path.into()),
        ("status", response.status.code().into()),
        ("duration_ms", time.into()),
    ];
    log.log(LogLevel::Info, TARGET, "request", &fields);
    Ok(response)
}
