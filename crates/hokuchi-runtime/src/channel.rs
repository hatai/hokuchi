use crate::blocking::lock;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use crate::executor::current;
use std::{
    collections::{BTreeMap, VecDeque, btree_map::Entry},
    error::Error,
    fmt,
    future::poll_fn,
    mem,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

/// Creates a channel that passes values from any number of senders to one receiver, in their order.
///
/// It holds up to `capacity` values that the receiver has not taken. When it is full, a sender waits. So a slow
/// receiver slows the senders down, and the values do not collect in the memory.
///
/// The two sides can be on different threads, and both work on every system, also outside
/// `block_on`.
///
/// ```
/// use hokuchi_runtime::{block_on, channel};
/// use std::thread;
///
/// let (sender, mut receiver) = channel(1);
/// let worker = thread::spawn(|| {
///     block_on(async move {
///         for number in 1..=3 {
///             sender.send(number).await.expect("the receiver waits");
///         }
///     })
/// });
/// let sum = block_on(async {
///     let mut sum = 0;
///     while let Some(number) = receiver.recv().await {
///         sum += number;
///     }
///     sum
/// })?;
/// assert_eq!(sum, 6);
/// worker.join().expect("no panic")?;
/// # Ok::<(), std::io::Error>(())
/// ```
///
/// # Panics
///
/// It panics if the capacity is 0.
pub fn channel<T>(capacity: usize) -> (Sender<T>, Receiver<T>) {
    assert!(capacity > 0, "a channel needs room for a value");
    let state = Arc::new(Mutex::new(State {
        capacity,
        values: VecDeque::new(),
        senders: 1,
        is_closed: false,
        receiver: None,
        waiting: BTreeMap::new(),
        next_turn: 0,
    }));
    (Sender(Arc::clone(&state)), Receiver(state))
}

/// Sends values to the [`Receiver`] of a [`channel`]. A clone sends to the same one.
pub struct Sender<T>(Arc<Mutex<State<T>>>);

/// Gets the values of a [`channel`]. When it is dropped, the values that it has not taken are dropped too.
pub struct Receiver<T>(Arc<Mutex<State<T>>>);

struct State<T> {
    capacity: usize,
    values: VecDeque<T>,
    senders: usize,
    /// Whether the receiver is gone.
    is_closed: bool,
    /// Waits for a value.
    receiver: Option<Waker>,
    /// The values of the senders that wait, by their turn. The channel is full then. The receiver moves the
    /// first one to `values` when it makes room, so no later sender can take that room.
    waiting: BTreeMap<u64, (T, Option<Waker>)>,
    next_turn: u64,
}

impl<T> State<T> {
    /// Adds a value, and returns who waits for it.
    fn push(&mut self, value: T) -> Result<Option<Waker>, SendError<T>> {
        if self.is_closed {
            return Err(SendError::Closed(value));
        }
        if self.values.len() == self.capacity {
            return Err(SendError::Full(value));
        }
        self.values.push_back(value);
        Ok(self.receiver.take())
    }
}

/// The place of a [`Sender::send`] that waits. It leaves the queue when the future is dropped.
struct Turn<'a, T> {
    state: &'a Mutex<State<T>>,
    number: Option<u64>,
}

impl<T> Drop for Turn<'_, T> {
    fn drop(&mut self) {
        if let Some(number) = self.number {
            // The value is dropped after the lock, because it can run any code.
            let value = lock(self.state).waiting.remove(&number);
            drop(value);
        }
    }
}

impl<T> Sender<T> {
    /// Sends a value, and waits while the channel is full. The senders that wait get their turns in order.
    ///
    /// Success means that the value is in the channel. If the receiver goes before it takes the value, the value
    /// is dropped. If the receiver goes before the value is in the channel, the error has the value.
    ///
    /// If you drop the future while it waits, for example with `timeout`, the value is usually not sent. It is
    /// sent if the receiver has just made room for it.
    pub async fn send(&self, value: T) -> Result<(), SendError<T>> {
        let mut value = Some(value);
        let mut turn = Turn {
            state: &self.0,
            number: None,
        };
        let mut gave_way = false;
        poll_fn(|context| {
            if must_give_way(context, &mut gave_way) {
                return Poll::Pending;
            }
            // A waker can run any code when it is cloned or dropped, so nothing is locked then. This
            // variable is dropped after `state`.
            let mut waker = Some(context.waker().clone());
            let mut state = lock(&self.0);
            if let Some(number) = turn.number {
                let is_closed = state.is_closed;
                return match state.waiting.entry(number) {
                    // The receiver has moved the value.
                    Entry::Vacant(_) => Poll::Ready(Ok(())),
                    // The receiver has taken the waker.
                    Entry::Occupied(entry) if is_closed => {
                        Poll::Ready(Err(SendError::Closed(entry.remove().0)))
                    }
                    Entry::Occupied(mut entry) => {
                        mem::swap(&mut entry.get_mut().1, &mut waker);
                        Poll::Pending
                    }
                };
            }
            match state.push(value.take().expect("the future is over")) {
                Ok(receiver) => {
                    drop(state);
                    wake(receiver);
                    Poll::Ready(Ok(()))
                }
                Err(SendError::Full(value)) => {
                    let number = state.next_turn;
                    state.next_turn += 1;
                    state.waiting.insert(number, (value, waker.take()));
                    turn.number = Some(number);
                    Poll::Pending
                }
                closed => Poll::Ready(closed.map(drop)),
            }
        })
        .await
    }

