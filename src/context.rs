use crate::{
    BodyStream, BodyWriter, Error, HttpDate, Input, InvalidHeader, InvalidInput, LogHandle,
    LogLevel, LogValue, Request, Response, Result, Status, ToJson,
    combine::Refused,
    host::host_name,
    input::invalid_input,
    request_id,
    router::{Param, find_param},
    server_timing::Timings,
};
use std::{
    borrow::Cow,
    fmt, mem,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

/// The request that a handler answers, and helpers for the response.
///
/// `S` is the type of the state that all handlers of an app share, and `V` is the type of the values
/// that belong to one request. See [`App::with_state`](crate::App::with_state) for both.
pub struct Context<S = (), V: Default = ()> {
    /// The values of this request. A middleware sets them, and later middleware, the handler, and the
    /// handler of [`App::on_error`](crate::App::on_error) read them. They start with their defaults.
    pub vars: V,
    request: Request,
    state: Arc<S>,
    /// `None` until the first middleware or handler gets the context.
    pub(crate) params: Option<Arc<[Param]>>,
    pub(crate) status: Status,
    /// `None` if the app has no error handler, which is the only one that needs it.
    kept: Option<Arc<Kept<V>>>,
    /// `None` without the middleware that needs them.
    pub(crate) timings: Option<Timings>,
    log: LogHandle,
    /// Where the context goes when a middleware in [`some`](crate::some()) refuses the request, so that
    /// another one can get it.
    pub(crate) refused: Option<Arc<Refused<S, V>>>,
}

/// What an error handler gets from the request, because the handler that fails owns the context.
pub(crate) struct Kept<V> {
    /// The request without its body.
    request: Request,
    /// The values of the last context that ended.
    vars: Mutex<Option<V>>,
    timings: Mutex<Option<Timings>>,
}

impl<V: Default> Kept<V> {
    pub(crate) fn new(request: &Request) -> Self {
        Self {
            request: request.head(),
            vars: Mutex::default(),
            timings: Mutex::default(),
        }
    }

    fn vars(&self) -> MutexGuard<'_, Option<V>> {
        self.vars.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn timings(&self) -> MutexGuard<'_, Option<Timings>> {
        self.timings.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Creates the context of an error handler. A handler that gave its context to a task that still
    /// runs has not returned its values, so they are the defaults then.
    pub(crate) fn context<S>(
        self: &Arc<Self>,
        state: Arc<S>,
        params: Arc<[Param]>,
        status: Status,
        log: LogHandle,
    ) -> Context<S, V> {
        let mut request = self.request.clone();
        if let Some(id) = log.request_id() {
            request
                .headers
                .set(request_id::HEADER, id)
                .expect("valid before");
        }
        Context {
            vars: self.vars().take().unwrap_or_default(),
            request,
            state,
            params: Some(params),
            status,
            kept: Some(Arc::clone(self)),
            timings: self.timings().clone(),
            log,
            refused: None,
        }
    }
}

impl<S, V: Default> Drop for Context<S, V> {
    fn drop(&mut self) {
        if let Some(refused) = self.refused.take() {
            let context = Self {
                vars: mem::take(&mut self.vars),
                request: mem::replace(&mut self.request, Request::empty()),
                state: Arc::clone(&self.state),
                params: self.params.take(),
                status: self.status,
                kept: self.kept.take(),
                timings: self.timings.take(),
                log: self.log.clone(),
                refused: refused.outer(),
            };
            return refused.put(context);
        }
        if let Some(kept) = &self.kept {
            *kept.vars() = Some(mem::take(&mut self.vars));
        }
    }
}

impl<S, V: Default> fmt::Debug for Context<S, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Context")
            .field("request", &self.request)
            .finish_non_exhaustive()
    }
}

impl<S, V: Default> Context<S, V> {
    pub(crate) fn new(
        request: Request,
        state: Arc<S>,
        kept: Option<Arc<Kept<V>>>,
        log: LogHandle,
    ) -> Self {
        Self {
            vars: V::default(),
            request,
            state,
            params: None,
            status: Status::OK,
            kept,
            timings: None,
            log,
            refused: None,
        }
    }

