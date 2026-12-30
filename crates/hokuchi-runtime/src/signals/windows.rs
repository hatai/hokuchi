//! See `SetConsoleCtrlHandler` in the documentation of Microsoft.

use super::{Action, HAS_SIGNAL, run, take_actions};
use std::{
    io,
    sync::{
        OnceLock,
        atomic::Ordering,
        mpsc::{self, Sender},
    },
    thread,
};

const CTRL_C_EVENT: u32 = 0;
const CTRL_BREAK_EVENT: u32 = 1;

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn SetConsoleCtrlHandler(handler: extern "system" fn(u32) -> i32, is_added: i32) -> i32;
}

/// The system keeps the other handlers itself.
pub struct Previous;

/// Where the handler sends the actions.
static SENDER: OnceLock<Sender<Vec<Action>>> = OnceLock::new();

/// Adds the handler and starts the thread that runs the actions, unless both are there. The caller has the lock.
///
/// The handler stays until the end of the process, because its removal could wait for a handler that runs, and that
/// of a closed window never returns. The system may also hold the next signal back while a handler runs, so the
/// actions do not run in the handler.
pub fn start() -> io::Result<()> {
    if SENDER.get().is_some() {
        return Ok(());
    }
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new()
        .name("hokuchi signals".to_owned())
        .spawn(move || {
            for actions in receiver {
                run(actions);
            }
        })?;
    // SAFETY: The handler is a function that lives as long as the process, and any thread can call it.
    if unsafe { SetConsoleCtrlHandler(handle, 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    SENDER.get_or_init(|| sender);
    Ok(())
}

pub fn install() -> io::Result<Previous> {
    Ok(Previous)
}

pub fn restore(_previous: &Previous) {}

/// Returns 1 for a signal that it has handled. For 0, the system calls the handler before it, and the last one ends
/// the process.
extern "system" fn handle(event: u32) -> i32 {
    let is_first = !HAS_SIGNAL.swap(true, Ordering::Relaxed);
    let Some(actions) = is_first.then(take_actions).flatten() else {
        return 0;
    };
    let is_sent = SENDER
        .get()
        .is_some_and(|sender| sender.send(actions).is_ok());
    if is_sent && !matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT) {
        // Somebody closes the window, or the system shuts down. The process ends as soon as this returns, and
        // at the latest after some seconds. So it gives the program the time to end itself.
        loop {
            thread::park();
        }
    }
    is_sent.into()
}
