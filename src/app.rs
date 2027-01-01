use crate::{
    Context, Error, InvalidPattern, LogBridge, LogFormat, LogHandle, LogLevels, LogOutput, Method,
    MethodOverride, Next, Remote, Request, Response, Result, Router, Status, StderrLog,
    TrustedProxies,
    context::Kept,
    host::HostPattern,
    log::{Log, LogTarget},
    middleware::{BoxFuture, ErrorFn, ErrorHandlers, HandlerFn, MiddlewareFn, Step},
    router::{Route, Segment, parse_pattern},
};
use std::{fmt, sync::Arc};

/// A web app: routes and their handlers.
///
/// A handler is an async function from a [`Context`] to a [`Result`]. See [`Router`] for the
/// patterns and for the route that wins when several match.
///
/// ```
/// use hokuchi::{App, Method, Request};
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
/// # Ok::<(), hokuchi::InvalidTarget>(()) });
/// # let mut context = std::task::Context::from_waker(std::task::Waker::noop());
/// # assert_eq!(run.poll(&mut context), std::task::Poll::Ready(Ok(())));
/// ```
///
/// `S` is the type of the state that all handlers share, and `V` is the type of the values that belong
/// to one request. [`with_state`](App::with_state) describes both.
pub struct App<S = (), V: Default = ()> {
    /// `None` if the app gets its state from the one that it is mounted in.
    state: Option<Arc<S>>,
    router: Router<Handler<S, V>>,
    middleware: Router<Middleware<S, V>>,
    /// The paths whose handlers read the body themselves.
    streamed: Router<()>,
    not_found: HandlerFn<S, V>,
    on_error: Option<ErrorFn<S, V>>,
    base_path: String,
    allowed_hosts: Vec<HostPattern>,
    method_override: Option<MethodOverride>,
    trusted_proxies: Option<TrustedProxies>,
    pub(crate) log: Arc<Log>,
    log_levels: LogLevels,
}

/// The settings of an [`App`].
///
/// ```
/// use hokuchi::{App, AppOptions};
///
/// let mut app = App::with_options(AppOptions {
///     strict: false,
///     base_path: "/api".into(),
///     ..AppOptions::default()
/// });
/// // Answers `/api/users` and `/api/users/`.
/// app.get("/users", async |c| c.text("All users"));
/// ```
#[derive(Clone, Debug)]
pub struct AppOptions {
    /// Whether `/hello` and `/hello/` are different paths, both in patterns and in requests. The
    /// default is `true`. An app that is mounted in another one follows the other one.
    pub strict: bool,
    /// The path in front of all patterns of the app, such as `/api`. It can have parameters. The
    /// default is empty.
    pub base_path: String,
    /// The host names that the app answers, such as `example.com` or `*.example.com`. They have the
    /// syntax of [`App::host`]. A request for another host, or without one, gets the status 400
    /// before any middleware runs. The default is empty, which allows all hosts. An app that is
    /// mounted in another one follows the other one.
    pub allowed_hosts: Vec<String>,
    /// Where a `POST` request names another method, such as `DELETE`. The routes and the middleware then
    /// see that method. The default is `None`. An app that is mounted in another one follows the other
    /// one.
    pub method_override: Option<MethodOverride>,
    /// The proxies in front of the server, whose headers tell who the client is. The default is `None`, which
    /// reads no such header. An app that is mounted in another one follows the other one.
    pub trusted_proxies: Option<TrustedProxies>,
    /// Which records the log of the app keeps. The default is [`LogLevel::Info`](crate::LogLevel::Info)
    /// and the more important ones. An app that is mounted in another one follows the other one. With
    /// [`App::log_with`], the logging library decides instead.
    pub log_levels: LogLevels,
}

impl Default for AppOptions {
    fn default() -> Self {
        Self {
            strict: true,
            base_path: String::new(),
            allowed_hosts: Vec::new(),
            method_override: None,
            trusted_proxies: None,
            log_levels: LogLevels::default(),
        }
    }
}

/// A route or a middleware of an [`App`], from [`App::routes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RouteInfo<'a> {
    /// `None` means every method. A middleware always has `None`.
    pub method: Option<Method>,
    /// The pattern of the host name from [`App::host`].
    pub host: Option<&'a str>,
    /// The whole pattern, with the base path and the prefix of a mounted app.
    pub pattern: &'a str,
    /// Whether it is a middleware.
    pub is_middleware: bool,
}

