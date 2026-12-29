use crate::{
    Request, Response, Result, Status, ToJson,
    host::host_name,
    router::{Param, find_param},
};
use std::{borrow::Cow, mem, sync::Arc};

/// The request that a handler answers, and helpers for the response.
#[derive(Debug)]
pub struct Context {
    request: Request,
    /// `None` until the first middleware or handler gets the context.
    pub(crate) params: Option<Arc<[Param]>>,
    status: Status,
}

impl Context {
    pub(crate) fn new(request: Request, params: Option<Arc<[Param]>>, status: Status) -> Self {
        Self {
            request,
            params,
            status,
        }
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
