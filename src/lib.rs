//! A zero-dependency web framework, written in both Rust and Blood.

mod headers;
mod method;

pub use headers::{Headers, InvalidHeader};
pub use method::{Method, UnknownMethod};
