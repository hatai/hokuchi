use crate::{App, Request, Response, cookie_jar::CookieJar, host::host_name, redirect::follow};
use std::time::SystemTime;

/// Sends requests to an [`App`] in memory, and keeps the cookies between them like a browser.
///
/// ```
/// use hokuchi::{App, Cookie, Method, Request, TestClient};
/// use hokuchi_runtime::block_on;
///
/// let mut app = App::new();
/// app.post("/login", async |c| {
///     let mut response = c.redirect("/")?;
///     response.set_cookie(&Cookie::new("user", "Mio"))?;
///     Ok(response)
/// });
/// app.get("/", async |c| c.text(format!("Hello {}", c.request().cookie("user").unwrap_or("stranger"))));
///
/// let mut client = TestClient::new();
/// client.max_redirects = 5;
/// let response = block_on(client.request(&app, Request::new(Method::Post, "/login")?))?;
/// assert_eq!(response.body, b"Hello Mio");
/// assert_eq!(client.cookie("user"), Some("Mio"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// Each client has its own cookies, so a test with two users needs two clients.
///
/// The client differs from a browser in these points:
///
/// - Every request counts as sent over HTTPS from a page of the same site. So a cookie with `Secure`
///   works, and `SameSite` holds back no cookie.
/// - It does not know which domains are open to everyone. A browser ignores a cookie for the domain `com`.
#[derive(Clone, Debug, Default)]
pub struct TestClient {
    /// The number of redirects that the client follows for one request. The default is 0. After the last
    /// one, [`request`](Self::request) returns the next redirect as it is.
    pub max_redirects: usize,
    jar: CookieJar,
}

impl TestClient {
    /// Creates a client without cookies, which follows no redirects.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sends a request with the cookies that fit, and keeps the cookies of the response.
    ///
    /// A request without the header `host` goes to `localhost`. If the request has the header `cookie`, the
    /// app gets those cookies too, and sees them first.
    ///
    /// The client follows a redirect only to the same host, because the app may not serve another one. It
    /// changes the method like a browser: `POST` becomes `GET` after the status 301 or 302, and every
    /// method except `HEAD` does after 303. The body stays behind then. If [`Request::stream`] would have to
    /// go along, the client returns the redirect, because it cannot send such a body twice.
    pub async fn request<S, V>(&mut self, app: &App<S, V>, mut request: Request) -> Response
    where
        S: Send + Sync + 'static,
        V: Default + Send + 'static,
    {
        if request.headers.get("host").is_none() {
            request.headers.push(b"host".iter().copied(), b"localhost");
        }
        let mut redirects = 0;
        loop {
            let response = self.send(app, &request).await;
            if redirects == self.max_redirects {
                return response;
            }
            let Some(next) = follow(&request, &response) else {
                return response;
            };
            request = next;
            redirects += 1;
        }
    }

    async fn send<S, V>(&mut self, app: &App<S, V>, request: &Request) -> Response
    where
        S: Send + Sync + 'static,
        V: Default + Send + 'static,
    {
        let Some(host) = host_name(&request.headers) else {
            // A browser cannot send a host that is not UTF-8, so no cookie belongs to it.
            return app.request(request.clone()).await;
        };
        let host = host.to_ascii_lowercase();
        let mut sent = request.clone();
        if let Some(cookies) = self.jar.header(&host, request.path(), unix_seconds()) {
            let name = b"cookie".iter().copied();
            sent.headers.push(name, cookies.as_bytes());
        }
        let response = app.request(sent).await;
        let now = unix_seconds();
        for cookie in response.headers.get_all("set-cookie") {
            self.jar.store(cookie, &host, request.path(), now);
        }
        response
    }

    /// Returns the value of a cookie that the client keeps, without decoding.
    ///
    /// If it has several cookies with the name, for different paths or hosts, this returns the oldest one.
    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.jar.get(name, unix_seconds())
    }
}

fn unix_seconds() -> i64 {
    let time = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    time.map_or(0, |time| time.as_secs() as i64)
}
