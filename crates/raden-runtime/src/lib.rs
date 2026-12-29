//! The async runtime of raden. It has no dependencies, and it is the only crate of raden that uses
//! `unsafe`, to call the operating system.
//!
//! So far it has the [`Poller`], for Linux and macOS.

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod poller;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use poller::{Event, Events, Poller};
