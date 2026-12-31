use std::{
    collections::BTreeMap,
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

#[cfg(not(windows))]
mod unix;
#[cfg(not(windows))]
use unix as sys;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as sys;

/// Whether the first signal has come. The handler ends the process on the second one itself, because an action
/// can still run then.
static HAS_SIGNAL: AtomicBool = AtomicBool::new(false);

static WATCH: Mutex<Watch> = Mutex::new(Watch {
    actions: BTreeMap::new(),
    next_id: 0,
    is_stopping: false,
    previous: None,
});

type Action = Box<dyn FnOnce() + Send>;

/// What the whole process does on a signal.
struct Watch {
    /// One for each [`StopSignal`]. The first signal takes the actions out.
    actions: BTreeMap<u64, Option<Action>>,
    next_id: u64,
    /// Whether the actions have started. A new action then runs at once.
    is_stopping: bool,
    /// What the signals did before.
    previous: Option<sys::Previous>,
}

/// Keeps the action of [`on_stop_signal`]. Its end takes the action back.
#[derive(Debug)]
pub struct StopSignal {
    id: u64,
}

/// Runs `action` on another thread when the process gets the signal SIGTERM or SIGINT (Ctrl+C) for the first
/// time. A second one ends the process at once, with the status 128 plus the number of the signal.
///
/// On Windows, the signals are Ctrl+C, Ctrl+Break, and the end of the console, for example when somebody closes its
/// window. After that one, the system ends the process within some seconds, also if it has more to do.
/// A second signal gives the process the status `0xC000013A`. A console handler that the program adds after its
/// first call of this function gets the signals first.
/// If the parent of the process made it ignore Ctrl+C, the first call ends that for good.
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
    sys::start()?;
    if watch.previous.is_none() {
        watch.previous = Some(sys::install()?);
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
                sys::restore(&previous);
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

/// Returns the actions for the first signal, or `None` if the last one ended while the signal was on its way.
fn take_actions() -> Option<Vec<Action>> {
    let mut watch = lock();
    if watch.previous.is_none() {
        // Otherwise the first signal of a later action would look like the second one.
        HAS_SIGNAL.store(false, Ordering::Relaxed);
        return None;
    }
    // The end of the last action before this one can have reset it.
    HAS_SIGNAL.store(true, Ordering::Relaxed);
    watch.is_stopping = true;
    let actions = watch.actions.values_mut().filter_map(Option::take);
    Some(actions.collect())
}

fn run(actions: Vec<Action>) {
    for action in actions {
        // The panic hook reports a panic. The other actions still run.
        let _ = catch_unwind(AssertUnwindSafe(action));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signal_after_the_last_action_is_forgotten() {
        HAS_SIGNAL.store(true, Ordering::Relaxed);
        assert!(take_actions().is_none());
        assert!(!HAS_SIGNAL.load(Ordering::Relaxed));
    }
}
