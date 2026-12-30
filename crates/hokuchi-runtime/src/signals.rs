//! See `man 7 signal-safety` and `man 2 sigaction`.

use crate::poller::check;
use std::{
    collections::BTreeMap,
    ffi::{c_int, c_void},
    io::{self, Read},
    mem::{MaybeUninit, forget},
    os::{fd::AsRawFd, unix::net::UnixStream},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicI32, Ordering},
    },
    thread,
};

const SIGINT: c_int = 2;
const SIGTERM: c_int = 15;
const SIGNALS: [c_int; 2] = [SIGINT, SIGTERM];
const SIG_ERR: usize = usize::MAX;

/// `struct sigaction`. Only the system reads it, so its fields do not matter here. It has 16 bytes on macOS
/// and 152 on Linux.
#[repr(C, align(16))]
struct Disposition([u8; 256]);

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

/// Where the handler writes each signal. The descriptor stays open until the end of the process, because a
/// handler can run at any time.
static WRITER: AtomicI32 = AtomicI32::new(-1);

/// Whether the first signal has come. The handler ends the process on the second one itself, because an action
/// can still run then.
static HAS_SIGNAL: AtomicBool = AtomicBool::new(false);

static WATCH: Mutex<Watch> = Mutex::new(Watch {
    actions: BTreeMap::new(),
    next_id: 0,
    is_stopping: false,
    previous: None,
});

/// What the whole process does on a signal.
struct Watch {
    /// One for each [`StopSignal`]. The first signal takes the actions out.
    actions: BTreeMap<u64, Option<Box<dyn FnOnce() + Send>>>,
    next_id: u64,
    /// Whether the actions have started. A new action then runs at once.
    is_stopping: bool,
    /// What the signals did before.
    previous: Option<[Disposition; 2]>,
}

/// Keeps the action of [`on_stop_signal`]. Its end takes the action back.
#[derive(Debug)]
pub struct StopSignal {
    id: u64,
}

/// Runs `action` on another thread when the process gets the signal SIGTERM or SIGINT (Ctrl+C) for the first
/// time. A second one ends the process at once, with the status 128 plus the number of the signal.
///
/// Several parts of a program can each have an action. After the first signal, a new action runs at once.
/// When the last [`StopSignal`] ends, the signals do again what they did before.
///
/// ```
/// use hokuchi_runtime::on_stop_signal;
///
/// let signal = on_stop_signal(|| println!("The program ends soon"))?;
/// // The work of the program
/// drop(signal);
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn on_stop_signal(action: impl FnOnce() + Send + 'static) -> io::Result<StopSignal> {
    let mut watch = lock();
    start_thread()?;
    if watch.previous.is_none() {
        watch.previous = Some(install()?);
    }
    let signal = StopSignal { id: watch.next_id };
    watch.next_id += 1;
    if watch.is_stopping {
        watch.actions.insert(signal.id, None);
        drop(watch);
        // If it panics, the end of `signal` takes the entry out again.
        action();
    } else {
        watch.actions.insert(signal.id, Some(Box::new(action)));
    }
    Ok(signal)
}

impl Drop for StopSignal {
    fn drop(&mut self) {
        let mut watch = lock();
        let action = watch.actions.remove(&self.id);
        if watch.actions.is_empty() {
            watch.is_stopping = false;
            if let Some(previous) = watch.previous.take() {
                restore(&previous);
            }
            HAS_SIGNAL.store(false, Ordering::Relaxed);
        }
        drop(watch);
        // The action can own another `StopSignal`, whose end needs the lock.
        drop(action);
    }
}

fn lock() -> MutexGuard<'static, Watch> {
    WATCH.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Starts the thread that takes the signals from the handler, unless it already runs. The caller has the
/// lock.
fn start_thread() -> io::Result<()> {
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
    let mut watch = lock();
    if watch.previous.is_none() {
        // The last action ended while the signal was on its way. The handler of the program runs on this
        // thread, and must not find the lock taken.
        drop(watch);
        raise(signal);
    } else {
        // The end of the last action before this one can have reset it.
        HAS_SIGNAL.store(true, Ordering::Relaxed);
        watch.is_stopping = true;
        let actions: Vec<_> = watch
            .actions
            .values_mut()
            .filter_map(Option::take)
            .collect();
        drop(watch);
        for action in actions {
            // The panic hook reports a panic. The other actions still run.
            let _ = catch_unwind(AssertUnwindSafe(action));
        }
    }
}

/// Makes the signals call the handler, and returns what they did before.
fn install() -> io::Result<[Disposition; 2]> {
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

fn restore(previous: &[Disposition; 2]) {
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
