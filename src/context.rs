use crate::{
    Request, Response, Result, Status, ToJson,
    host::host_name,
    router::{Param, find_param},
};
use std::{
    borrow::Cow,
    fmt, mem,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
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
}

/// What an error handler gets from the request, because the handler that fails owns the context.
pub(crate) struct Kept<V> {
    /// The request without its body.
    request: Request,
    /// The values of the last context that ended.
    vars: Mutex<Option<V>>,
}

impl<V: Default> Kept<V> {
    pub(crate) fn new(request: &Request) -> Self {
        Self {
            request: request.head(),
            vars: Mutex::default(),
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
        Context {
            vars: self.vars().take().unwrap_or_default(),
            request: self.request.clone(),
            state,
            params: Some(params),
            status,
            kept: Some(Arc::clone(self)),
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

    /// Creates a response with the status 302 that sends the client to another URL.
    ///
    /// Characters outside ASCII are percent-encoded. The caller encodes everything else.
    pub fn redirect(&self, location: &str) -> Result {
        Ok(Response::redirect(location)?)
    }
}
