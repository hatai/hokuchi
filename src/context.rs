use crate::{
    Request, Response, Result, Status,
    router::{Param, find_param},
};
use std::{borrow::Cow, sync::Arc};

/// The request that a handler answers, and helpers for the response.
#[derive(Debug)]
pub struct Context {
    /// The request.
    pub request: Request,
    params: Arc<[Param]>,
    status: Status,
}

impl Context {
    pub(crate) fn new(request: Request, params: Arc<[Param]>, status: Status) -> Self {
        Self {
            request,
            params,
            status,
        }
    }

    /// Returns the decoded value of a path parameter, such as `id` for the pattern `/users/:id`.
    ///
    /// An incomplete percent code stays as it is, and invalid UTF-8 becomes U+FFFD.
    pub fn param(&self, name: &str) -> Option<Cow<'_, str>> {
        find_param(&self.params, self.request.path(), name)
    }

    /// Sets the status of the response that [`text`](Self::text), [`html`](Self::html) or
    /// [`json`](Self::json) creates.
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

    /// Creates a JSON response. The body must be JSON already.
    pub fn json(&self, body: impl Into<String>) -> Result {
        Ok(Response::json(body).with_status(self.status))
    }

    /// Creates a response with the status 302 that sends the client to another URL.
    ///
    /// Characters outside ASCII are percent-encoded. The caller encodes everything else.
    pub fn redirect(&self, location: &str) -> Result {
        Ok(Response::redirect(location)?)
    }
}
