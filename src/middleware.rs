use crate::{Context, Error, Method, Request, Response, Result, Status, router::Param};
use std::{fmt, pin::Pin, sync::Arc};

pub(crate) type BoxFuture = Pin<Box<dyn Future<Output = Result> + Send>>;
pub(crate) type HandlerFn = Arc<dyn Fn(Context) -> BoxFuture + Send + Sync>;
pub(crate) type MiddlewareFn = Arc<dyn Fn(Context, Next) -> BoxFuture + Send + Sync>;
pub(crate) type ErrorFn = Arc<dyn Fn(Error, Context) -> BoxFuture + Send + Sync>;

/// The rest of the work for a request: the middleware that was added later, and the handler.
///
/// See [`App::middleware`](crate::App::middleware).
pub struct Next {
    /// The middleware in reverse order, so that the next one is at the end.
    pub(crate) middleware: Vec<Step<MiddlewareFn>>,
    pub(crate) handler: Step<HandlerFn>,
    /// The status that the handler starts with, if the middleware must not choose it.
    pub(crate) status: Option<Status>,
    /// The methods of the routes for the path, if none of them has the method of the request.
    pub(crate) allowed: Vec<Method>,
    /// The request without its body, for error handlers. The handler of the route owns the rest.
    pub(crate) request: Option<Arc<Request>>,
}

pub(crate) struct Step<F> {
    pub(crate) run: F,
    pub(crate) params: Arc<[Param]>,
    pub(crate) on_error: ErrorHandlers,
}

/// The error handlers of a step. The first one that returns a response wins.
#[derive(Clone)]
pub(crate) struct ErrorHandlers {
    /// The ones of the mounted apps around the step, from the inside to the outside.
    pub(crate) mounted: Option<Arc<[ErrorFn]>>,
    pub(crate) app: Option<ErrorFn>,
}

impl ErrorHandlers {
    pub(crate) fn iter(&self) -> impl Iterator<Item = &ErrorFn> {
        self.mounted
            .iter()
            .flat_map(|mounted| &**mounted)
            .chain(&self.app)
    }
}

/// The error handlers of a step, and what they can see of the request.
struct OnError {
    handlers: ErrorHandlers,
    request: Arc<Request>,
    params: Arc<[Param]>,
}

impl<F> Step<F> {
    /// Splits the step into the parts for its context and for its errors.
    fn split(self, request: &Option<Arc<Request>>) -> (F, Arc<[Param]>, Option<OnError>) {
        let on_error = request.as_ref().map(|request| OnError {
            handlers: self.on_error,
            request: Arc::clone(request),
            params: Arc::clone(&self.params),
        });
        (self.run, self.params, on_error)
    }
}

impl Next {
    /// Runs the rest and returns its response.
    ///
    /// An error in the rest is a response already, so the caller can change every response. The call
    /// starts the next handler, and the future finishes it.
    pub fn run(mut self, mut context: Context) -> impl Future<Output = Response> + Send {
        // This part is not async, because its variables would make the future larger.
        let (future, on_error) = if let Some(step) = self.middleware.pop() {
            let (run, params, on_error) = step.split(&self.request);
            context.params = Some(params);
            (run(context, self), on_error)
        } else {
            let (run, params, on_error) = self.handler.split(&self.request);
            context.params = Some(params);
            if let Some(status) = self.status {
                context.status(status);
            }
            (run(context), on_error)
        };
        async {
            match future.await {
                Ok(response) => response,
                Err(error) => Box::pin(respond_to(error, on_error)).await,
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
pub async fn method_not_allowed(c: Context, mut next: Next) -> Result {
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
async fn respond_to(mut error: Error, on_error: Option<OnError>) -> Response {
    let status = Status::INTERNAL_SERVER_ERROR;
    if let Some(on_error) = on_error {
        for handler in on_error.handlers.iter() {
            let request = Request::clone(&on_error.request);
            let context = Context::new(request, Some(Arc::clone(&on_error.params)), status);
            match handler(error, context).await {
                Ok(response) => return response,
                Err(next) => error = next,
            }
        }
    }
    Response::text("500 Internal Server Error").with_status(status)
}

impl fmt::Debug for Next {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Next").finish_non_exhaustive()
    }
}