    pub(crate) fn set_request_id(&mut self, id: &[u8]) -> std::result::Result<(), InvalidHeader> {
        self.request.headers.set(request_id::HEADER, id)?;
        self.log.set_request_id(id);
        Ok(())
    }

    /// Hides a header of the request from the handlers that come next.
    pub(crate) fn remove_header(&mut self, name: &str) {
        self.request.headers.remove(name);
    }

    pub(crate) fn log_handle_ref(&self) -> &LogHandle {
        &self.log
    }

    /// Returns the log of the app with the ID of this request, for code that has no context.
    ///
    /// ```
    /// use hokuchi::{App, LogLevel, Status};
    ///
    /// let mut app = App::new();
    /// app.middleware("*", async |c, next| {
    ///     let log = c.log_handle();
    ///     let response = next.run(c).await;
    ///     if response.status == Status::NOT_FOUND {
    ///         log.log(LogLevel::Debug, "routes", "nothing found", &[]);
    ///     }
    ///     Ok(response)
    /// });
    /// ```
    pub fn log_handle(&self) -> LogHandle {
        self.log.clone()
    }

    /// Adds a record to the log, if [`AppOptions::log_levels`](crate::AppOptions::log_levels) allows it. After
    /// [`App::log_with`](crate::App::log_with), the logging library decides instead.
    ///
    /// The target is the part of your program that the record comes from, such as `orders`. The record
    /// also gets the field `request_id`, if the middleware [`request_id`](crate::request_id()) has run.
    ///
    /// ```
    /// use hokuchi::{App, LogLevel};
    ///
    /// let mut app = App::new();
    /// app.post("/orders", async |c| {
    ///     let fields = [("id", 7.into()), ("user", "Mio".into())];
    ///     c.log(LogLevel::Info, "orders", "order created", &fields);
    ///     c.text("Thank you")
    /// });
    /// ```
    pub fn log(
        &self,
        level: LogLevel,
        target: &'static str,
        message: &str,
        fields: &[(&'static str, LogValue<'_>)],
    ) {
        self.log.log(level, target, message, fields);
    }

    /// Lets [`add_timing`](Self::add_timing) keep the steps, unless it does already.
    pub(crate) fn start_timings(&mut self) -> Option<Timings> {
        if self.timings.is_some() {
            return None;
        }
        let timings = Timings::default();
        self.set_timings(Some(timings.clone()));
        Some(timings)
    }

    pub(crate) fn set_timings(&mut self, timings: Option<Timings>) {
        if let Some(kept) = &self.kept {
            kept.timings().clone_from(&timings);
        }
        self.timings = timings;
    }

    /// Adds a step to the header of [`server_timing`](crate::server_timing()). It does nothing without
    /// that middleware.
    ///
    /// The name can have the characters of a header name. A `_` replaces each other one.
    pub fn add_timing(&self, name: &str, time: Duration) {
        if let Some(timings) = &self.timings {
            timings.add(name, time);
        }
    }

