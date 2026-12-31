use crate::{
    Context, Next, Response, Result, Router, Status,
    middleware::{BoxFuture, ErrorHandlers, MiddlewareFn, Step},
};
use std::sync::{Arc, Mutex, PoisonError};

/// A place for one value that another part of the request leaves.
pub(crate) struct Slot<T>(Arc<Mutex<Option<T>>>);

impl<T> Slot<T> {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(None)))
    }

    pub(crate) fn put(&self, value: T) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(value);
    }

    fn take(&self) -> Option<T> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

impl<T> Clone for Slot<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

/// Where the context goes when a part of [`some`] refuses the request.
pub(crate) struct Refused<S, V: Default> {
    context: Slot<Context<S, V>>,
    /// The place of the `some` around it. It gets a context that nobody has taken from here.
    outer: Option<Arc<Self>>,
}

impl<S, V: Default> Refused<S, V> {
    /// Returns where the context goes when nobody takes it from here.
    pub(crate) fn outer(&self) -> Option<Arc<Self>> {
        self.outer.clone()
    }

    pub(crate) fn put(&self, context: Context<S, V>) {
        self.context.put(context);
    }
}

/// Creates a middleware that accepts a request if `first` or `second` does.
///
/// `second` runs only if `first` refuses the request, which means that it returns an error before it calls
/// [`Next::run`]. If both refuse, the client gets the error of `second`. A middleware that answers the
/// request itself does not refuse it, so `second` does not run.
///
/// ```
/// use hokuchi::{App, AppOptions, Context, Error, Next, Result, Status, body_limit, some};
///
/// #[derive(Default)]
/// struct User {
///     is_member: bool, // A middleware for the login sets it.
/// }
///
/// async fn is_member(c: Context<(), User>, next: Next<(), User>) -> Result {
///     if !c.vars.is_member {
///         return Err(Error::http(Status::FORBIDDEN, "Only for members"));
///     }
///     Ok(next.run(c).await)
/// }
///
/// let mut app = App::<(), User>::with_state((), AppOptions::default());
/// app.middleware("*", some(is_member, body_limit(10_000)));
/// app.post("/comments", async |c| c.text("Thanks"));
/// ```
///
/// Both can come from `some`, [`every`] or [`except`] again, so `some(a, some(b, c))` takes three. The values
/// in [`Context::vars`] that `first` has set stay for `second`, but not a status from [`Context::status`]. If `first`
/// has read the body, `second` gets none.
pub fn some<S, V, A, B, RA, RB>(
    first: A,
    second: B,
) -> impl Fn(Context<S, V>, Next<S, V>) -> BoxFuture + Clone
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
    A: Fn(Context<S, V>, Next<S, V>) -> RA + Send + Sync + 'static,
    B: Fn(Context<S, V>, Next<S, V>) -> RB + Send + Sync + 'static,
    RA: Future<Output = Result> + Send + 'static,
    RB: Future<Output = Result> + Send + 'static,
{
    let parts = Arc::new((first, second));
    move |mut context, next| {
        let parts = Arc::clone(&parts);
        Box::pin(async move {
            let outer = context.refused.take();
            let refused = Arc::new(Refused {
                context: Slot::new(),
                outer: outer.clone(),
            });
            context.refused = Some(Arc::clone(&refused));
            let status = context.status;
            let timings = context.timings.clone();
            let mut accepting = next.copy();
            accepting.push(&context, move |mut context, next| {
                // Now the context belongs to the rest, which can fail without a refusal.
                context.refused.clone_from(&outer);
                Box::pin(async move { Ok(next.run(context).await) })
            });
            let result = (parts.0)(context, accepting).await;
            let Err(error) = result else {
                return result;
            };
            let Some(mut context) = refused.context.take() else {
                return Err(error);
            };
            context.status = status;
            context.set_timings(timings);
            (parts.1)(context, next).await
        })
    }
}