impl<'a> RouteInfo<'a> {
    fn new<T>(route: &'a Route<T>) -> Self {
        Self {
            method: route.method,
            host: route.host.as_ref().map(|host| host.pattern.as_str()),
            pattern: &route.pattern,
            is_middleware: false,
        }
    }
}

struct Handler<S, V: Default> {
    run: HandlerFn<S, V>,
    /// The error handlers of the mounted apps around the route, from the inside to the outside.
    on_error: Option<Arc<[ErrorFn<S, V>]>>,
}

struct Middleware<S, V: Default> {
    run: MiddlewareFn<S, V>,
    /// The error handlers of the mounted apps around it, from the inside to the outside.
    on_error: Option<Arc<[ErrorFn<S, V>]>>,
    /// The number of routes that were added before it. It does not run for them.
    routes_before: usize,
}

impl App {
    /// Creates an app without routes.
    pub fn new() -> Self {
        Self::with_options(AppOptions::default())
    }

    /// Creates an app without routes, with other settings than the default ones.
    ///
    /// # Panics
    ///
    /// Panics if the base path is invalid or ends with a `*`, or if a host name is invalid.
    pub fn with_options(options: AppOptions) -> Self {
        Self::with_state((), options)
    }
}

impl<S, V> App<S, V>
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    /// Creates an app without routes, whose handlers share a state.
    ///
    /// The state lives as long as the app, and handlers read it with [`Context::state`]. Several
    /// threads can read it at the same time, so a part that changes needs a `Mutex` or an atomic type.
    ///
    /// The second type of the app holds the values of one request, in [`Context::vars`]. They start with
    /// their defaults. A middleware sets them, and the handler reads them. Both types are checked when
    /// the app is compiled.
    ///
    /// ```
    /// use hokuchi::{App, AppOptions, Method, Request};
    /// use std::sync::atomic::{AtomicU32, Ordering};
    ///
    /// struct State {
    ///     greeting: String,
    ///     visits: AtomicU32,
    /// }
    ///
    /// #[derive(Default)]
    /// struct Vars {
    ///     user: String,
    /// }
    ///
    /// let state = State { greeting: "Hello".into(), visits: AtomicU32::new(0) };
    /// let mut app: App<State, Vars> = App::with_state(state, AppOptions::default());
    /// app.middleware("*", async |mut c, next| {
    ///     c.vars.user = "Mio".into();
    ///     Ok(next.run(c).await)
    /// });
    /// app.get("/", async |c| {
    ///     let visits = c.state().visits.fetch_add(1, Ordering::Relaxed) + 1;
    ///     c.text(format!("{} {}, visit {visits}", c.state().greeting, c.vars.user))
    /// });
    ///
    /// # let run = std::pin::pin!(async {
    /// let response = app.request(Request::new(Method::Get, "/")?).await;
    /// assert_eq!(response.body, b"Hello Mio, visit 1");
    /// # Ok::<(), hokuchi::InvalidTarget>(()) });
    /// # let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    /// # assert_eq!(run.poll(&mut context), std::task::Poll::Ready(Ok(())));
    /// ```
    ///
    /// # Panics
    ///
    /// Panics like [`with_options`](App::with_options).
    pub fn with_state(state: S, options: AppOptions) -> Self {
        let mut app = Self::without_state(options);
        app.state = Some(Arc::new(state));
        app
    }

    /// Creates an app without routes, for [`route`](Self::route) or [`host`](Self::host) of an app that
    /// has a state of the type `S`. The handlers read the state of that app.
    ///
    /// ```
    /// use hokuchi::{App, AppOptions};
    ///
    /// struct State {
    ///     greeting: String,
    /// }
    ///
    /// fn users() -> App<State> {
    ///     let mut users: App<State> = App::without_state(AppOptions::default());
    ///     users.get("/", async |c| c.text(format!("{}, users", c.state().greeting)));
    ///     users
    /// }
    ///
    /// let state = State { greeting: "Hello".into() };
    /// let mut app = App::with_state(state, AppOptions::default());
    /// app.route("/users", users());
    /// ```
    ///
    /// # Panics
    ///
    /// Panics like [`with_options`](App::with_options). [`request`](Self::request) and the server also
    /// panic if the app is not mounted, because it has no state then.
    pub fn without_state(options: AppOptions) -> Self {
        check(&options.base_path, join(&options.base_path, "/"));
        let hosts = options.allowed_hosts.iter();
        let allowed_hosts = hosts
            .map(|host| check(host, HostPattern::new(host)))
            .collect();
        let mut app = Self {
            state: None,
            router: Router::new(),
            middleware: Router::new(),
            streamed: Router::new(),
            not_found: boxed(async |c| c.text("404 Not Found")),
            on_error: None,
            base_path: options.base_path,
            allowed_hosts,
            method_override: options.method_override,
            trusted_proxies: options.trusted_proxies,
            log: Arc::new(Log::new(
                &options.log_levels,
                LogTarget::Output(Box::new(StderrLog(LogFormat::Text))),
            )),
            log_levels: options.log_levels,
        };
        app.router.strict = options.strict;
        app.middleware.strict = options.strict;
        app.streamed.strict = options.strict;
        app
    }

    /// Adds a handler for several methods and patterns.
    ///
    /// ```
    /// use hokuchi::{App, Method};
    ///
    /// let mut app = App::new();
    /// app.on([Method::Put, Method::Patch], ["/users/:id"], async |c| c.text("Changed"));
    /// app.on(["PURGE".parse()?], ["/cache", "/cache/:key"], async |c| c.text("Purged"));
    /// # Ok::<(), hokuchi::InvalidMethod>(())
    /// ```
    ///
    /// # Panics
    ///
    /// Panics if a pattern is invalid. The other methods that add a handler do the same.
    pub fn on<'a, F, R>(
        &mut self,
        methods: impl IntoIterator<Item = Method>,
        patterns: impl IntoIterator<Item = &'a str>,
        handler: F,
    ) -> &mut Self
    where
        F: Fn(Context<S, V>) -> R + Send + Sync + 'static,
        R: Future<Output = Result> + Send + 'static,
    {
        let methods: Vec<_> = methods.into_iter().map(Some).collect();
        let patterns: Vec<_> = patterns.into_iter().collect();
        self.add(&methods, &patterns, boxed(handler))
    }

    fn add(
        &mut self,
        methods: &[Option<Method>],
        patterns: &[&str],
        run: HandlerFn<S, V>,
    ) -> &mut Self {
        // Checks everything first, so that a panic adds no route.
        let full = |pattern: &&str| self.full_pattern("", pattern, None);
        let patterns: Vec<_> = patterns.iter().map(full).collect();
        for pattern in &patterns {
            for method in methods {
                let handler = Handler {
                    run: Arc::clone(&run),
                    on_error: None,
                };
                check(pattern, self.router.add(*method, pattern, handler));
            }
        }
        self
    }

    /// Adds a middleware, which runs before and after the handlers whose path matches the pattern.
    ///
    /// [`Next::run`] runs the rest and returns its response. Without that call, the middleware
    /// answers the request itself. Middleware runs in the order in which it was added. It runs for
    /// the routes that are added after it, and for requests without a route.
    ///
    /// ```
    /// use hokuchi::{App, Status};
    ///
    /// let mut app = App::new();
    /// app.middleware("*", async |c, next| {
    ///     let mut response = next.run(c).await;
    ///     response.headers.set("x-powered-by", "hokuchi")?;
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
    /// use hokuchi::App;
    /// use std::sync::Arc;
    ///
    /// let server: Arc<str> = "hokuchi".into();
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
        F: Fn(Context<S, V>, Next<S, V>) -> R + Send + Sync + 'static,
        R: Future<Output = Result> + Send + 'static,
    {
        let middleware = Middleware {
            run: Arc::new(move |context, next| Box::pin(middleware(context, next))),
            on_error: None,
            routes_before: self.router.len(),
        };
        let pattern = self.full_pattern("", pattern, None);
        check(&pattern, self.middleware.add(None, &pattern, middleware));
        self
    }

    /// Lets the handlers of a path read the request body in pieces, with [`Context::read`].
    ///
    /// Without it, the server collects the whole body before it calls the app, and refuses a body that is larger
    /// than [`Limits::body`](crate::Limits::body). For this path, it calls the app as soon as it has the headers.
    /// The body has no limit then, and stays with the client until the handler reads it. If the handler answers
    /// without it, the server closes the connection after the answer, unless the whole body is already there.
    ///
    /// This also concerns the middleware of the path: [`Request::body`] is empty.
    ///
    /// ```
    /// use hokuchi::App;
    ///
    /// let mut app = App::new();
    /// app.stream_requests("/files/*");
    /// app.put("/files/:name", async |mut c| {
    ///     let mut size = 0;
    ///     while let Some(piece) = c.read().await? {
    ///         size += piece.len();
    ///     }
    ///     c.text(format!("{size} bytes"))
    /// });
    /// ```
    ///
    /// # Panics
    ///
    /// Panics if the pattern is invalid.
    pub fn stream_requests(&mut self, pattern: &str) -> &mut Self {
        let pattern = self.full_pattern("", pattern, None);
        check(&pattern, self.streamed.add(None, &pattern, ()));
        self
    }

    /// Returns whether the handlers of the path read the body themselves.
    pub(crate) fn streams(&self, request: &Request, remote: Remote) -> bool {
        let mut head = None;
        if let Some(proxies) = &self.trusted_proxies {
            // A proxy can change the host, which the pattern may need.
            let request = head.insert(request.head());
            request.remote = Some(remote);
            if !proxies.apply(request) {
                return false;
            }
        }
        let request = head.as_ref().unwrap_or(request);
        let methods = [request.method; 2];
        let found = self
            .streamed
            .find_route(methods, request.path(), Some(&request.headers));
        found.is_some()
    }

    /// Replaces the handler for requests without a route. Its status is 404 unless it sets another.
    pub fn not_found<F, R>(&mut self, handler: F) -> &mut Self
    where
        F: Fn(Context<S, V>) -> R + Send + Sync + 'static,
        R: Future<Output = Result> + Send + 'static,
    {
        self.not_found = boxed(handler);
        self
    }

    /// Sets the handler for errors of handlers and middleware. It starts with the status of
    /// [`Error::http`], or with 500 for any other error.
    ///
    /// The request in its context has no body, because the handler that failed owned the body. If this
    /// handler returns an error too, the client gets the response of
    /// [`Error::into_response`]. Without this handler, that is the answer to every error.
    ///
    /// ```
    /// use hokuchi::{App, Status};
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
        F: Fn(Error, Context<S, V>) -> R + Send + Sync + 'static,
        R: Future<Output = Result> + Send + 'static,
    {
        let handler = move |error, context| Box::pin(handler(error, context)) as BoxFuture;
        self.on_error = Some(Arc::new(handler));
        self
    }

    /// Adds the routes and the middleware of another app under a path.
    ///
    /// They behave as if they were added to this app with the prefix in front of their patterns, so
    /// the route `/` of an app that is mounted at `/api` answers `/api`. Parameters of the prefix
    /// also reach the handlers. An error goes to the error handler of the other app first, and to the
    /// one of this app if that handler returns an error too. The handler of the other app for
    /// requests without a route is not used, and neither is its state.
    ///
    /// ```
    /// use hokuchi::App;
    ///
    /// let mut users = App::new();
    /// users.get("/", async |c| c.text("All users"));
    /// users.get("/:id", async |c| c.text("One user"));
    ///
    /// let mut app = App::new();
    /// app.route("/users", users);
    /// ```
    ///
    /// # Panics
    ///
    /// Panics if the prefix is invalid or ends with a `*`, or if a pattern repeats the name of a
    /// parameter in it.
    pub fn route(&mut self, prefix: &str, app: Self) -> &mut Self {
        check(prefix, join(prefix, "/"));
        self.mount(prefix, None, app)
    }

    /// Adds the routes and the middleware of another app for the requests to a host name.
    ///
    /// Each label of the name is text, `:name` for a parameter, or `*` for any label. Upper case and
    /// the port in the request have no meaning. Everything else is like [`route`](Self::route) with
    /// the prefix `/`, so a route that was added to this app before wins.
    ///
    /// The client controls the header `Host`. Do not trust it as a proof of anything, and list the
    /// names that you serve in [`AppOptions::allowed_hosts`].
    ///
    /// ```
    /// use hokuchi::App;
    ///
    /// let mut tenant = App::new();
    /// tenant.get("/", async |c| {
    ///     c.text(format!("Shop of {}", c.param("tenant").unwrap_or_default()))
    /// });
    ///
    /// let mut app = App::new();
    /// app.host(":tenant.example.com", tenant);
    /// app.get("/", async |c| c.text("All shops"));
    /// ```
    ///
    /// # Panics
    ///
    /// Panics if the host name is invalid, if a pattern repeats the name of a parameter in it, or if
    /// the other app has routes for a host name itself.
    pub fn host(&mut self, name: &str, app: Self) -> &mut Self {
        let host = check(name, HostPattern::new(name));
        if app.routes().iter().any(|route| route.host.is_some()) {
            check(name, Err(InvalidPattern::NestedHost))
        }
        self.mount("", Some(host), app)
    }

    fn mount(&mut self, prefix: &str, host: Option<HostPattern>, app: Self) -> &mut Self {
        // Checks everything first, so that a panic leaves no route without its middleware.
        let mut routes = app.router.into_routes();
        for route in &mut routes {
            route.host = route.host.take().or_else(|| host.clone());
            route.pattern = self.full_pattern(prefix, &route.pattern, route.host.as_ref());
            add_outer(&mut route.handler.on_error, &app.on_error);
        }
        let mut middleware = app.middleware.into_routes();
        for route in &mut middleware {
            route.host = route.host.take().or_else(|| host.clone());
            route.pattern = self.full_pattern(prefix, &route.pattern, route.host.as_ref());
            add_outer(&mut route.handler.on_error, &app.on_error);
            route.handler.routes_before += self.router.len();
        }

        for route in app.streamed.into_routes() {
            let host = route.host.or_else(|| host.clone());
            let pattern = self.full_pattern(prefix, &route.pattern, host.as_ref());
            check(
                &pattern,
                self.streamed.add_for_host(None, &pattern, host, ()),
            );
        }
        for route in routes {
            let Route { method, host, .. } = route;
            let added = self
                .router
                .add_for_host(method, &route.pattern, host, route.handler);
            check(&route.pattern, added);
        }
        for route in middleware {
            let added =
                self.middleware
                    .add_for_host(None, &route.pattern, route.host, route.handler);
            check(&route.pattern, added);
        }
        self
    }

    /// Returns all routes and middleware, also those of mounted apps, in matching order.
    ///
    /// The first route that matches wins. A middleware runs for the routes after it.
    ///
    /// ```
    /// use hokuchi::{App, Method};
    ///
    /// let mut app = App::new();
    /// app.middleware("*", async |c, next| Ok(next.run(c).await));
    /// app.get("/users/:id", async |c| c.text("One user"));
    ///
    /// let mut lines = Vec::new();
    /// for route in app.routes() {
    ///     let method = route.method.as_ref().map_or("ALL", Method::as_str);
    ///     let note = if route.is_middleware { " (middleware)" } else { "" };
    ///     lines.push(format!("{method} {}{note}", route.pattern));
    /// }
    /// assert_eq!(lines, ["ALL /* (middleware)", "GET /users/:id"]);
    /// ```
    pub fn routes(&self) -> Vec<RouteInfo<'_>> {
        let routes = self.router.routes();
        let mut all = Vec::new();
        let mut start = 0;
        for next in self.middleware.routes() {
            let end = next.handler.routes_before;
            all.extend(routes[start..end].iter().map(RouteInfo::new));
            all.push(RouteInfo {
                is_middleware: true,
                ..RouteInfo::new(next)
            });
            start = end;
        }
        all.extend(routes[start..].iter().map(RouteInfo::new));
        all
    }

    /// Puts the base path and the prefix of a mounted app in front of a pattern.
    fn full_pattern(&self, prefix: &str, pattern: &str, host: Option<&HostPattern>) -> String {
        let base = &self.base_path;
        let joined = join(prefix, pattern).and_then(|pattern| join(base, &pattern));
        let checked = joined.and_then(|joined| {
            for segment in parse_pattern(&joined)? {
                if let Segment::Param { name, .. } = segment
                    && host.is_some_and(|host| host.params().any(|(other, _)| other == name))
                {
                    return Err(InvalidPattern::DuplicateParam);
                }
            }
            Ok(joined)
        });
        check(&format!("{base}{prefix}{pattern}"), checked)
    }

    /// Handles a request in memory, without a server.
    ///
    /// A `HEAD` request also matches the routes for `GET`. Its response has the header
    /// `content-length`, but no body. An error becomes the response of
    /// [`Error::into_response`], unless [`on_error`](Self::on_error) sets a handler for it.
    pub async fn request(&self, mut request: Request) -> Response {
        let proxies = self.trusted_proxies.as_ref();
        let has_valid_host = proxies.is_none_or(|proxies| proxies.apply(&mut request));
        let method = request.method;
        let mut response = if has_valid_host && self.allows_host(&request) {
            if let Some(method_override) = &self.method_override {
                method_override.apply(&mut request);
            }
            let (next, context) = self.prepare(request);
            next.run(context).await
        } else {
            Response::text("400 Bad Request").with_status(Status::BAD_REQUEST)
        };
        if method == Method::Head {
            remove_body(&mut response);
        }
        if !response.status.allows_body() {
            response.stream = None;
        }
        response
    }

    /// Sends the log to another output than stderr. An app that is mounted in another one uses the log of
    /// the other one.
    ///
    /// ```
    /// use hokuchi::{App, LogFormat, StderrLog};
    ///
    /// let mut app = App::new();
    /// app.log_to(StderrLog(LogFormat::Json));
    /// ```
    pub fn log_to(&mut self, output: impl LogOutput + 'static) -> &mut Self {
        self.set_log(LogTarget::Output(Box::new(output)))
    }

    /// Passes the log to a logging library instead of an output, at once and in the thread of the request. The
    /// library decides about the levels. See [`LogBridge`]. The last call of `log_to` or `log_with` counts.
    pub fn log_with(&mut self, bridge: impl LogBridge + 'static) -> &mut Self {
        self.set_log(LogTarget::Bridge(Box::new(bridge)))
    }

    fn set_log(&mut self, target: LogTarget) -> &mut Self {
        self.log = Arc::new(Log::new(&self.log_levels, target));
        self
    }

    /// Panics if the app gets its state only from the app that it is mounted in.
    pub(crate) fn state(&self) -> &Arc<S> {
        let state = self.state.as_ref();
        state.expect("an app from `App::without_state` must be mounted in one that has a state")
    }

    fn allows_host(&self, request: &Request) -> bool {
        let mut hosts = self.allowed_hosts.iter();
        self.allowed_hosts.is_empty() || hosts.any(|host| host.matches(&request.headers))
    }

    /// Finds the middleware and the handler for a request.
    fn prepare(&self, request: Request) -> (Next<S, V>, Context<S, V>) {
        let methods = match request.method {
            Method::Head => [Method::Head, Method::Get],
            method => [method; 2],
        };
        let found = self
            .router
            .find_route(methods, request.path(), Some(&request.headers));
        let (handler, status) = match found.map(|index| self.router.route(index)) {
            Some(route) => {
                let handler = Step {
                    run: Arc::clone(&route.handler.run),
                    params: Arc::clone(&route.params),
                    on_error: self.error_handlers(&route.handler.on_error),
                };
                (handler, None)
            }
            None => {
                let handler = Step {
                    run: Arc::clone(&self.not_found),
                    params: Arc::default(),
                    on_error: self.error_handlers(&None),
                };
                (handler, Some(Status::NOT_FOUND))
            }
        };

        let mut middleware = Vec::new();
        let indexes = self
            .middleware
            .find_routes(methods, request.path(), Some(&request.headers));
        for index in indexes.into_iter().rev() {
            let route = self.middleware.route(index);
            if found.is_none_or(|found| route.handler.routes_before <= found) {
                middleware.push(Step {
                    run: Arc::clone(&route.handler.run),
                    params: Arc::clone(&route.params),
                    on_error: self.error_handlers(&route.handler.on_error),
                });
            }
        }
        let mut steps = middleware.iter().map(|step| &step.on_error);
        let handles_errors = steps.any(|on_error| on_error.iter().next().is_some())
            || handler.on_error.iter().next().is_some();
        let kept = handles_errors.then(|| Arc::new(Kept::new(&request)));
        // Only a middleware can use these, so the other requests do not pay for the search.
        let allowed = if status.is_some() && !middleware.is_empty() {
            self.router.find_methods(request.path(), &request.headers)
        } else {
            Vec::new()
        };
        let log = LogHandle::new(Arc::clone(&self.log), !middleware.is_empty());
        let next = Next {
            middleware,
            handler,
            status,
            allowed,
            strict: self.router.strict,
            kept: kept.clone(),
        };
        (
            next,
            Context::new(request, Arc::clone(self.state()), kept, log),
        )
    }

    fn error_handlers(&self, mounted: &Option<Arc<[ErrorFn<S, V>]>>) -> ErrorHandlers<S, V> {
        ErrorHandlers {
            mounted: mounted.clone(),
            app: self.on_error.clone(),
        }
    }
}