    /// Returns when the server read the request, from [`Request::time`].
    ///
    /// Without a server, a test has to set that time. Otherwise this is an error, and the client gets the status
    /// 500.
    ///
    /// ```
    /// use hokuchi::{App, HttpDate, Method, Request};
    /// use hokuchi_runtime::block_on;
    ///
    /// let mut app = App::new();
    /// app.get("/time", async |c| c.text(c.now()?.to_string()));
    ///
    /// let mut request = Request::new(Method::Get, "/time")?;
    /// request.time = Some(HttpDate::from_unix_seconds(784_111_777)?);
    /// let response = block_on(app.request(request))?;
    /// assert_eq!(response.body, b"Sun, 06 Nov 1994 08:49:37 GMT");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn now(&self) -> Result<HttpDate> {
        let error = || {
            Error::new(
                "the request has no time: the clock of the system is far off, or a test did not set `Request::time`",
            )
        };
        self.request.time.ok_or_else(error)
    }

    /// Returns the state that all handlers of the app share.
    pub fn state(&self) -> &S {
        &self.state
    }

    pub(crate) fn shared_state(&self) -> Arc<S> {
        Arc::clone(&self.state)
    }

    /// Returns the request.
    pub fn request(&self) -> &Request {
        &self.request
    }

    /// Takes the body out of the request, which has an empty body afterwards.
    pub fn take_body(&mut self) -> Vec<u8> {
        mem::take(&mut self.request.body)
    }

    /// Waits for the next piece of the request body. It returns `None` after the last one.
    ///
    /// A path of [`App::stream_requests`](crate::App::stream_requests) gets the pieces as the client sends
    /// them. The next one stays with the client until the handler reads it. Any other path gets the whole body
    /// as one piece.
    ///
    /// The error has the status that fits, such as 408 for a client that is too slow, so a handler can return it
    /// with `?`. After an error, the body has ended too soon, and further calls return `None`.
    ///
    /// ```
    /// use hokuchi::App;
    ///
    /// let mut app = App::new();
    /// app.stream_requests("/count");
    /// app.post("/count", async |mut c| {
    ///     let mut lines = 0;
    ///     while let Some(piece) = c.read().await? {
    ///         lines += piece.iter().filter(|byte| **byte == b'\n').count();
    ///     }
    ///     c.text(lines.to_string())
    /// });
    /// ```
    pub async fn read(&mut self) -> Result<Option<Vec<u8>>> {
        if !self.request.body.is_empty() {
            return Ok(Some(self.take_body()));
        }
        match &mut self.request.stream {
            Some(stream) => stream.next().await.transpose(),
            None => Ok(None),
        }
    }

    /// Takes the rest of a streamed body out of the request, for example for the producer of
    /// [`stream`](Self::stream). It is `None` for a path without
    /// [`App::stream_requests`](crate::App::stream_requests), and for a request without a body. A body
    /// in chunks can still turn out to be empty.
    ///
    /// Read it to the end or drop it. The server reads nothing else from the client before that, so it does
    /// not notice when the client leaves.
    pub fn take_stream(&mut self) -> Option<BodyStream> {
        self.request.stream.take()
    }

    /// Reads the rest of the request body into [`Request::body`], for example for [`Request::json`].
    ///
    /// It fails with the status 413 if the body has more than `limit` bytes.
    ///
    /// ```
    /// use hokuchi::{App, Status};
    ///
    /// let mut app = App::new();
    /// app.stream_requests("/notes");
    /// app.post("/notes", async |mut c| {
    ///     if c.request().headers.get("authorization").is_none() {
    ///         // The client has not sent the body yet if it waits for the status 100.
    ///         c.status(Status::UNAUTHORIZED);
    ///         return c.text("Sign in first");
    ///     }
    ///     c.collect(50_000_000).await?;
    ///     c.text(format!("{} bytes", c.request().body.len()))
    /// });
    /// ```
    pub async fn collect(&mut self, limit: usize) -> Result<()> {
        let mut body = Vec::new();
        while let Some(piece) = self.read().await? {
            if piece.len() > limit - body.len() {
                return Err(Error::from_status(Status::CONTENT_TOO_LARGE));
            }
            body.extend_from_slice(&piece);
        }
        self.request.body = body;
        Ok(())
    }

    /// Returns the decoded value of a path parameter, such as `id` for the pattern `/users/:id`.
    ///
    /// It is `None` for an optional parameter that the path does not have. An incomplete percent code
    /// stays as it is, and invalid UTF-8 becomes U+FFFD.
    ///
    /// It also returns the parameters of a host name, in small letters. See [`App::host`](crate::App::host).
    pub fn param(&self, name: &str) -> Option<Cow<'_, str>> {
        param_of(&self.request, self.params.as_deref()?, name)
    }

    /// Reads the input of the request into typed values, before the handler uses it.
    ///
    /// `read` gets an [`Input`] for the path, the query, the headers and the body. If anything is missing or
    /// wrong, this returns an error, so that `?` stops the handler. The client then gets the status 400 with a
    /// [`Problem`](crate::Problem) that names every wrong value. To send something else, use
    /// [`valid_or`](Self::valid_or).
    ///
    /// ```
    /// use hokuchi::{App, Input};
    ///
    /// struct Search {
    ///     category: String,
    ///     page: Option<u32>,
    /// }
    ///
    /// fn search(input: &mut Input<'_>) -> Option<Search> {
    ///     let category = input.param("category");
    ///     let page = input.query("page");
    ///     Some(Search { category: category?, page: page? })
    /// }
    ///
    /// let mut app = App::new();
    /// app.get("/shop/:category", async |c| {
    ///     let Search { category, page } = c.valid(search)?;
    ///     c.text(format!("{category}, page {}", page.unwrap_or(1)))
    /// });
    /// ```
    pub fn valid<T>(&self, read: impl FnOnce(&mut Input<'_>) -> Option<T>) -> Result<T> {
        self.valid_or(read, |errors| invalid_input(&errors))
    }

    /// Does the same as [`valid`](Self::valid), with an error of your own for wrong input.
    ///
    /// The list is empty if `read` returns `None` without an [`Input::refuse`] of its own.
    ///
    /// ```
    /// use hokuchi::{App, Error, Status};
    ///
    /// let mut app = App::new();
    /// app.get("/posts/:id", async |c| {
    ///     let no_post = |_| Error::http(Status::NOT_FOUND, "No such post");
    ///     let id = c.valid_or(|input| input.param::<u32>("id"), no_post)?;
    ///     c.text(format!("Post {id}"))
    /// });
    /// ```
    pub fn valid_or<T>(
        &self,
        read: impl FnOnce(&mut Input<'_>) -> Option<T>,
        error: impl FnOnce(Vec<InvalidInput>) -> Error,
    ) -> Result<T> {
        let mut input = Input::new(&self.request, self.params.as_deref().unwrap_or_default());
        let value = read(&mut input);
        match value {
            Some(value) if input.errors.is_empty() => Ok(value),
            _ => Err(error(input.errors)),
        }
    }

    /// Sets the status of the response that [`text`](Self::text), [`html`](Self::html), [`json`](Self::json),
    /// [`json_text`](Self::json_text), [`file`](Self::file) or [`files`](Self::files) creates.
    pub fn status(&mut self, status: Status) {
        self.status = status;
    }

    /// Creates a plain text response.
    pub fn text(&self, body: impl Into<String>) -> Result {
        Ok(Response::text(body).with_status(self.status))
    }

    /// Creates an HTML response. The caller escapes the text in it.
    pub fn html(&self, body: impl Into<String>) -> Result {
        Ok(Response::html(body).with_status(self.status))
    }

    /// Creates a JSON response from a value. See [`Request::json`] for the opposite.
    pub fn json(&self, value: &(impl ToJson + ?Sized)) -> Result {
        Ok(Response::json(value).with_status(self.status))
    }

    /// Creates a JSON response from a text that is JSON already.
    pub fn json_text(&self, body: impl Into<String>) -> Result {
        Ok(Response::json_text(body).with_status(self.status))
    }

    /// Creates a response whose body the producer writes over time. It has no `content-type`.
    ///
    /// The server sends each piece at once, and [`BodyWriter::write`] waits while the client is slower than
    /// the producer. When the client is gone, the server drops the producer at its next `await`. When the
    /// producer fails or panics, the status is already on its way, so the server closes the connection in the
    /// middle of the body, and the client notices that a part is missing.
    ///
    /// ```
    /// use hokuchi::App;
    ///
    /// let mut app = App::new();
    /// app.get("/countdown", async |c| {
    ///     let mut response = c.stream(async |mut out| {
    ///         for number in (1..=3).rev() {
    ///             out.write(format!("{number}\n")).await?;
    ///         }
    ///         Ok(())
    ///     })?;
    ///     response.headers.append("content-type", "text/plain")?;
    ///     Ok(response)
    /// });
    /// ```
    pub fn stream<F>(&self, producer: impl FnOnce(BodyWriter) -> F) -> Result
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        let mut response = Response::new(self.status);
        response.stream = Some(BodyStream::with_log(
            Some(self.log.clone()),
            false,
            producer,
        ));
        Ok(response)
    }

    /// Creates a response with the status 302 that sends the client to another URL.
    ///
    /// Characters outside ASCII are percent-encoded. The caller encodes everything else.
    pub fn redirect(&self, location: &str) -> Result {
        Ok(Response::redirect(location)?)
    }
}

/// Returns the decoded value of a parameter of the path or of the host name.
pub(crate) fn param_of<'a>(
    request: &'a Request,
    params: &[Param],
    name: &str,
) -> Option<Cow<'a, str>> {
    find_param(params, request.path(), || host_name(&request.headers), name)
}
