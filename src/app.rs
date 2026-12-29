use crate::{Context, Method, Request, Response, Result, Router, Status};
use std::{fmt, pin::Pin, sync::Arc};

type Handler = Box<dyn Fn(Context) -> HandlerFuture + Send + Sync>;
type HandlerFuture = Pin<Box<dyn Future<Output = Result> + Send>>;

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
    router: Router<Handler>,
    not_found: Handler,
}

impl App {
    /// Creates an app without routes.
    pub fn new() -> Self {
        Self {
            router: Router::new(),
            not_found: boxed(async |c| c.text("404 Not Found")),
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
        if let Err(error) = self.router.add(method, pattern, boxed(handler)) {
            panic!("invalid route pattern {pattern:?}: {error}");
        }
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

    /// Handles a request in memory, without a server.
    ///
    /// A `HEAD` request also matches the routes for `GET`. Its response has the header
    /// `content-length`, but no body. An error in a handler becomes a response with the
    /// status 500, without details.
    pub async fn request(&self, request: Request) -> Response {
        let method = request.method;
        let mut found = self.router.find_route(method, request.path());
        if method == Method::Head {
            let get = self.router.find_route(Method::Get, request.path());
            found = found.into_iter().chain(get).min();
        }
        let (handler, params, status) = match found.map(|index| self.router.route(index)) {
            Some(route) => (&route.handler, Arc::clone(&route.params), Status::OK),
            None => (&self.not_found, Arc::default(), Status::NOT_FOUND),
        };

        let result = handler(Context::new(request, params, status)).await;
        let mut response = result.unwrap_or_else(|_| {
            Response::text("500 Internal Server Error").with_status(Status::INTERNAL_SERVER_ERROR)
        });
        if method == Method::Head {
            remove_body(&mut response);
        }
        response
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

fn boxed<F, R>(handler: F) -> Handler
where
    F: Fn(Context) -> R + Send + Sync + 'static,
    R: Future<Output = Result> + Send + 'static,
{
    Box::new(move |context| Box::pin(handler(context)))
}