/// Generates `get`, `post` and the others.
macro_rules! methods {
    ($($name:ident $method:expr, $doc:literal;)*) => {
        impl<S, V> App<S, V>
        where
            S: Send + Sync + 'static,
            V: Default + Send + 'static,
        {
            $(
                #[doc = $doc]
                pub fn $name<F, R>(&mut self, pattern: &str, handler: F) -> &mut Self
                where
                    F: Fn(Context<S, V>) -> R + Send + Sync + 'static,
                    R: Future<Output = Result> + Send + 'static,
                {
                    self.add(&[$method], &[pattern], boxed(handler))
                }
            )*
        }
    };
}

methods! {
    get Some(Method::Get), "Adds a handler for `GET`.";
    post Some(Method::Post), "Adds a handler for `POST`.";
    put Some(Method::Put), "Adds a handler for `PUT`.";
    delete Some(Method::Delete), "Adds a handler for `DELETE`.";
    options Some(Method::Options), "Adds a handler for `OPTIONS`.";
    patch Some(Method::Patch), "Adds a handler for `PATCH`.";
    query Some(Method::Query), "Adds a handler for `QUERY`.";
    all None, "Adds a handler for every method.";
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl<S, V: Default> fmt::Debug for App<S, V> {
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
    if !has_length && response.stream.is_none() {
        let name = b"content-length".iter().copied();
        let length = response.body.len().to_string();
        response.headers.push(name, length.as_bytes());
    }
    response.body = Vec::new();
    response.stream = None;
}

fn check<T>(pattern: &str, result: std::result::Result<T, InvalidPattern>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("invalid route pattern {pattern:?}: {error}"),
    }
}

