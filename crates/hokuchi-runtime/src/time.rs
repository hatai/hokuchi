use crate::executor::current;
use std::{
    collections::BTreeMap,
    error::Error,
    fmt,
    marker::PhantomData,
    pin::Pin,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    task::{Context, Poll, Waker, ready},
    time::{Duration, Instant},
};

/// Waits until `duration` has passed since this call.
///
/// It can take about a millisecond longer, because the system does not wake a thread more precisely.
///
/// ```
/// use hokuchi_runtime::{block_on, sleep};
/// use std::time::{Duration, Instant};
///
/// let start = Instant::now();
/// block_on(sleep(Duration::from_millis(5)))?;
/// assert!(start.elapsed() >= Duration::from_millis(5));
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn sleep(duration: Duration) -> Sleep {
    static NEXT_ID: AtomicU64 = AtomicU64::new(0);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let deadline = Instant::now().checked_add(duration);
    Sleep {
        key: deadline.map(|deadline| (deadline, id)),
        gave_way: false,
        thread: PhantomData,
    }
}

/// Stops a future that takes longer than `duration`. The time starts with this call.
///
/// The future is dropped when the time is over. It cannot be stopped while it computes, only while it
/// waits.
///
/// ```
/// use hokuchi_runtime::{TimedOut, block_on, timeout};
/// use std::{future::pending, time::Duration};
///
/// let result = block_on(timeout(Duration::from_millis(5), pending::<()>()))?;
/// assert_eq!(result, Err(TimedOut));
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn timeout<F: Future>(duration: Duration, future: F) -> Timeout<F> {
    Timeout {
        future: Some(future),
        sleep: sleep(duration),
    }
}

/// The future of [`timeout`].
///
/// # Panics
///
/// Awaiting it panics outside [`block_on`](crate::block_on), and after it has returned its result.
#[derive(Debug)]
#[must_use = "it does nothing until it is awaited"]
pub struct Timeout<F> {
    /// It is `None` after the end.
    future: Option<F>,
    sleep: Sleep,
}

impl<F: Future> Future for Timeout<F> {
    type Output = Result<F::Output, TimedOut>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        // SAFETY: nothing moves `future` through this reference. `sleep` is `Unpin`.
        let this = unsafe { self.get_unchecked_mut() };
        // SAFETY: `future` is pinned with `self`. It is only dropped in its place, `Timeout` has no
        // `Drop`, and it is `Unpin` only if `F` is.
        let mut slot = unsafe { Pin::new_unchecked(&mut this.future) };
        let future = slot.as_mut().as_pin_mut();
        let result = match future.expect("the timeout is over").poll(context) {
            Poll::Ready(output) => Ok(output),
            Poll::Pending => {
                ready!(Pin::new(&mut this.sleep).poll(context));
                Err(TimedOut)
            }
        };
        slot.set(None);
        Poll::Ready(result)
    }
}

/// The future of [`sleep`].
///
/// # Panics
///
/// Awaiting it panics outside [`block_on`](crate::block_on).
#[derive(Debug)]
#[must_use = "it does nothing until it is awaited"]
pub struct Sleep {
    /// It is `None` if the time is too far away for the clock.
    key: Option<Key>,
    /// Whether it has let the other tasks run once after its time was over.
    gave_way: bool,
    /// The timer belongs to the executor of this thread, so it must not leave the thread.
    thread: PhantomData<Rc<()>>,
}

impl Future for Sleep {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        let executor = current().expect("sleep needs a block_on on this thread");
        let Some(key) = self.key else {
            return Poll::Pending;
        };
        if Instant::now() >= key.0 {
            // Without a budget, a read in a `timeout` did not even look for data, so it gets another
            // attempt. This also lets the sockets go on when a task repeats a timeout of zero. It
            // happens only once, because another future can use up the budget every time.
            if !executor.spend() && !self.gave_way {
                self.gave_way = true;
                context.waker().wake_by_ref();
                return Poll::Pending;
            }
            executor.cancel_timer(&key);
            return Poll::Ready(());
        }
        // A waker can run the code of a user when it is cloned or dropped, so nothing is borrowed then.
        let waker = context.waker().clone();
        let old = executor.timers.borrow_mut().wakers.insert(key, waker);
        drop(old);
        Poll::Pending
    }
}

impl Drop for Sleep {
    fn drop(&mut self) {
        if let Some(key) = self.key
            && let Some(executor) = current()
        {
            executor.cancel_timer(&key);
        }
    }
}

/// The error of [`timeout`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TimedOut;

impl fmt::Display for TimedOut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the time is over")
    }
}

impl Error for TimedOut {}

/// The time when a timer ends, and a number that no other timer has.
pub type Key = (Instant, u64);

/// The timers that an executor waits for, the next one first.
#[derive(Default)]
pub struct Timers {
    wakers: BTreeMap<Key, Waker>,
}

impl Timers {
    /// Returns the time when the next timer ends.
    pub fn next(&self) -> Option<Instant> {
        self.wakers.keys().next().map(|(deadline, _)| *deadline)
    }

    pub fn remove(&mut self, key: &Key) -> Option<Waker> {
        self.wakers.remove(key)
    }

    pub fn pop(&mut self) -> Option<Waker> {
        self.wakers.pop_first().map(|(_, waker)| waker)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block_on;

    #[test]
    fn a_dropped_timer_is_removed() {
        let long = Duration::from_secs(1000);
        let count = || current().map(|executor| executor.timers.borrow().wakers.len());
        block_on(async {
            assert_eq!(timeout(long, async { 1 }).await, Ok(1));
            assert_eq!(count(), Some(0));
            let short = Duration::from_millis(100);
            assert_eq!(timeout(short, sleep(long)).await, Err(TimedOut));
            assert_eq!(count(), Some(0));

            // Another waker replaces the first one.
            let mut sleep = sleep(long);
            for _ in 0..2 {
                let mut context = Context::from_waker(Waker::noop());
                assert!(Pin::new(&mut sleep).poll(&mut context).is_pending());
                assert_eq!(count(), Some(1));
            }
            drop(sleep);
            assert_eq!(count(), Some(0));

            // Another future can poll a timer after its end, before the executor does.
            let mut sleep = super::sleep(short);
            let mut context = Context::from_waker(Waker::noop());
            assert!(Pin::new(&mut sleep).poll(&mut context).is_pending());
            std::thread::sleep(short);
            assert!(Pin::new(&mut sleep).poll(&mut context).is_ready());
            assert_eq!(count(), Some(0));
        })
        .expect("no error");
    }
}
