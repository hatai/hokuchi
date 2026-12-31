use crate::{Context, Error, Headers, Next, middleware::BoxFuture};
use std::sync::Arc;

/// The headers that [`secure_headers`] sets. A field with the name of a header has its value, and `None`
/// leaves the header out.
///
/// ```
/// use hokuchi::SecureHeaders;
///
/// let options = SecureHeaders {
///     x_frame_options: Some("DENY".into()),
///     strict_transport_security: None,
///     ..SecureHeaders::default()
/// };
/// ```
#[derive(Clone, Debug)]
pub struct SecureHeaders {
    /// `Cross-Origin-Embedder-Policy`. The page can then only load files of other sites that allow it.
    /// The default is `None`, because this breaks many pages.
    pub cross_origin_embedder_policy: Option<String>,
    /// `Cross-Origin-Resource-Policy`. Pages of other origins cannot load the response as an image or a
    /// script, where a leak of the processor could show it to them. The default is `same-origin`.
    pub cross_origin_resource_policy: Option<String>,
    /// `Cross-Origin-Opener-Policy`. A page of another origin that opened this page, or that this page
    /// opened, cannot reach its window. The default is `same-origin`.
    pub cross_origin_opener_policy: Option<String>,
    /// `Origin-Agent-Cluster`. Asks the browser to keep the page apart from the pages of other subdomains.
    /// The default is `?1`.
    pub origin_agent_cluster: Option<String>,
    /// `Referrer-Policy`. The links of the page do not tell other sites its URL. The default is
    /// `no-referrer`.
    pub referrer_policy: Option<String>,
    /// `Strict-Transport-Security`. After the first visit with HTTPS, the browser never uses HTTP, where
    /// others in the network could read and change everything. Browsers ignore it without HTTPS. The
    /// default is `max-age=15552000; includeSubDomains`, which is 180 days, also for all subdomains.
    pub strict_transport_security: Option<String>,
    /// `X-Content-Type-Options`. The browser does not guess the type of a file, so it does not run an
    /// upload with a harmless type as a script. The default is `nosniff`.
    pub x_content_type_options: Option<String>,
    /// `X-DNS-Prefetch-Control`. The browser does not look up the hosts of the links before a click, which
    /// would tell others in the network what the page has. The default is `off`.
    pub x_dns_prefetch_control: Option<String>,
    /// `X-Download-Options`. Internet Explorer 8 does not open a download as a page of this site. The
    /// default is `noopen`.
    pub x_download_options: Option<String>,
    /// `X-Frame-Options`. Pages of other origins cannot show the page in a frame, where they could trick the
    /// user into a click. The default is `SAMEORIGIN`.
    pub x_frame_options: Option<String>,
    /// `X-Permitted-Cross-Domain-Policies`. Flash and Acrobat do not read data of this site for documents of
    /// other sites. The default is `none`.
    pub x_permitted_cross_domain_policies: Option<String>,
    /// `X-XSS-Protection`. Turns off a filter of old browsers that attackers could use. The default is `0`.
    pub x_xss_protection: Option<String>,
    /// `Permissions-Policy`. Takes features such as the camera away from the page and its frames, as in
    /// `camera=(), geolocation=(self)`. The default is `None`.
    pub permissions_policy: Option<String>,
    /// Whether to replace a header that the response already has. The default is `true`.
    pub overwrite: bool,
    /// Whether to remove the header `X-Powered-By`, which tells attackers what the server runs. hokuchi
    /// never sets it itself. The default is `true`.
    pub remove_powered_by: bool,
}

impl Default for SecureHeaders {
    fn default() -> Self {
        let value = |value: &str| Some(value.to_owned());
        Self {
            cross_origin_embedder_policy: None,
            cross_origin_resource_policy: value("same-origin"),
            cross_origin_opener_policy: value("same-origin"),
            origin_agent_cluster: value("?1"),
            referrer_policy: value("no-referrer"),
            strict_transport_security: value("max-age=15552000; includeSubDomains"),
            x_content_type_options: value("nosniff"),
            x_dns_prefetch_control: value("off"),
            x_download_options: value("noopen"),
            x_frame_options: value("SAMEORIGIN"),
            x_permitted_cross_domain_policies: value("none"),
            x_xss_protection: value("0"),
            permissions_policy: None,
            overwrite: true,
            remove_powered_by: true,
        }
    }
}

impl SecureHeaders {
    /// Returns the headers to set, or the name of the first one with a value that no header can have.
    fn headers(&self) -> Result<Headers, &'static str> {
        let values = [
            (
                "cross-origin-embedder-policy",
                &self.cross_origin_embedder_policy,
            ),
            (
                "cross-origin-resource-policy",
                &self.cross_origin_resource_policy,
            ),
            (
                "cross-origin-opener-policy",
                &self.cross_origin_opener_policy,
            ),
            ("origin-agent-cluster", &self.origin_agent_cluster),
            ("referrer-policy", &self.referrer_policy),
            ("strict-transport-security", &self.strict_transport_security),
            ("x-content-type-options", &self.x_content_type_options),
            ("x-dns-prefetch-control", &self.x_dns_prefetch_control),
            ("x-download-options", &self.x_download_options),
            ("x-frame-options", &self.x_frame_options),
            (
                "x-permitted-cross-domain-policies",
                &self.x_permitted_cross_domain_policies,
            ),
            ("x-xss-protection", &self.x_xss_protection),
            ("permissions-policy", &self.permissions_policy),
        ];
        let mut headers = Headers::new();
        for (name, value) in values {
            if let Some(value) = value {
                headers.append(name, value).map_err(|_| name)?;
            }
        }
        Ok(headers)
    }
}

/// Creates a middleware that sets headers which protect the users of a site in their browser.
///
/// The defaults are the same as in Hono. [`SecureHeaders`] explains what each header prevents.
///
/// ```
/// use hokuchi::{App, SecureHeaders, secure_headers};
///
/// let mut app = App::new();
/// app.middleware("*", secure_headers(SecureHeaders::default()));
/// app.get("/", async |c| c.text("Hello"));
/// ```
///
/// Each request gets an error if a value has a control character, such as a line break.
pub fn secure_headers<S, V>(
    options: SecureHeaders,
) -> impl Fn(Context<S, V>, Next<S, V>) -> BoxFuture + Clone
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    let secure = Arc::new(options.headers());
    let SecureHeaders {
        overwrite,
        remove_powered_by,
        ..
    } = options;
    move |context, next| {
        let secure = Arc::clone(&secure);
        Box::pin(async move {
            let invalid =
                |name: &&str| Error::new(format!("invalid value of the header \"{name}\""));
            let secure = secure.as_ref().as_ref().map_err(invalid)?;
            let mut response = next.run(context).await;
            let headers = &mut response.headers;
            for (name, value) in secure.iter() {
                if headers.get(name).is_none() {
                    headers.push(name.bytes(), value);
                } else if overwrite {
                    headers.set(name, value)?;
                }
            }
            if remove_powered_by && headers.get("x-powered-by").is_some() {
                headers.remove("x-powered-by");
            }
            Ok(response)
        })
    }
}
