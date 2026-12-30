use crate::{Context, Error, Response, Result, Status, ToJson, to_json};

/// The details of an error as JSON, in the format `application/problem+json` of RFC 9457.
///
/// ```
/// use hokuchi::{App, Problem, Status};
///
/// let mut app = App::new();
/// app.post("/orders", async |_| {
///     let problem = Problem::new(Status::FORBIDDEN, "Your balance is 30, but this costs 50.")
///         .with("type", "https://example.com/problems/balance")
///         .with("balance", &30);
///     Err(problem.into_error())
/// });
/// ```
///
/// The client gets this body with the status 403:
///
/// ```json
/// {"title":"Forbidden","status":403,"detail":"Your balance is 30, but this costs 50.",
/// "type":"https://example.com/problems/balance","balance":30}
/// ```
#[derive(Clone, Debug)]
pub struct Problem {
    status: Status,
    detail: String,
    /// The names, and the values as JSON.
    fields: Vec<(String, String)>,
}

impl Problem {
    /// Creates the details of an error from its status and an explanation for the client.
    ///
    /// The `title` is the text of the status, if hokuchi has a constant for it.
    pub fn new(status: Status, detail: impl Into<String>) -> Self {
        let detail = detail.into();
        let problem = Self::without_detail(status).with("detail", &detail);
        Self { detail, ..problem }
    }

    fn without_detail(status: Status) -> Self {
        let problem = Self {
            status,
            detail: status.reason().into(),
            fields: Vec::new(),
        };
        let problem = match status.reason() {
            "" => problem,
            title => problem.with("title", title),
        };
        problem.with("status", &status.code())
    }

    /// Sets a field: `type`, `title`, `instance`, or one of your own. It replaces a field with the same
    /// name.
    #[must_use]
    pub fn with(mut self, name: &str, value: &(impl ToJson + ?Sized)) -> Self {
        let value = to_json(value);
        match self.fields.iter_mut().find(|field| field.0 == name) {
            Some(field) => field.1 = value,
            None => self.fields.push((name.into(), value)),
        }
        self
    }

    /// Returns the response, for a handler that does not fail.
    pub fn into_response(self) -> Response {
        let fields = self.fields.iter();
        let fields = fields.map(|(name, value)| format!("{}:{value}", to_json(name)));
        let body = format!("{{{}}}", fields.collect::<Vec<_>>().join(","));
        Response::with_type("application/problem+json", body).with_status(self.status)
    }

    /// Returns an error that the client gets as this problem. Its message is the explanation.
    pub fn into_error(self) -> Error {
        Error::http(self.status, self.detail.clone()).with_response(self.into_response())
    }
}

/// A handler for [`App::on_error`](crate::App::on_error) that answers every error as a [`Problem`].
///
/// The client gets the status and the message of [`Error::http`], and only the status 500 for any other
/// error. An error that has a response of its own gives that one. The reason for an error goes to
/// the log, as without this handler.
///
/// ```
/// use hokuchi::{App, problem_details};
///
/// let mut app = App::new();
/// app.on_error(problem_details);
/// ```
pub async fn problem_details<S, V: Default>(error: Error, c: Context<S, V>) -> Result {
    error.log(c.log_handle_ref());
    if error.has_response() {
        return Ok(error.into_response());
    }
    let problem = match error.status() {
        Some(status) => Problem::new(status, error.to_string()),
        None => Problem::without_detail(Status::INTERNAL_SERVER_ERROR),
    };
    Ok(problem.into_response())
}
