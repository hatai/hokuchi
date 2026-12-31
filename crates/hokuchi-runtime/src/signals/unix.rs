//! See `man 7 signal-safety` and `man 2 sigaction`.

use super::{HAS_SIGNAL, run, take_actions};
use crate::poller::check;
use std::{
    ffi::{c_int, c_void},
    io::{self, Read},
    mem::{MaybeUninit, forget},
    os::{fd::AsRawFd, unix::net::UnixStream},
    ptr,
    sync::atomic::{AtomicI32, Ordering},
    thread,
};

const SIGINT: c_int = 2;
const SIGTERM: c_int = 15;
const SIGNALS: [c_int; 2] = [SIGINT, SIGTERM];
const SIG_ERR: usize = usize::MAX;

/// `struct sigaction`. Only the system reads it, so its fields do not matter here. It has 16 bytes on macOS
/// and 152 on Linux.
#[repr(C, align(16))]
pub struct Disposition([u8; 256]);

unsafe extern "C" {
    fn signal(signal: c_int, handler: extern "C" fn(c_int)) -> usize;
    fn sigaction(signal: c_int, new: *const Disposition, old: *mut Disposition) -> c_int;
    fn write(fd: c_int, data: *const c_void, len: usize) -> isize;
    safe fn raise(signal: c_int) -> c_int;
    safe fn _exit(status: c_int) -> !;
    #[cfg_attr(target_os = "linux", link_name = "__errno_location")]
    #[cfg_attr(target_os = "macos", link_name = "__error")]
    safe fn errno_location() -> *mut c_int;
}

/// What the signals did before.
pub type Previous = [Disposition; 2];

/// Where the handler writes each signal. The descriptor stays open until the end of the process, because a
/// handler can run at any time.
static WRITER: AtomicI32 = AtomicI32::new(-1);

/// Starts the thread that takes the signals from the handler, unless it already runs. The caller has the
/// lock.
pub fn start() -> io::Result<()> {
    if WRITER.load(Ordering::Relaxed) != -1 {
        return Ok(());
    }
    let (mut reader, writer) = UnixStream::pair()?;
    // A handler must never wait.
    writer.set_nonblocking(true)?;
    thread::Builder::new()
        .name("hokuchi signals".to_owned())
        .spawn(move || {
            let mut signal = [0];
            while reader.read_exact(&mut signal).is_ok() {
                receive(signal[0].into());
            }
        })?;
    WRITER.store(writer.as_raw_fd(), Ordering::Relaxed);
    forget(writer);
    Ok(())
}

fn receive(signal: c_int) {
    match take_actions() {
        Some(actions) => run(actions),
        // The handler of the program runs on this thread, and must not find the lock taken.
        None => {
            raise(signal);
        }
    }
}

/// Makes the signals call the handler, and returns what they did before.
pub fn install() -> io::Result<Previous> {
    let previous = [disposition(SIGNALS[0])?, disposition(SIGNALS[1])?];
    for number in SIGNALS {
        // SAFETY: The handler only calls functions that are safe in a handler.
        if unsafe { signal(number, forward) } == SIG_ERR {
            let error = io::Error::last_os_error();
            restore(&previous);
            return Err(error);
        }
    }
    Ok(previous)
}

fn disposition(signal: c_int) -> io::Result<Disposition> {
    let mut disposition = MaybeUninit::<Disposition>::zeroed();
    // SAFETY: The system writes at most the size of its `struct sigaction`, which has room here.
    check(unsafe { sigaction(signal, ptr::null(), disposition.as_mut_ptr()) })?;
    // SAFETY: Every value of the bytes is valid, and all of them have one.
    Ok(unsafe { disposition.assume_init() })
}

pub fn restore(previous: &Previous) {
    for (signal, disposition) in SIGNALS.into_iter().zip(previous) {
        // SAFETY: The value came from the system, for the same signal.
        unsafe { sigaction(signal, disposition, ptr::null_mut()) };
    }
}

/// The handler. It can interrupt any code of the process, so it only passes the signal on, or ends the
/// process.
extern "C" fn forward(signal: c_int) {
    if HAS_SIGNAL.swap(true, Ordering::Relaxed) {
        _exit(128 + signal);
    }
    let errno = errno_location();
    // SAFETY: The pointer is valid for the current thread. The interrupted code can still need the value.
    let before = unsafe { *errno };
    let byte = signal as u8;
    // SAFETY: The kernel reads one byte, which lives until the end of the call.
    unsafe { write(WRITER.load(Ordering::Relaxed), (&raw const byte).cast(), 1) };
    // SAFETY: As above.
    unsafe { *errno = before };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signals::WATCH;
    use std::sync::atomic::AtomicBool;

    static WAS_UNLOCKED: AtomicBool = AtomicBool::new(false);

    extern "C" fn try_lock(_signal: c_int) {
        WAS_UNLOCKED.store(WATCH.try_lock().is_ok(), Ordering::Relaxed);
    }

    #[test]
    fn a_late_signal_goes_to_the_handler_of_the_program_without_the_lock() {
        // SAFETY: The handler runs only during the call of `raise`, on the same thread.
        assert_ne!(unsafe { super::signal(SIGTERM, try_lock) }, SIG_ERR);
        receive(SIGTERM);
        assert!(WAS_UNLOCKED.load(Ordering::Relaxed));
    }
}
