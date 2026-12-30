use crate::{Error, LogHandle, Result};
use std::{
    fmt,
    future::poll_fn,
    mem,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    task::{Context, Poll, Waker},
};

/// The part of a response body that a handler produces over time. See [`Context::stream`].
///
/// A clone reads from the same stream, so each piece goes to only one of them. Only one task can wait for a piece
/// at a time.
///
/// [`Context::stream`]: crate::Context::stream
#[derive(Clone)]
pub struct BodyStream(Arc<Reader>);

struct Reader {
    /// `None` after its end.
    producer: Mutex<Option<Producer>>,
    slot: Arc<Mutex<Slot>>,
    /// Gets the reason when the server cannot send the rest.
    log: LogHandle,
}

type Producer = Pin<Box<dyn Future<Output = Result<()>> + Send>>;

/// The way from the writer to the reader.
#[derive(Default)]
struct Slot {
    /// It is empty when there is no piece.
    piece: Vec<u8>,
    /// Whether nobody reads any more.
    is_closed: bool,
    /// Waits for a piece. The writer can be on another thread than the producer.
    reader: Option<Waker>,
    /// Waits until the reader has taken the piece.
    writer: Option<Waker>,
}

/// Sends the pieces of a response body. The producer of [`Context::stream`] gets it.
///
/// [`Context::stream`]: crate::Context::stream
pub struct BodyWriter(Arc<Mutex<Slot>>);

impl BodyStream {
    pub(crate) fn new<F>(log: LogHandle, producer: impl FnOnce(BodyWriter) -> F) -> Self
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        let slot = Arc::<Mutex<Slot>>::default();
        let producer = Box::pin(producer(BodyWriter(Arc::clone(&slot))));
        Self(Arc::new(Reader {
            producer: Mutex::new(Some(producer)),
            slot,
            log,
        }))
    }

    /// Writes to the log why the body has no end.
    pub(crate) fn log_error(&self, error: &Error) {
        error.log_stream(&self.0.log);
    }

    /// Waits for the next piece. It returns `None` after the last one, and after an error.
    pub async fn next(&mut self) -> Option<Result<Vec<u8>>> {
        poll_fn(|context| self.0.poll(context)).await
    }
}

impl Reader {
    fn poll(&self, context: &mut Context<'_>) -> Poll<Option<Result<Vec<u8>>>> {
        let mut producer = lock(&self.producer);
        if let Some(piece) = self.take(context) {
            return Poll::Ready(Some(Ok(piece)));
        }
        let Some(future) = producer.as_mut() else {
            return Poll::Ready(None);
        };
        let Poll::Ready(end) = future.as_mut().poll(context) else {
            return self
                .take(context)
                .map_or(Poll::Pending, |piece| Poll::Ready(Some(Ok(piece))));
        };
        *producer = None;
        let Some(piece) = self.take(context) else {
            return Poll::Ready(end.err().map(Err));
        };
        // The end comes with the next call.
        *producer = Some(Box::pin(async { end }));
        Poll::Ready(Some(Ok(piece)))
    }

    /// Takes the piece, or waits for one.
    fn take(&self, context: &Context<'_>) -> Option<Vec<u8>> {
        let mut slot = lock(&self.slot);
        if slot.piece.is_empty() {
            slot.reader = Some(context.waker().clone());
            return None;
        }
        let piece = mem::take(&mut slot.piece);
        wake(slot, |slot| &mut slot.writer);
        Some(piece)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let mut slot = lock(&self.slot);
        slot.is_closed = true;
        wake(slot, |slot| &mut slot.writer);
    }
}

impl BodyWriter {
    /// Sends a piece, and waits until the server takes it. So the producer does not compute the next piece before
    /// this one is on its way, and a slow client slows it down.
    ///
    /// When the client is gone, the server drops the producer at its next `await`, so the error only comes
    /// if the writer is in another task.
    pub async fn write(&mut self, piece: impl Into<Vec<u8>>) -> Result<()> {
        let mut piece = piece.into();
        poll_fn(|context| {
            let mut slot = lock(&self.0);
            if slot.is_closed {
                return Poll::Ready(Err(Error::new("nobody reads the response body")));
            }
            if slot.piece.is_empty() {
                if piece.is_empty() {
                    return Poll::Ready(Ok(()));
                }
                slot.piece = mem::take(&mut piece);
            }
            slot.writer = Some(context.waker().clone());
            wake(slot, |slot| &mut slot.reader);
            Poll::Pending
        })
        .await
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Unlocks the slot before it wakes a side, because a waker can run any code.
fn wake(mut slot: MutexGuard<'_, Slot>, side: impl FnOnce(&mut Slot) -> &mut Option<Waker>) {
    let waker = side(&mut slot).take();
    drop(slot);
    if let Some(waker) = waker {
        waker.wake();
    }
}

impl PartialEq for BodyStream {
    /// Returns whether both read from the same stream.
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for BodyStream {}

impl fmt::Debug for BodyStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BodyStream").finish_non_exhaustive()
    }
}

impl fmt::Debug for BodyWriter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BodyWriter").finish_non_exhaustive()
    }
}