    /// Sends a value if the channel has room now. The error has the value.
    pub fn try_send(&self, value: T) -> Result<(), SendError<T>> {
        let receiver = lock(&self.0).push(value)?;
        wake(receiver);
        Ok(())
    }

    /// Returns whether the receiver is gone, so that a sender can stop before it makes the next value.
    pub fn is_closed(&self) -> bool {
        lock(&self.0).is_closed
    }
}

impl<T> Receiver<T> {
    /// Takes the next value, and waits for one. It returns `None` when all senders are gone and no value is left.
    ///
    /// If you drop the future, no value is lost.
    pub async fn recv(&mut self) -> Option<T> {
        let mut gave_way = false;
        poll_fn(|context| {
            if must_give_way(context, &mut gave_way) {
                return Poll::Pending;
            }
            // As in `send`, this is dropped after `state`.
            let mut waker = Some(context.waker().clone());
            let mut state = lock(&self.0);
            let Some(value) = state.values.pop_front() else {
                if state.senders == 0 {
                    return Poll::Ready(None);
                }
                mem::swap(&mut state.receiver, &mut waker);
                return Poll::Pending;
            };
            let sender = state.waiting.pop_first().and_then(|(_, (value, waker))| {
                state.values.push_back(value);
                waker
            });
            drop(state);
            wake(sender);
            Poll::Ready(Some(value))
        })
        .await
    }
}

impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        lock(&self.0).senders += 1;
        Self(Arc::clone(&self.0))
    }
}

impl<T> Drop for Sender<T> {
    fn drop(&mut self) {
        let mut state = lock(&self.0);
        state.senders -= 1;
        let is_last = state.senders == 0;
        let receiver = state.receiver.take_if(|_| is_last);
        drop(state);
        wake(receiver);
    }
}

impl<T> Drop for Receiver<T> {
    fn drop(&mut self) {
        let mut state = lock(&self.0);
        state.is_closed = true;
        let values = mem::take(&mut state.values);
        // Each sender takes its value back.
        let entries = state.waiting.values_mut();
        let senders: Vec<_> = entries.map(|(_, waker)| waker.take()).collect();
        // A waker can own a sender, which owns the state, so none of them would ever end.
        let receiver = state.receiver.take();
        drop(state);
        senders.into_iter().for_each(wake);
        // These come last, because they can panic.
        drop((receiver, values));
    }
}

/// Call it without a lock, because a waker can run any code.
pub fn wake(waker: Option<Waker>) {
    if let Some(waker) = waker {
        waker.wake();
    }
}

/// Returns whether the other tasks of this thread run first. A task whose channel is always ready would stop them,
/// for example when a fast sender is on another thread.
///
/// A future does this only once. If another executor runs inside `block_on`, nobody renews the budget, and the
/// future would never end.
pub fn must_give_way(context: &Context<'_>, gave_way: &mut bool) -> bool {
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    let is_budget_spent = current().is_some_and(|executor| !executor.spend());
    // The other systems have no executor.
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let is_budget_spent = false;
    if !is_budget_spent || *gave_way {
        return false;
    }
    *gave_way = true;
    context.waker().wake_by_ref();
    true
}

/// The error of [`Sender::send`] and [`Sender::try_send`]. It has the value that was not sent.
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum SendError<T> {
    /// The channel has no room now. Only `try_send` returns this.
    Full(T),
    /// The receiver is gone.
    Closed(T),
}

impl<T> fmt::Display for SendError<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Full(_) => "the channel is full",
            Self::Closed(_) => "the receiver is gone",
        })
    }
}

impl<T> fmt::Debug for SendError<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Full(_) => "Full(..)",
            Self::Closed(_) => "Closed(..)",
        })
    }
}

impl<T> Error for SendError<T> {}

impl<T> fmt::Debug for Sender<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sender").finish_non_exhaustive()
    }
}

impl<T> fmt::Debug for Receiver<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Receiver").finish_non_exhaustive()
    }
}
