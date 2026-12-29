use crate::{Context, Error, Request, Response, Result, Status, router::Param};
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
    /// `None` answers every error with the default response.
    pub(crate) on_error: Option<Arc<OnError>>,
}

pub(crate) struct Step<F> {
    pub(crate) run: F,
    pub(crate) params: Arc<[Param]>,
}

/// The error handler, and what it can see of the request. The handler of the route owns the rest.
pub(crate) struct OnError {
    pub(crate) handler: ErrorFn,
    /// The request without its body.
    pub(crate) request: Request,
}

impl Next {
    /// Runs the rest and returns its response.
    ///
    /// An error in the rest is a response already, so the caller can change every response. The call
    /// starts the next handler, and the future finishes it.
    pub fn run(mut self, mut context: Context) -> impl Future<Output = Response> + Send {
        // This part is not async, because its variables would make the future larger.
        let on_error = self.on_error.clone();
        // Only the error handler needs the parameters again.
        let keep = |params: &Arc<[Param]>| on_error.is_some().then(|| Arc::clone(params));
        let (future, params) = if let Some(step) = self.middleware.pop() {
            let params = keep(&step.params);
            context.params = Some(step.params);
            ((step.run)(context, self), params)
        } else {
            let params = keep(&self.handler.params);
            context.params = Some(self.handler.params);
            if let Some(status) = self.status {
                context.status(status);
            }
            ((self.handler.run)(context), params)
        };
        async {
            match future.await {
                Ok(response) => response,
                Err(error) => Box::pin(respond_to(error, on_error, params)).await,
            }
        }
    }
}

/// Turns the error of a handler or of a middleware into a response.
async fn respond_to(
    error: Error,
    on_error: Option<Arc<OnError>>,
    params: Option<Arc<[Param]>>,
) -> Response {
    let status = Status::INTERNAL_SERVER_ERROR;
    if let Some(on_error) = on_error {
        let context = Context::new(on_error.request.clone(), params, status);
        if let Ok(response) = (on_error.handler)(error, context).await {
            return response;
        }
    }
    Response::text("500 Internal Server Error").with_status(status)
}

impl fmt::Debug for Next {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Next").finish_non_exhaustive()
    }
}
