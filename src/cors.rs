use crate::{
    Context, Error, Method, Next, Response, Result, Status, headers::is_name, middleware::BoxFuture,
};
use std::sync::Arc;

/// Which pages of other origins can use an app from a browser. See [`cors`].
///
/// An origin is the scheme, the host and the port of a page, such as `https://example.com` or
/// `http://localhost:5173`, without a slash at the end.
///
/// ```
/// use hokuchi::Cors;
///
/// let mut options = Cors::origins(["https://example.com"]);
/// options.max_age = Some(600);
/// ```
#[derive(Clone, Debug)]
pub struct Cors {
    /// `None` allows every origin.
    origins: Option<Vec<String>>,
    has_credentials: bool,
    /// The methods that a page can use. The default is `GET`, `HEAD`, `PUT`, `POST`, `DELETE`, `PATCH`
    /// and `QUERY`.
    pub methods: Vec<Method>,
    /// The request headers that a page can set. The default is empty, which allows the ones that the
    /// browser asks for.
    pub headers: Vec<String>,
    /// The response headers that a page can read, besides the few that it always can. The default is
    /// empty.
    pub exposed_headers: Vec<String>,
    /// How many seconds the browser can keep the answer to a preflight request.
    pub max_age: Option<u64>,
}

impl Cors {
    fn new(origins: Option<Vec<String>>, has_credentials: bool) -> Self {
        Self {
            origins,
            has_credentials,
            methods: vec![
                Method::Get,
                Method::Head,
                Method::Put,
                Method::Post,
                Method::Delete,
                Method::Patch,
                Method::Query,
            ],
            headers: Vec::new(),
            exposed_headers: Vec::new(),
            max_age: None,
        }
    }

    /// Allows the pages of every origin, without credentials.
    pub fn any_origin() -> Self {
        Self::new(None, false)
    }

    /// Allows the pages of these origins, without credentials.
    pub fn origins<T: Into<String>>(origins: impl IntoIterator<Item = T>) -> Self {
        Self::new(Some(origins.into_iter().map(Into::into).collect()), false)
    }

    /// Allows the pages of these origins to send credentials, such as cookies, and to read the answers.
    /// They can then do everything that the user can do.
    ///
    /// No function allows this for every origin, because then any page could act for the user.
    pub fn origins_with_credentials<T: Into<String>>(origins: impl IntoIterator<Item = T>) -> Self {
        Self {
            has_credentials: true,
            ..Self::origins(origins)
        }
    }
}

/// The values of the headers, which are the same for each request.
struct Values {
    /// A name in the options that no header can have.
    invalid_name: Option<String>,
    options: Cors,
    methods: String,
    headers: String,
    exposed_headers: String,
}

/// Creates a middleware that lets pages of other origins use the app from a browser.
///
/// A browser asks with a preflight request before it sends a request that a form could not send. The
/// middleware answers it with the status 204, so no handler runs. A preflight request has the method
/// `OPTIONS` and the headers `origin` and `access-control-request-method`. Any other `OPTIONS` request
/// goes on to the handler.
///
/// This does not protect the app. A request that a form can send reaches the handler from every page,
/// and only the browser hides the response.
///
/// ```
/// use hokuchi::{App, Cors, cors};
///
/// let mut app = App::new();
/// app.middleware("/public/*", cors(Cors::any_origin()));
/// app.middleware("/api/*", cors(Cors::origins_with_credentials(["https://example.com"])));
/// app.get("/api/users", async |c| c.text("All users"));
/// ```
///
/// Each request gets an error if the options have an invalid name of a header.
pub fn cors<S, V>(options: Cors) -> impl Fn(Context<S, V>, Next<S, V>) -> BoxFuture + Clone
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    let mut names = options.headers.iter().chain(&options.exposed_headers);
    let invalid_name = names.find(|name| !is_name(name.as_bytes())).cloned();
    let methods: Vec<_> = options.methods.iter().map(Method::as_str).collect();
    let values = Arc::new(Values {
        invalid_name,
        methods: methods.join(", "),
        headers: options.headers.join(", "),
        exposed_headers: options.exposed_headers.join(", "),
        options,
    });
    move |context, next| Box::pin(run(Arc::clone(&values), context, next))
}

async fn run<S, V>(values: Arc<Values>, context: Context<S, V>, next: Next<S, V>) -> Result
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    if let Some(name) = &values.invalid_name {
        return Err(Error::new(format!("invalid header name \"{name}\"")));
    }
    let options = &values.options;
    let request = context.request();
    let origin = request.headers.get("origin");
    let allowed = match &options.origins {
        None => Some(b"*".to_vec()),
        Some(origins) => origin
            .filter(|origin| origins.iter().any(|known| known.as_bytes() == *origin))
            .map(<[u8]>::to_vec),
    };
    let is_preflight = request.method == Method::Options
        && origin.is_some()
        && request
            .headers
            .get("access-control-request-method")
            .is_some();
    let mut response = if is_preflight {
        let mut response = Response::new(Status::NO_CONTENT);
        if allowed.is_some() {
            let asked = request.headers.get("access-control-request-headers");
            values.allow(asked, &mut response)?;
        }
        response
    } else {
        next.run(context).await
    };
    let headers = &mut response.headers;
    if let Some(origin) = allowed {
        headers.set("access-control-allow-origin", origin)?;
        if options.has_credentials {
            headers.set("access-control-allow-credentials", "true")?;
        }
        if !is_preflight && !values.exposed_headers.is_empty() {
            headers.set("access-control-expose-headers", &values.exposed_headers)?;
        }
    }
    if options.origins.is_some() {
        // A cache must not give the answer for one origin to another one.
        headers.append("vary", "origin")?;
    }
    Ok(response)
}

impl Values {
    /// Tells the browser what it can send after its preflight request.
    fn allow(&self, asked: Option<&[u8]>, response: &mut Response) -> Result<()> {
        let headers = &mut response.headers;
        headers.set("access-control-allow-methods", &self.methods)?;
        if !self.headers.is_empty() {
            headers.set("access-control-allow-headers", &self.headers)?;
        } else if let Some(asked) = asked {
            headers.set("access-control-allow-headers", asked)?;
            headers.append("vary", "access-control-request-headers")?;
        }
        if let Some(seconds) = self.options.max_age {
            headers.set("access-control-max-age", seconds.to_string())?;
        }
        Ok(())
    }
}
