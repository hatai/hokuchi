use crate::{
    BodyStream, BodyWriter, InvalidHeader, Request, Response, Result, Status, ToJson,
    host::host_name,
    request_id,
    router::{Param, find_param},
    server_timing::Timings,
};
use std::{
    borrow::Cow,
    fmt, mem,
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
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
    status: Status,
    /// `None` if the app has no error handler, which is the only one that needs it.
    kept: Option<Arc<Kept<V>>>,
    /// `None` without the middleware that needs them.
    timings: Option<Timings>,
}

/// What an error handler gets from the request, because the handler that fails owns the context.
pub(crate) struct Kept<V> {
    /// The request without its body.
    request: Request,
    /// The values of the last context that ended.
    vars: Mutex<Option<V>>,
    /// The ID, if a middleware has set one.
    request_id: OnceLock<Vec<u8>>,
    timings: OnceLock<Timings>,
}

impl<V: Default> Kept<V> {
    pub(crate) fn new(request: &Request) -> Self {
        Self {
            request: request.head(),
            vars: Mutex::default(),
            request_id: OnceLock::new(),
            timings: OnceLock::new(),
        }
    }

    fn vars(&self) -> MutexGuard<'_, Option<V>> {
        self.vars.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Creates the context of an error handler. A handler that gave its context to a task that still
    /// runs has not returned its values, so they are the defaults then.
    pub(crate) fn context<S>(
        self: &Arc<Self>,
        state: Arc<S>,
        params: Arc<[Param]>,
        status: Status,
    ) -> Context<S, V> {
        let mut request = self.request.clone();
        if let Some(id) = self.request_id.get() {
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
            timings: self.timings.get().cloned(),
        }
    }
}

impl<S, V: Default> Drop for Context<S, V> {
    fn drop(&mut self) {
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
    pub(crate) fn new(request: Request, state: Arc<S>, kept: Option<Arc<Kept<V>>>) -> Self {
        Self {
            vars: V::default(),
            request,
            state,
            params: None,
            status: Status::OK,
            kept,
            timings: None,
        }
    }

    pub(crate) fn set_request_id(&mut self, id: &[u8]) -> std::result::Result<(), InvalidHeader> {
        self.request.headers.set(request_id::HEADER, id)?;
        if let Some(kept) = &self.kept {
            let _ = kept.request_id.set(id.to_vec());
        }
        Ok(())
    }

    /// Lets [`add_timing`](Self::add_timing) keep the steps, unless it does already.
    pub(crate) fn start_timings(&mut self) -> Option<Timings> {
        if self.timings.is_some() {
            return None;
        }
        let timings = Timings::default();
        if let Some(kept) = &self.kept {
            let _ = kept.timings.set(timings.clone());
        }
        self.timings = Some(timings.clone());
        Some(timings)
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

    /// Returns the decoded value of a path parameter, such as `id` for the pattern `/users/:id`.
    ///
    /// It is `None` for an optional parameter that the path does not have. An incomplete percent code
    /// stays as it is, and invalid UTF-8 becomes U+FFFD.
    ///
    /// It also returns the parameters of a host name, in small letters. See [`App::host`](crate::App::host).
    pub fn param(&self, name: &str) -> Option<Cow<'_, str>> {
        let host = || host_name(&self.request.headers);
        find_param(self.params.as_deref()?, self.request.path(), host, name)
    }

    /// Sets the status of the response that [`text`](Self::text), [`html`](Self::html),
    /// [`json`](Self::json) or [`json_text`](Self::json_text) creates.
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
        response.stream = Some(BodyStream::new(producer));
        Ok(response)
    }

    /// Creates a response with the status 302 that sends the client to another URL.
    ///
    /// Characters outside ASCII are percent-encoded. The caller encodes everything else.
    pub fn redirect(&self, location: &str) -> Result {
        Ok(Response::redirect(location)?)
    }
}
