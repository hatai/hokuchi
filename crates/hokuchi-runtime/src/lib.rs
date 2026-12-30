//! The async runtime of hokuchi. It has no dependencies, and it is the only crate of hokuchi that uses
//! `unsafe`, to call the operating system.
//!
//! [`block_on`] runs futures on one thread, and they can use [`sleep`], [`timeout`],
//! [`TcpListener`] and [`TcpStream`]. [`Poller`] is the layer below. All of it works on Linux and
//! macOS.

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod executor;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod net;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod poller;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod time;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use {
    executor::{Task, block_on, spawn},
    net::{TcpListener, TcpStream},
    poller::{Event, Events, Poller},
    time::{Sleep, TimedOut, Timeout, sleep, timeout},
};
