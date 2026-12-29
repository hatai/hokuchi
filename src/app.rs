use crate::{
    Context, Error, InvalidPattern, Method, Next, Request, Response, Result, Router, Status,
    middleware::{BoxFuture, ErrorFn, HandlerFn, MiddlewareFn, OnError, Step},
};
use std::{fmt, sync::Arc};

/// A web app: routes and their handlers.
///
/// A handler is an async function from a [`Context`] to a [`Result`]. See [`Router`] for the
/// patterns and for the route that wins when several match.
///
/// ```
/// use raden::{App, Method, Request};
/// use std::sync::{Arc, Mutex};
///
/// let mut app = App::new();
/// app.get("/", async |c| c.text("Hello"));
/// app.get("/users/:id", async |c| {
///     c.text(format!("User {}", c.param("id").unwrap_or_default()))
/// });
///
/// // Each call gets its own handle to shared state.
/// let names = Arc::new(Mutex::new(Vec::new()));
/// app.post("/names", move |mut c| {
///     let names = Arc::clone(&names);
///     async move {
///         let name = String::from_utf8(c.take_body())?;
///         names.lock().unwrap().push(name);
///         c.text("Added")
///     }
/// });
///
/// # let run = std::pin::pin!(async {
/// let response = app.request(Request::new(Method::Get, "/users/42")?).await;
/// assert_eq!(response.body, b"User 42");
/// # Ok::<(), raden::InvalidTarget>(()) });
/// # let mut context = std::task::Context::from_waker(std::task::Waker::noop());
/// # assert_eq!(run.poll(&mut context), std::task::Poll::Ready(Ok(())));
/// ```
pub struct App {
    router: Router<HandlerFn>,
    middleware: Router<Middleware>,
    not_found: HandlerFn,
    on_error: Option<ErrorFn>,
}

struct Middleware {
    run: MiddlewareFn,
    /// The number of routes that were added before it. It does not run for them.
    routes_before: usize,
}

impl App {
    /// Creates an app without routes.
    pub fn new() -> Self {
        Self {
            router: Router::new(),
            middleware: Router::new(),
            not_found: boxed(async |c| c.text("404 Not Found")),
            on_error: None,
        }
    }

    /// Adds a handler for one method, or for every method with `None`.
    ///
    /// # Panics
    ///
    /// Panics if the pattern is invalid. The other methods that add a handler do the same.
    pub fn on<F, R>(
        &mut self,
        method: impl Into<Option<Method>>,
        pattern: &str,
        handler: F,
    ) -> &mut Self
    where
        F: Fn(Context) -> R + Send + Sync + 'static,
        R: Future<Output = Result> + Send + 'static,
    {
        check(pattern, self.router.add(method, pattern, boxed(handler)));
        self
    }

    /// Adds a middleware, which runs before and after the handlers whose path matches the pattern.
    ///
    /// [`Next::run`] runs the rest and returns its response. Without that call, the middleware
    /// answers the request itself. Middleware runs in the order in which it was added. It runs for
    /// the routes that are added after it, and for requests without a route.
    ///
    /// ```
    /// use raden::{App, Status};
    ///
    /// let mut app = App::new();
    /// app.middleware("*", async |c, next| {
    ///     let mut response = next.run(c).await;
    ///     response.headers.set("x-powered-by", "raden")?;
    ///     Ok(response)
    /// });
    /// app.middleware("/admin/*", async |mut c, next| {
    ///     if c.request().headers.get("authorization").is_none() {
    ///         c.status(Status::UNAUTHORIZED);
    ///         return c.text("Sign in first");
    ///     }
    ///     Ok(next.run(c).await)
    /// });
    /// app.get("/admin/users", async |c| c.text("Users"));
    /// ```
    ///
    /// Middleware with settings clones them for each request:
    ///
    /// ```
    /// use raden::App;
    /// use std::sync::Arc;
    ///
    /// let server: Arc<str> = "raden".into();
    /// let mut app = App::new();
    /// app.middleware("*", move |c, next| {
    ///     let server = Arc::clone(&server);
    ///     async move {
    ///         let mut response = next.run(c).await;
    ///         response.headers.set("server", &*server)?;
    ///         Ok(response)
    ///     }
    /// });
    /// ```
    ///
    /// # Panics
    ///
    /// Panics if the pattern is invalid.
    pub fn middleware<F, R>(&mut self, pattern: &str, middleware: F) -> &mut Self
    where
        F: Fn(Context, Next) -> R + Send + Sync + 'static,
        R: Future<Output = Result> + Send + 'static,
    {
        let middleware = Middleware {
            run: Arc::new(move |context, next| Box::pin(middleware(context, next))),
            routes_before: self.router.len(),
        };
        check(pattern, self.middleware.add(None, pattern, middleware));
        self
    }

    /// Replaces the handler for requests without a route. Its status is 404 unless it sets another.
    pub fn not_found<F, R>(&mut self, handler: F) -> &mut Self
    where
        F: Fn(Context) -> R + Send + Sync + 'static,
        R: Future<Output = Result> + Send + 'static,
    {
        self.not_found = boxed(handler);
        self
    }

