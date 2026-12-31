use crate::{
    Context, Error, LogHandle, Method, Response, Result, Status, context::Kept, router::Param,
};
use std::{fmt, pin::Pin, sync::Arc};

pub(crate) type BoxFuture = Pin<Box<dyn Future<Output = Result> + Send>>;
pub(crate) type HandlerFn<S, V> = Arc<dyn Fn(Context<S, V>) -> BoxFuture + Send + Sync>;
pub(crate) type MiddlewareFn<S, V> =
    Arc<dyn Fn(Context<S, V>, Next<S, V>) -> BoxFuture + Send + Sync>;
pub(crate) type ErrorFn<S, V> = Arc<dyn Fn(Error, Context<S, V>) -> BoxFuture + Send + Sync>;

/// The rest of the work for a request: the middleware that was added later, and the handler.
///
/// See [`App::middleware`](crate::App::middleware).
pub struct Next<S = (), V: Default = ()> {
    /// The middleware in reverse order, so that the next one is at the end.
    pub(crate) middleware: Vec<Step<MiddlewareFn<S, V>, S, V>>,
    pub(crate) handler: Step<HandlerFn<S, V>, S, V>,
    /// The status that the handler starts with, if the middleware must not choose it.
    pub(crate) status: Option<Status>,
    /// The methods of the routes for the path, if none of them has the method of the request.
    pub(crate) allowed: Vec<Method>,
    /// Whether a `/` at the end of a path counts, as in [`AppOptions::strict`](crate::AppOptions::strict).
    pub(crate) strict: bool,
    /// What error handlers get from the request, if there is one.
    pub(crate) kept: Option<Arc<Kept<V>>>,
}

pub(crate) struct Step<F, S, V: Default> {
    pub(crate) run: F,
    pub(crate) params: Arc<[Param]>,
    pub(crate) on_error: ErrorHandlers<S, V>,
}

/// The error handlers of a step. The first one that returns a response wins.
pub(crate) struct ErrorHandlers<S, V: Default> {
    /// The ones of the mounted apps around the step, from the inside to the outside.
    pub(crate) mounted: Option<Arc<[ErrorFn<S, V>]>>,
    pub(crate) app: Option<ErrorFn<S, V>>,
}

impl<F: Clone, S, V: Default> Clone for Step<F, S, V> {
    fn clone(&self) -> Self {
        Self {
            run: self.run.clone(),
            params: Arc::clone(&self.params),
            on_error: ErrorHandlers {
                mounted: self.on_error.mounted.clone(),
                app: self.on_error.app.clone(),
            },
        }
    }
}

impl<S, V: Default> ErrorHandlers<S, V> {
    pub(crate) fn none() -> Self {
        Self {
            mounted: None,
            app: None,
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &ErrorFn<S, V>> {
        self.mounted
            .iter()
            .flat_map(|mounted| &**mounted)
            .chain(&self.app)
    }
}

/// The error handlers of a step, and what they can see of the request.
struct OnError<S, V: Default> {
    handlers: ErrorHandlers<S, V>,
    kept: Arc<Kept<V>>,
    state: Arc<S>,
    params: Arc<[Param]>,
}

impl<F, S, V: Default> Step<F, S, V> {
    /// Puts the parameters into the context, and splits the step into its function and its errors.
    fn enter(
        self,
        context: &mut Context<S, V>,
        kept: &Option<Arc<Kept<V>>>,
    ) -> (F, Option<OnError<S, V>>) {
        let on_error = kept.as_ref().map(|kept| OnError {
            handlers: self.on_error,
            kept: Arc::clone(kept),
            state: context.shared_state(),
            params: Arc::clone(&self.params),
        });
        context.params = Some(self.params);
        (self.run, on_error)
    }
}

impl<S, V> Next<S, V>
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    /// Runs the rest and returns its response.
    ///
    /// An error in the rest is a response already, so the caller can change every response. The call
    /// starts the next handler, and the future finishes it.
    pub fn run(mut self, mut context: Context<S, V>) -> impl Future<Output = Response> + Send {
        // This part is not async, because its variables would make the future larger.
        let log = context.log_handle();
        let (future, on_error) = if let Some(step) = self.middleware.pop() {
            let (run, on_error) = step.enter(&mut context, &self.kept);
            (run(context, self), on_error)
        } else {
            let (run, on_error) = self.handler.enter(&mut context, &self.kept);
            if let Some(status) = self.status {
                context.status(status);
            }
            (run(context), on_error)
        };
        async move {
            match future.await {
                Ok(response) => response,
                Err(error) => Box::pin(respond_to(error, on_error, log)).await,
            }
        }
    }
}

/// A middleware that tells the client which methods a path has.
///
/// It replaces the 404 for a path that has routes, but none for the method. A request with `OPTIONS`
/// gets the status 204, and any other one gets 405. Both have the header `allow`. All other middleware
/// still runs, so it can answer first, such as one for CORS that answers a preflight request.
///
/// ```
/// use hokuchi::{App, method_not_allowed};
///
/// let mut app = App::new();
/// app.middleware("*", method_not_allowed);
/// app.get("/users", async |c| c.text("All users"));
/// ```
pub async fn method_not_allowed<S, V>(c: Context<S, V>, mut next: Next<S, V>) -> Result
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    if !next.allowed.is_empty() {
        let mut allow: Vec<_> = next.allowed.iter().map(Method::as_str).collect();
        if allow.contains(&"GET") && !allow.contains(&"HEAD") {
            allow.push("HEAD");
        }
        if !allow.contains(&"OPTIONS") {
            allow.push("OPTIONS");
        }
        let mut response = if c.request().method == Method::Options {
            Response::new(Status::NO_CONTENT)
        } else {
            Response::text("405 Method Not Allowed").with_status(Status::METHOD_NOT_ALLOWED)
        };
        response.headers.set("allow", allow.join(", "))?;
        next.handler.run = Arc::new(move |_| Box::pin(std::future::ready(Ok(response.clone()))));
    }
    Ok(next.run(c).await)
}

/// Turns the error of a handler or of a middleware into a response.
async fn respond_to<S, V>(
    mut error: Error,
    on_error: Option<OnError<S, V>>,
    log: LogHandle,
) -> Response
where
    V: Default,
{
    if let Some(on_error) = on_error {
        for handler in on_error.handlers.iter() {
            let state = Arc::clone(&on_error.state);
            let status = error.status().unwrap_or(Status::INTERNAL_SERVER_ERROR);
            let context =
                on_error
                    .kept
                    .context(state, Arc::clone(&on_error.params), status, log.clone());
            match handler(error, context).await {
                Ok(response) => return response,
                Err(next) => error = next,
            }
        }
    }
    error.log(&log);
    error.into_response()
}

impl<S, V: Default> Next<S, V> {
    /// Copies the rest for a second middleware, in case that the first one refuses the request.
    pub(crate) fn copy(&self) -> Self {
        Self {
            middleware: self.middleware.clone(),
            handler: self.handler.clone(),
            status: self.status,
            allowed: self.allowed.clone(),
            strict: self.strict,
            kept: self.kept.clone(),
        }
    }
}

impl<S, V: Default> fmt::Debug for Next<S, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Next").finish_non_exhaustive()
    }
}
