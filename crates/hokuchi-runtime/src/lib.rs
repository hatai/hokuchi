//! The async runtime of hokuchi. It has no dependencies, and it is the only crate of hokuchi that uses
//! `unsafe`, to call the operating system.
//!
//! [`block_on`] runs futures on one thread, and they can use [`sleep`], [`timeout`],
//! [`TcpListener`], [`TcpStream`], and a [`Socket`] of another kind. [`Poller`] is the layer below.
//! [`on_stop_signal`] tells a program that it should end, and [`random_bytes`] gives it random bytes from the
//! operating system. All of it works on Linux, macOS, and
//! Windows 11 or Windows Server 2022 and later.
//! [`unblock`] runs a function that blocks on another thread. [`channel`] passes values between tasks and
//! threads, and [`Broadcast`] sends each one to many receivers. These three work on every system.

mod blocking;
mod broadcast;
mod channel;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod executor;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod net;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod poller;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod random;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod signals;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod time;
pub use blocking::{Unblock, unblock};
pub use broadcast::{Broadcast, BroadcastReceiver, Missed};
pub use channel::{Receiver, SendError, Sender, channel};
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub use {
    executor::{Task, block_on, spawn},
    net::{Socket, TcpListener, TcpStream},
    poller::{Event, Events, Poller},
    random::random_bytes,
    signals::{StopSignal, on_stop_signal},
    time::{Sleep, TimedOut, Timeout, sleep, timeout},
};