/// Creates a middleware that accepts a request only if `first` and `second` do.
///
/// `first` runs around `second`, like two calls of [`App::middleware`](crate::App::middleware). Here, an error
/// of `second` is also the error of both, so that [`some`] can try something else. The changes that `first`
/// makes to the response are then lost.
///
/// ```
/// use hokuchi::{App, body_limit, csrf, every};
///
/// let mut app = App::new();
/// app.middleware("/comments/*", every(csrf(&[]), body_limit(10_000)));
/// app.post("/comments/new", async |c| c.text("Thanks"));
/// ```
pub fn every<S, V, A, B, RA, RB>(
    first: A,
    second: B,
) -> impl Fn(Context<S, V>, Next<S, V>) -> BoxFuture + Clone
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
    A: Fn(Context<S, V>, Next<S, V>) -> RA + Send + Sync + 'static,
    B: Fn(Context<S, V>, Next<S, V>) -> RB + Send + Sync + 'static,
    RA: Future<Output = Result> + Send + 'static,
    RB: Future<Output = Result> + Send + 'static,
{
    let parts = Arc::new((first, second));
    move |context, mut next| {
        let parts = Arc::clone(&parts);
        Box::pin(async move {
            let failed = Slot::new();
            let (later, failure) = (Arc::clone(&parts), failed.clone());
            next.push(&context, move |context, next| {
                let result = (later.1)(context, next);
                let failure = failure.clone();
                Box::pin(async move {
                    Ok(result.await.unwrap_or_else(|error| {
                        // Only the first part sees this response, for example to log its status.
                        let status = error.status().unwrap_or(Status::INTERNAL_SERVER_ERROR);
                        failure.put(error);
                        Response::new(status)
                    }))
                })
            });
            let result = (parts.0)(context, next).await;
            match failed.take() {
                Some(error) => Err(error),
                None => result,
            }
        })
    }
}

/// Creates a middleware that runs `middleware` for every path that matches none of the patterns.
///
/// [`App`](crate::App) describes the patterns. They stand for the whole path, also in an app that is mounted
/// in another one.
///
/// ```
/// use hokuchi::{App, csrf, except};
///
/// let mut app = App::new();
/// app.middleware("*", except(&["/webhooks/*"], csrf(&[])));
/// app.post("/webhooks/payment", async |c| c.text("Thanks"));
/// ```
///
/// # Panics
///
/// Panics if a pattern is invalid.
pub fn except<S, V, A, R>(
    patterns: &[&str],
    middleware: A,
) -> impl Fn(Context<S, V>, Next<S, V>) -> BoxFuture + Clone + use<S, V, A, R>
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
    A: Fn(Context<S, V>, Next<S, V>) -> R + Send + Sync + 'static,
    R: Future<Output = Result> + Send + 'static,
{
    // The app that says whether a `/` at the end counts is unknown until a request arrives.
    let routers = [false, true].map(|strict| {
        let mut router = Router::new();
        router.strict = strict;
        for pattern in patterns {
            if let Err(error) = router.add(None, pattern, ()) {
                panic!("invalid pattern {pattern:?}: {error}");
            }
        }
        router
    });
    let parts = Arc::new((routers, middleware));
    move |context, next| {
        let request = context.request();
        let router = &parts.0[usize::from(next.strict)];
        if router.find(request.method, request.path()).is_some() {
            return Box::pin(async move { Ok(next.run(context).await) });
        }
        Box::pin((parts.1)(context, next))
    }
}

impl<S, V: Default> Next<S, V> {
    /// Puts a middleware in front of the rest, with the parameters of the current one.
    fn push(
        &mut self,
        context: &Context<S, V>,
        run: impl Fn(Context<S, V>, Next<S, V>) -> BoxFuture + Send + Sync + 'static,
    ) {
        let run: MiddlewareFn<S, V> = Arc::new(run);
        self.middleware.push(Step {
            run,
            params: context.params.clone().unwrap_or_default(),
            on_error: ErrorHandlers::none(),
        });
    }
}
