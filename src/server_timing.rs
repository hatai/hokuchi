use crate::{Context, Next, Result, headers::is_name};
use std::{
    fmt::Write as _,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

/// The steps of a request, as the value of the header.
#[derive(Clone, Default)]
pub(crate) struct Timings(Arc<Mutex<String>>);

impl Timings {
    pub(crate) fn add(&self, name: &str, time: Duration) {
        let name: String = name
            .chars()
            .map(|c| {
                if c.is_ascii() && is_name(&[c as u8]) {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let name = if name.is_empty() { "_" } else { &name };
        let mut value = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let separator = if value.is_empty() { "" } else { ", " };
        let (millis, micros) = (time.as_millis(), time.subsec_micros() % 1000);
        write!(value, "{separator}{name};dur={millis}.{micros:03}")
            .expect("a string takes every text");
    }
}

/// A middleware that tells the client how long the steps of a request took, in the header
/// `server-timing`. The developer tools of browsers show them.
///
/// [`Context::add_timing`] adds a step. The last step is `total`, the time until the response was ready.
///
/// Everyone can read these times, and they can tell an attacker what the server does. Leave the
/// middleware out in production, or add it only below a path that is not public. `add_timing` then does
/// nothing.
///
/// ```
/// use hokuchi::{App, server_timing};
/// use std::time::Instant;
///
/// let mut app = App::new();
/// if cfg!(debug_assertions) {
///     app.middleware("*", server_timing);
/// }
/// app.get("/", async |c| {
///     let start = Instant::now();
///     let users = 3; // A query to a database, for example.
///     c.add_timing("db", start.elapsed());
///     c.text(format!("{users} users"))
/// });
/// ```
pub async fn server_timing<S, V>(mut context: Context<S, V>, next: Next<S, V>) -> Result
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    let Some(timings) = context.start_timings() else {
        // The middleware runs twice, and the outer one adds the header.
        return Ok(next.run(context).await);
    };
    let start = Instant::now();
    let mut response = next.run(context).await;
    timings.add("total", start.elapsed());
    let value = timings.0.lock().unwrap_or_else(PoisonError::into_inner);
    response.headers.append("server-timing", &*value)?;
    drop(value);
    Ok(response)
}
