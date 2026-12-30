use crate::{FieldLimits, Method, Request};

/// Where a `POST` request names another method, for [`AppOptions`](crate::AppOptions). An HTML form can
/// only send `GET` and `POST`, so it needs this to delete something.
///
/// Only a `POST` request can change its method, and only to `PUT`, `PATCH` or `DELETE`. The case of the
/// name does not matter. Any other value changes nothing.
///
/// Another site can send such a form too. If the app signs users in with a cookie, protect the routes for
/// these methods against that like the routes for `POST`.
///
/// ```
/// use hokuchi::{App, AppOptions, MethodOverride};
///
/// let mut app = App::with_options(AppOptions {
///     method_override: Some(MethodOverride::Form("_method".into())),
///     ..AppOptions::default()
/// });
/// // <form method="post" action="/posts/7"><input type="hidden" name="_method" value="DELETE">
/// app.delete("/posts/:id", async |c| c.text("Deleted"));
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MethodOverride {
    /// A field of a form in the body, with this name. [`Request::form`] says which forms it reads. The
    /// field stays in the body.
    Form(String),
    /// A header with this name, such as `x-http-method-override`.
    Header(String),
    /// A parameter of the query with this name.
    Query(String),
}

impl MethodOverride {
    pub(crate) fn apply(&self, request: &mut Request) {
        if request.method != Method::Post {
            return;
        }
        let method = match self {
            Self::Form(name) => {
                let fields = request.form(FieldLimits::default()).ok();
                fields.and_then(|fields| parse(fields.get(name)?.as_bytes()))
            }
            Self::Header(name) => request.headers.get(name).and_then(parse),
            Self::Query(name) => request.query(name).and_then(|name| parse(name.as_bytes())),
        };
        if let Some(method) = method {
            request.method = method;
        }
    }
}

fn parse(name: &[u8]) -> Option<Method> {
    let methods = [Method::Put, Method::Patch, Method::Delete];
    let mut methods = methods.into_iter();
    methods.find(|method| name.eq_ignore_ascii_case(method.as_str().as_bytes()))
}
