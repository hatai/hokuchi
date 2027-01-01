//! A zero-dependency web framework, written in both Rust and Blood.

mod accept;
mod address;
mod app;
mod attachment;
mod base64;
mod basic_auth;
mod bearer_auth;
mod body;
mod byte_ranges;
mod cache_control;
mod combine;
mod conditions;
mod content_type;
mod context;
mod cookie;
mod cors;
mod csrf;
mod error;
mod etag;
mod expression;
mod fields;
mod files;
mod forwarded;
mod headers;
mod hmac;
mod host;
mod http1;
mod http_date;
mod input;
mod json;
mod jwt;
mod jwt_rules;
mod language;
mod limits;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod listener;
mod log;
mod logger;
mod method;
mod method_override;
mod middleware;
mod multipart;
mod percent;
mod problem;
mod request;
mod request_id;
mod response;
mod router;
mod safe_path;
mod secure_headers;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod server;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod server_options;
mod server_timing;
mod sha;
mod signed_cookie;
mod sse_event;
mod trailing_slash;
mod websocket;
mod websocket_handshake;

pub use accept::Accept;
pub use address::{AddressRange, InvalidRange};
pub use app::{App, AppOptions, RouteInfo};
pub use attachment::attachment;
pub use base64::{Base64, InvalidBase64};
pub use basic_auth::{BasicCredentials, basic_auth, basic_auth_with};
pub use bearer_auth::{bearer_auth, bearer_auth_with, insufficient_scope};
pub use body::{BodyStream, BodyWriter};
pub use cache_control::CacheControl;
pub use combine::{every, except, some};
pub use conditions::Conditions;
pub use context::Context;
pub use cookie::{Cookie, InvalidCookie, SameSite};
pub use cors::{Cors, cors};
pub use csrf::csrf;
pub use error::{Error, Result};
pub use etag::etag;
pub use fields::{FieldLimits, Fields, InvalidFields};
pub use files::FileOptions;
pub use forwarded::{ProxyHeaders, TrustedProxies};
pub use headers::{Headers, InvalidHeader};
pub use hmac::{HmacSha256, HmacSha384, HmacSha512, constant_time_eq};
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub use hokuchi_runtime::random_bytes;
pub use http_date::{HttpDate, InvalidDate};
pub use http1::{InvalidMessage, Limits, Message, RequestParser};
pub use input::{FromText, Input, InputSource, InvalidInput};
pub use json::{
    FromJson, InvalidJson, Json, JsonNumber, JsonReader, ToJson, from_json, json_field_name,
    pretty_json, to_json, write_json_object,
};
pub use jwt::{InvalidJwt, InvalidJwtKey, JwtKey};
pub use jwt_rules::JwtRules;
pub use language::{LanguageSource, detect_language};
pub use limits::body_limit;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub use limits::timeout;
pub use log::{
    LogBridge, LogFormat, LogHandle, LogLevel, LogLevels, LogOutput, LogRecord, LogValue, StderrLog,
};
pub use logger::logger;
pub use method::{CustomMethod, InvalidMethod, Method};
pub use method_override::MethodOverride;
pub use middleware::{Next, method_not_allowed};
pub use multipart::{InvalidMultipart, Multipart, MultipartEvent, MultipartLimits, Part};
pub use problem::{Problem, problem_details};
pub use request::{InvalidTarget, Remote, Request};
pub use request_id::request_id;
pub use response::{InvalidStatus, Response, Status};
pub use router::{InvalidPattern, RouteMatch, Router};
pub use safe_path::safe_path;
pub use secure_headers::{SecureHeaders, secure_headers};
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub use server::{Server, ServerHandle, serve};
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub use server_options::ServerOptions;
pub use server_timing::server_timing;
pub use sha::{Sha1, Sha256, Sha384, Sha512};
pub use signed_cookie::{CookieKeys, ShortCookieKey};
pub use sse_event::{InvalidSseEvent, SseEvent};
pub use trailing_slash::{append_trailing_slash, trim_trailing_slash};
pub use websocket::{
    InvalidWebSocket, WebSocketClose, WebSocketEvent, WebSocketMessage, WebSocketReader,
};
pub use websocket_handshake::websocket_handshake;
