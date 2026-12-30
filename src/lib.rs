//! A zero-dependency web framework, written in both Rust and Blood.

mod accept;
mod app;
mod conditions;
mod context;
mod cookie;
mod error;
mod etag;
mod expression;
mod fields;
mod headers;
mod host;
mod http1;
mod http_date;
mod json;
mod language;
mod method;
mod middleware;
mod percent;
mod problem;
mod request;
mod response;
mod router;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod server;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod server_options;

pub use accept::Accept;
pub use app::{App, AppOptions, RouteInfo};
pub use conditions::Conditions;
pub use context::Context;
pub use cookie::{Cookie, InvalidCookie, SameSite};
pub use error::{Error, Result};
pub use etag::etag;
pub use fields::{FieldLimits, Fields, InvalidFields};
pub use headers::{Headers, InvalidHeader};
pub use http_date::{HttpDate, InvalidDate};
pub use http1::{InvalidMessage, Limits, Message, RequestParser};
pub use json::{
    FromJson, InvalidJson, Json, JsonNumber, JsonReader, ToJson, from_json, json_field_name,
    pretty_json, to_json, write_json_object,
};
pub use language::{LanguageSource, detect_language};
pub use method::{CustomMethod, InvalidMethod, Method};
pub use middleware::{Next, method_not_allowed};
pub use problem::{Problem, problem_details};
pub use request::{InvalidTarget, Request};
pub use response::{InvalidStatus, Response, Status};
pub use router::{InvalidPattern, RouteMatch, Router};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use server::{Server, ServerHandle, serve};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use server_options::ServerOptions;
