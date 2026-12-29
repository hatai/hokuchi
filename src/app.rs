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
///
/// let mut app = App::new();
/// app.get("/", async |c| c.text("Hello"));
/// app.get("/users/:id", async |c| {
///     let id: u32 = c.param("id").unwrap_or_default().parse()?;
///     c.json(format!(r#"{{"id":{id}}}"#))
/// });
///
/// # let run = std::pin::pin!(async {
/// let response = app.request(Request::new(Method::Get, "/users/42")?).await;
/// assert_eq!(response.body, br#"{"id":42}"#);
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
    /// A `HEAD` request without its own route runs the handler for `GET`. The response then has the
    /// length of the body, but not the body. An error in a handler becomes a response with the
    /// status 500, without details.
    pub async fn request(&self, request: Request) -> Response {
        let method = request.method;
        let mut found = self.router.find_route(method, request.path());
        if found.is_none() && method == Method::Head {
            found = self.router.find_route(Method::Get, request.path());
        }
        let (handler, params, status) = match found {
            Some(found) => (&found.handler, Arc::clone(&found.params), Status::OK),
            None => (&self.not_found, Arc::default(), Status::NOT_FOUND),
        };

        let result = handler(Context::new(request, params, status)).await;
        let mut response = result.unwrap_or_else(|_| {
            Response::text("500 Internal Server Error").with_status(Status::INTERNAL_SERVER_ERROR)
        });
        if method == Method::Head {
            let length = response.body.len().to_string();
            response.headers.remove("content-length");
            let name = b"content-length".iter().copied();
            response.headers.push(name, length.as_bytes());
            response.body = Vec::new();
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

fn boxed<F, R>(handler: F) -> Handler
where
    F: Fn(Context) -> R + Send + Sync + 'static,
    R: Future<Output = Result> + Send + 'static,
{
    Box::new(move |context| Box::pin(handler(context)))
}