    /// Sets the handler for errors of handlers and middleware. Its status is 500 unless it sets
    /// another.
    ///
    /// The request in its context has no body, because the handler that failed owned the body. An
    /// error of this handler gets the default response.
    ///
    /// ```
    /// use raden::{App, Status};
    ///
    /// let mut app = App::new();
    /// app.on_error(async |error, mut c| {
    ///     if error.downcast_ref::<std::num::ParseIntError>().is_some() {
    ///         c.status(Status::BAD_REQUEST);
    ///         return c.text("Not a number");
    ///     }
    ///     eprintln!("{}: {error}", c.request().path());
    ///     c.text("Something went wrong")
    /// });
    /// ```
    pub fn on_error<F, R>(&mut self, handler: F) -> &mut Self
    where
        F: Fn(Error, Context) -> R + Send + Sync + 'static,
        R: Future<Output = Result> + Send + 'static,
    {
        let handler = move |error, context| Box::pin(handler(error, context)) as BoxFuture;
        self.on_error = Some(Arc::new(handler));
        self
    }

    /// Handles a request in memory, without a server.
    ///
    /// A `HEAD` request also matches the routes for `GET`. Its response has the header
    /// `content-length`, but no body. An error becomes a response with the status 500, without
    /// details, unless [`on_error`](Self::on_error) sets a handler for it.
    pub async fn request(&self, request: Request) -> Response {
        let method = request.method;
        let (next, context) = self.prepare(request);
        let mut response = next.run(context).await;
        if method == Method::Head {
            remove_body(&mut response);
        }
        response
    }

    /// Finds the middleware and the handler for a request.
    fn prepare(&self, request: Request) -> (Next, Context) {
        let methods = match request.method {
            Method::Head => [Method::Head, Method::Get],
            method => [method; 2],
        };
        let found = self.router.find_route(methods, request.path());
        let (handler, status) = match found.map(|index| self.router.route(index)) {
            Some(route) => {
                let run = Arc::clone(&route.handler);
                let params = Arc::clone(&route.params);
                (Step { run, params }, None)
            }
            None => {
                let run = Arc::clone(&self.not_found);
                let params = Arc::default();
                (Step { run, params }, Some(Status::NOT_FOUND))
            }
        };
        let on_error = self.on_error.as_ref().map(|handler| {
            Arc::new(OnError {
                handler: Arc::clone(handler),
                request: request.head(),
            })
        });

        let mut middleware = Vec::new();
        let indexes = self.middleware.find_routes(methods, request.path());
        for index in indexes.into_iter().rev() {
            let route = self.middleware.route(index);
            if found.is_none_or(|found| route.handler.routes_before <= found) {
                middleware.push(Step {
                    run: Arc::clone(&route.handler.run),
                    params: Arc::clone(&route.params),
                });
            }
        }
        let next = Next {
            middleware,
            handler,
            status,
            on_error,
        };
        (next, Context::new(request, None, Status::OK))
    }
}

/// Generates `get`, `post` and the others.
macro_rules! methods {
    ($($name:ident $method:expr, $doc:literal;)*) => {
        impl App {
            $(
                #[doc = $doc]
                pub fn $name<F, R>(&mut self, pattern: &str, handler: F) -> &mut Self
                where
                    F: Fn(Context) -> R + Send + Sync + 'static,
                    R: Future<Output = Result> + Send + 'static,
                {
                    self.on($method, pattern, handler)
                }
            )*
        }
    };
}

methods! {
    get Method::Get, "Adds a handler for `GET`.";
    post Method::Post, "Adds a handler for `POST`.";
    put Method::Put, "Adds a handler for `PUT`.";
    delete Method::Delete, "Adds a handler for `DELETE`.";
    options Method::Options, "Adds a handler for `OPTIONS`.";
    patch Method::Patch, "Adds a handler for `PATCH`.";
    all None, "Adds a handler for every method.";
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for App {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("App").finish_non_exhaustive()
    }
}

/// Keeps the length that a handler set, because it can know the length without the body.
fn remove_body(response: &mut Response) {
    // These responses never have a body, so its length would be wrong.
    let has_length = response.status == Status::NO_CONTENT
        || response.status == Status::NOT_MODIFIED
        || response.headers.get("content-length").is_some();
    if !has_length {
        let name = b"content-length".iter().copied();
        let length = response.body.len().to_string();
        response.headers.push(name, length.as_bytes());
    }
    response.body = Vec::new();
}

fn check(pattern: &str, result: std::result::Result<(), InvalidPattern>) {
    if let Err(error) = result {
        panic!("invalid route pattern {pattern:?}: {error}");
    }
}

fn boxed<F, R>(handler: F) -> HandlerFn
where
    F: Fn(Context) -> R + Send + Sync + 'static,
    R: Future<Output = Result> + Send + 'static,
{
    Arc::new(move |context| Box::pin(handler(context)))
}
