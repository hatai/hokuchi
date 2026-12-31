use crate::{Error, LogHandle, Result, log::Log};
use std::{
    fmt,
    future::poll_fn,
    mem,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    task::{Context, Poll, Waker},
};

/// The part of a body that comes over time. See [`Context::stream`] for a response, and [`Context::read`] for a
/// request.
///
/// A clone reads from the same stream, so each piece goes to only one of them. Only one task can wait for a piece
/// at a time.
///
/// [`Context::stream`]: crate::Context::stream
/// [`Context::read`]: crate::Context::read
#[derive(Clone)]
pub struct BodyStream(Arc<Reader>);

struct Reader {
    /// `None` after its end.
    producer: Mutex<Option<Producer>>,
    slot: Arc<Mutex<Slot>>,
    /// Gets the reason when the server cannot send the rest.
    log: Option<LogHandle>,
    /// Whether the server can send comments between the lines.
    has_events: bool,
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
    /// Waits until the reader has taken the piece, or needs one.
    writer: Option<Waker>,
}

/// Gives a [`BodyStream`] the pieces that the server gets from a client. Without the end, the reader gets an
/// error.
pub(crate) struct BodyInput {
    slot: Arc<Mutex<Slot>>,
    end: Arc<Mutex<End>>,
}

#[derive(Default)]
struct End {
    result: Option<Result<()>>,
    reader: Option<Waker>,
}

/// Sends the pieces of a response body. The producer of [`Context::stream`] gets it.
///
/// [`Context::stream`]: crate::Context::stream
pub struct BodyWriter(Arc<Mutex<Slot>>);

impl BodyStream {
    /// Creates a stream from an async function that writes its pieces, for example for
    /// [`Request::stream`](crate::Request::stream) in a test.
    pub fn new<F>(producer: impl FnOnce(BodyWriter) -> F) -> Self
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        Self::with_log(None, false, producer)
    }

    pub(crate) fn with_log<F>(
        log: Option<LogHandle>,
        has_events: bool,
        producer: impl FnOnce(BodyWriter) -> F,
    ) -> Self
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        let slot = Arc::<Mutex<Slot>>::default();
        let producer = Box::pin(producer(BodyWriter(Arc::clone(&slot))));
        Self(Arc::new(Reader {
            producer: Mutex::new(Some(producer)),
            slot,
            log,
            has_events,
        }))
    }

    /// Returns whether the body consists of server-sent events.
    pub(crate) fn has_events(&self) -> bool {
        self.0.has_events
    }

    /// Writes to the log why the body has no end. A stream without a log of its own uses the one of the app.
    pub(crate) fn log_error(&self, error: &Error, app: &Arc<Log>) {
        match &self.0.log {
            Some(log) => error.log_stream(log),
            None => error.log_stream(&LogHandle::new(Arc::clone(app), false)),
        }
    }

    /// Creates a stream whose pieces come from the server.
    pub(crate) fn pipe() -> (BodyInput, Self) {
        let end = Arc::<Mutex<End>>::default();
        let end_too = Arc::clone(&end);
        let wait = poll_fn(move |context| {
            let mut end = lock(&end_too);
            end.reader = Some(context.waker().clone());
            end.result.take().map_or(Poll::Pending, Poll::Ready)
        });
        let stream = Self::new(|_| wait);
        let slot = Arc::clone(&stream.0.slot);
        (BodyInput { slot, end }, stream)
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
            wake(slot, |slot| &mut slot.writer);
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

impl BodyInput {
    /// Waits until the reader needs a piece. It returns `false` if nobody reads any more.
    pub(crate) async fn is_wanted(&self) -> bool {
        poll_fn(|context| {
            let mut slot = lock(&self.slot);
            if slot.is_closed || slot.piece.is_empty() && slot.reader.is_some() {
                return Poll::Ready(!slot.is_closed);
            }
            slot.writer = Some(context.waker().clone());
            Poll::Pending
        })
        .await
    }

    /// Returns whether nobody reads any more.
    pub(crate) fn is_closed(&self) -> bool {
        lock(&self.slot).is_closed
    }

    /// Gives the reader a piece. Call it only after [`is_wanted`](Self::is_wanted).
    pub(crate) fn write(&self, piece: Vec<u8>) {
        let mut slot = lock(&self.slot);
        slot.piece = piece;
        wake(slot, |slot| &mut slot.reader);
    }

    /// Ends the body. Only the first call counts.
    pub(crate) fn end(&self, result: Result<()>) {
        let mut end = lock(&self.end);
        end.result.get_or_insert(result);
        wake(end, |end| &mut end.reader);
    }
}

impl Drop for BodyInput {
    fn drop(&mut self) {
        self.end(Err(Error::new(
            "the server has stopped to read the request body",
        )));
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Unlocks the value before it wakes a side, because a waker can run any code.
fn wake<T>(mut value: MutexGuard<'_, T>, side: impl FnOnce(&mut T) -> &mut Option<Waker>) {
    let waker = side(&mut value).take();
    drop(value);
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
