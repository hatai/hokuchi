//! See `SetConsoleCtrlHandler` in the documentation of Microsoft.

use super::{Action, HAS_SIGNAL, run, take_actions};
use std::{
    io, process,
    sync::{
        OnceLock,
        atomic::Ordering,
        mpsc::{self, Sender},
    },
    thread,
};

const CTRL_C_EVENT: u32 = 0;
const CTRL_BREAK_EVENT: u32 = 1;
/// `STATUS_CONTROL_C_EXIT`, the status that the system itself gives a process for these signals.
const CONTROL_C_EXIT: i32 = 0xc000_013a_u32 as i32;

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    safe fn SetConsoleCtrlHandler(
        handler: Option<extern "system" fn(u32) -> i32>,
        is_added: i32,
    ) -> i32;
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
    // The process that started this one can have made it ignore Ctrl+C, and then no handler gets it. The first call
    // ends that. Nothing tells whether it was so, so `restore` cannot bring it back.
    if SetConsoleCtrlHandler(None, 0) == 0 || SetConsoleCtrlHandler(Some(handle), 1) == 0 {
        return Err(io::Error::last_os_error());
    }
    SENDER.get_or_init(|| sender);
    Ok(())
}

pub fn install() -> io::Result<Previous> {
    Ok(Previous)
}

pub fn restore(_previous: &Previous) {}

/// Returns 1 for a signal that it has handled. For 0, the system calls the handler that the program added before
/// this one. If there is none, the system ends the process.
extern "system" fn handle(event: u32) -> i32 {
    if HAS_SIGNAL.swap(true, Ordering::Relaxed) {
        // Another handler of the program could ignore this signal.
        process::exit(CONTROL_C_EXIT);
    }
    let Some(actions) = take_actions() else {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::on_stop_signal;
    use std::time::Duration;

    const CTRL_CLOSE_EVENT: u32 = 2;

    /// Only a person or the system can cause this event, so the test calls the handler itself.
    #[test]
    fn the_handler_of_a_closed_window_gives_the_program_time() -> io::Result<()> {
        let (sender, receiver) = mpsc::channel();
        let _signal = on_stop_signal(move || sender.send(()).expect("a receiver"))?;
        let handler = thread::spawn(|| handle(CTRL_CLOSE_EVENT));
        assert_eq!(receiver.recv_timeout(Duration::from_secs(5)), Ok(()));
        // The system would end the process at once if the handler returned.
        thread::sleep(Duration::from_millis(200));
        assert!(!handler.is_finished());
        Ok(())
    }
}