/// Puts a prefix in front of a pattern. Only `/` itself ends with a `/` there.
fn join(prefix: &str, pattern: &str) -> std::result::Result<String, InvalidPattern> {
    let start = prefix.strip_suffix('/').unwrap_or(prefix);
    if start.ends_with("/*") {
        return Err(InvalidPattern::Prefix);
    }
    // A pattern without a `/` at the start would become a part of the last segment of the prefix.
    let pattern = if pattern == "*" { "/*" } else { pattern };
    parse_pattern(pattern)?;
    let joined = match pattern {
        "/" if !start.is_empty() => start.to_owned(),
        pattern => format!("{start}{pattern}"),
    };
    parse_pattern(&joined)?;
    Ok(joined)
}

/// Adds the error handler of an app to the handlers of a route that it contains.
fn add_outer<S, V: Default>(
    handlers: &mut Option<Arc<[ErrorFn<S, V>]>>,
    outer: &Option<ErrorFn<S, V>>,
) {
    if let Some(outer) = outer {
        let inner = handlers.iter().flat_map(|handlers| handlers.iter());
        *handlers = Some(inner.chain([outer]).cloned().collect());
    }
}

fn boxed<S, V, F, R>(handler: F) -> HandlerFn<S, V>
where
    V: Default,
    F: Fn(Context<S, V>) -> R + Send + Sync + 'static,
    R: Future<Output = Result> + Send + 'static,
{
    Arc::new(move |context| Box::pin(handler(context)))
}
