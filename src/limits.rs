use crate::{Context, Error, Next, Status, middleware::BoxFuture};

/// Creates a middleware that refuses a request whose body has more than `max` bytes, with the status
/// 413. The handler then does not run.
///
/// It counts the bytes of the body, so it also works for a client that does not tell the length. The
/// server has read the whole body at this point, up to the limit of its own. So this middleware can make
/// the limit smaller for some paths, but not larger. It has no effect on the bodies of
/// [`App::stream_requests`](crate::App::stream_requests), which take their limit from
/// [`Context::collect`].
///
/// The refusal is an [`Error::http`], so a handler of [`App::on_error`](crate::App::on_error) can answer
/// it.
///
/// ```
/// use hokuchi::{App, body_limit};
///
/// let mut app = App::new();
/// app.middleware("/comments/*", body_limit(10_000));
/// app.post("/comments/new", async |c| c.text("Thanks"));
/// ```
pub fn body_limit<S, V>(max: usize) -> impl Fn(Context<S, V>, Next<S, V>) -> BoxFuture + Clone
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    move |context, next| {
        Box::pin(async move {
            if context.request().body.len() > max {
                let status = Status::CONTENT_TOO_LARGE;
                return Err(Error::http(status, "Content Too Large"));
            }
            Ok(next.run(context).await)
        })
    }
}

/// Creates a middleware that stops the rest when it takes longer than `limit`, and answers with the
/// status 504.
///
/// The future of the handler is dropped, so the handler ends at the `await` where it waits. A handler
/// that computes without an `await` cannot be stopped.
///
/// The answer is an [`Error::http`], so a handler of [`App::on_error`](crate::App::on_error) can replace
/// it.
///
/// It needs the runtime of hokuchi, which [`Server`](crate::Server) has. Elsewhere, a handler that waits
/// panics.
///
/// ```
/// use hokuchi::{App, Status, timeout};
/// use std::time::Duration;
///
/// let mut app = App::new();
/// app.middleware("/reports/*", timeout(Duration::from_secs(5)));
/// app.on_error(async |error, c| match error.status() {
///     Some(Status::GATEWAY_TIMEOUT) => c.text("The report takes too long. Try a shorter time."),
///     _ => Err(error),
/// });
/// ```
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub fn timeout<S, V>(
    limit: std::time::Duration,
) -> impl Fn(Context<S, V>, Next<S, V>) -> BoxFuture + Clone
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    move |context, next| {
        Box::pin(async move {
            let rest = hokuchi_runtime::timeout(limit, next.run(context));
            let gave_up = |_| Error::http(Status::GATEWAY_TIMEOUT, "Gateway Timeout");
            rest.await.map_err(gave_up)
        })
    }
}
