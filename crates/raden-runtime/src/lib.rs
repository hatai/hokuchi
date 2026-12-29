//! The async runtime of raden. It has no dependencies, and it is the only crate of raden that uses
//! `unsafe`, to call the operating system.
//!
//! [`block_on`] runs futures on one thread, and [`sleep`] and [`timeout`] give them timers. [`Poller`]
//! waits for sockets, but the futures cannot use it yet. All of it works on Linux and macOS.

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod executor;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod poller;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod time;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use {
    executor::{Task, block_on, spawn},
    poller::{Event, Events, Poller},
    time::{Sleep, TimedOut, Timeout, sleep, timeout},
};
