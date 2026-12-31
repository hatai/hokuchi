use crate::{
    blocking::lock,
    channel::{must_give_way, wake},
};
use std::{
    collections::{BTreeMap, VecDeque},
    error::Error,
    fmt,
    future::poll_fn,
    mem,
    sync::{Arc, Mutex},
    task::{Poll, Waker},
};

/// Sends each message to many receivers, such as the clients in a chat room. A clone sends to the same ones.
///
/// It keeps the last messages, as many as its capacity, and `send` never waits. So a slow receiver delays
/// nobody. It learns how many messages it has missed, and goes on with the oldest one that is left.
///
/// The two sides can be on different threads. Both work on every system, also outside `block_on`.
///
/// ```
/// use hokuchi_runtime::{Broadcast, Missed, block_on};
///
/// let room = Broadcast::new(2);
/// let mut receiver = room.receiver();
/// for message in ["one", "two", "three"] {
///     room.send(message);
/// }
/// drop(room);
/// block_on(async {
///     assert_eq!(receiver.recv().await, Some(Err(Missed { count: 1 })));
///     assert_eq!(receiver.recv().await, Some(Ok("two".into())));
///     assert_eq!(receiver.recv().await, Some(Ok("three".into())));
///     assert_eq!(receiver.recv().await, None);
/// })?;
/// # Ok::<(), std::io::Error>(())
/// ```
pub struct Broadcast<T>(Arc<Mutex<State<T>>>);

/// Gets the messages of a [`Broadcast`], from the moment when [`Broadcast::receiver`] made it.
pub struct BroadcastReceiver<T> {
    state: Arc<Mutex<State<T>>>,
    /// The key in `waiting`.
    id: u64,
    /// The number of the message that comes next.
    next: u64,
}

struct State<T> {
    capacity: usize,
    /// The last messages. The receivers only count, so a new or a dropped one changes nothing here.
    messages: VecDeque<Arc<T>>,
    /// The number of the next message.
    next: u64,
    senders: usize,
    next_id: u64,
    /// The receivers that wait for the next message.
    waiting: BTreeMap<u64, Waker>,
}

impl<T> Broadcast<T> {
    /// Creates a broadcast that keeps this many messages for slow receivers.
    ///
    /// # Panics
    ///
    /// It panics if the capacity is 0.
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0, "a broadcast needs room for a message");
        Self(Arc::new(Mutex::new(State {
            capacity,
            messages: VecDeque::new(),
            next: 0,
            senders: 1,
            next_id: 0,
            waiting: BTreeMap::new(),
        })))
    }

    /// Creates a receiver for all messages from now on.
    pub fn receiver(&self) -> BroadcastReceiver<T> {
        let mut state = lock(&self.0);
        let id = state.next_id;
        state.next_id += 1;
        BroadcastReceiver {
            state: Arc::clone(&self.0),
            id,
            next: state.next,
        }
    }

    /// Sends a message to all receivers. Without a receiver, nobody gets it.
    pub fn send(&self, message: T) {
        let message = Arc::new(message);
        let mut state = lock(&self.0);
        let is_full = state.messages.len() == state.capacity;
        let oldest = if is_full {
            state.messages.pop_front()
        } else {
            None
        };
        state.messages.push_back(message);
        state.next += 1;
        let waiting = mem::take(&mut state.waiting);
        drop(state);
        waiting.into_values().map(Some).for_each(wake);
        // This comes last, because it can run any code.
        drop(oldest);
    }
}

impl<T> BroadcastReceiver<T> {
    /// Returns the next message, and waits for one. All receivers share it, so it is in an [`Arc`].
    ///
    /// The error says how many messages this receiver has missed because it was too slow. The next call returns
    /// the oldest message that is left. The result is `None` when every [`Broadcast`] is gone and no message
    /// is left.
    ///
    /// If you drop the future, no message is lost.
    pub async fn recv(&mut self) -> Option<Result<Arc<T>, Missed>> {
        let mut gave_way = false;
        poll_fn(|context| {
            if must_give_way(context, &mut gave_way) {
                return Poll::Pending;
            }
            // A waker can run any code when it is cloned or dropped, so nothing is locked then.
            let waker = context.waker().clone();
            let mut state = lock(&self.state);
            let oldest = state.next - state.messages.len() as u64;
            if self.next < oldest {
                let count = oldest - mem::replace(&mut self.next, oldest);
                return Poll::Ready(Some(Err(Missed { count })));
            }
            if let Some(message) = state.messages.get((self.next - oldest) as usize) {
                self.next += 1;
                return Poll::Ready(Some(Ok(Arc::clone(message))));
            }
            if state.senders == 0 {
                return Poll::Ready(None);
            }
            let old = state.waiting.insert(self.id, waker);
            drop(state);
            drop(old);
            Poll::Pending
        })
        .await
    }
}

impl<T> Clone for Broadcast<T> {
    fn clone(&self) -> Self {
        lock(&self.0).senders += 1;
        Self(Arc::clone(&self.0))
    }
}

impl<T> Drop for Broadcast<T> {
    fn drop(&mut self) {
        let mut state = lock(&self.0);
        state.senders -= 1;
        if state.senders == 0 {
            let waiting = mem::take(&mut state.waiting);
            drop(state);
            waiting.into_values().map(Some).for_each(wake);
        }
    }
}

impl<T> Drop for BroadcastReceiver<T> {
    fn drop(&mut self) {
        let waker = lock(&self.state).waiting.remove(&self.id);
        // It is dropped after the lock, because it can run any code.
        drop(waker);
    }
}

/// How many messages a [`BroadcastReceiver`] has missed because it was too slow.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Missed {
    /// The number of messages, which is at least 1.
    pub count: u64,
}

impl fmt::Display for Missed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the receiver was too slow for {} messages", self.count)
    }
}

impl Error for Missed {}

impl<T> fmt::Debug for Broadcast<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Broadcast").finish_non_exhaustive()
    }
}

impl<T> fmt::Debug for BroadcastReceiver<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BroadcastReceiver").finish_non_exhaustive()
    }
}
