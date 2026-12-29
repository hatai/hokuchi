use crate::{App, Limits, Method, RequestParser, Response, Status};
use raden_runtime::{TcpListener, TcpStream, block_on, sleep, spawn, timeout};
use std::{
    collections::VecDeque,
    future::poll_fn,
    io,
    net::{self, Shutdown, SocketAddr, ToSocketAddrs},
    num::NonZero,
    panic::{AssertUnwindSafe, catch_unwind},
    pin::pin,
    sync::{Arc, Mutex, PoisonError, mpsc},
    task::{Poll, Waker},
    thread,
    time::Duration,
};

/// How many bytes one read takes from a connection.
const READ_SIZE: usize = 8_192;
/// Answers to several requests go out together, up to about this size.
const WRITE_SIZE: usize = 65_536;
/// How long a closing connection waits for the client to close too.
const CLOSE_TIME: Duration = Duration::from_secs(2);
/// How long the server waits after it failed to accept a connection. The usual reason is that no file
/// descriptor is free, and then the next attempt would fail at once too.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// Serves an app over HTTP/1.1 at an address. It returns only when it cannot start.
///
/// It is a short form of [`Server::bind`] and [`Server::run`].
///
/// ```no_run
/// use raden::{App, serve};
///
/// let mut app = App::new();
/// app.get("/", async |c| c.text("Hello"));
/// serve(app, "127.0.0.1:3000")?;
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn serve(app: App, address: impl ToSocketAddrs) -> io::Result<()> {
    Server::bind(app, address)?.run()
}

/// An HTTP/1.1 server for an [`App`]. It works on Linux and macOS.
///
/// It has no time limits for clients yet, so do not open it to the internet. When a handler panics, its
/// client gets the status 500, and the other connections go on.
pub struct Server {
    app: Arc<App>,
    listener: net::TcpListener,
}

impl Server {
    /// Starts to listen. With port 0, the system chooses a free port. Clients can connect from now on,
    /// but they get answers only from [`run`](Self::run).
    pub fn bind(app: App, address: impl ToSocketAddrs) -> io::Result<Self> {
        Ok(Self {
            app: Arc::new(app),
            listener: net::TcpListener::bind(address)?,
        })
    }

    /// Returns the address that it listens on.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Answers requests, with one thread for each core. It returns only when it cannot start.
    ///
    /// The connections are divided evenly between the threads. Each one stays on its thread, so a
    /// handler that computes for a long time delays the other connections of that thread.
    pub fn run(self) -> io::Result<()> {
        let threads = thread::available_parallelism().map_or(1, NonZero::get);
        let inboxes: Vec<_> = (0..threads).map(|_| Inbox::default()).collect();
        thread::scope(|scope| {
            let _close = CloseOnDrop(&inboxes);
            let (sender, starts) = mpsc::channel();
            for inbox in &inboxes {
                let (app, sender) = (&self.app, sender.clone());
                scope.spawn(move || {
                    let work = async {
                        let _ = sender.send(Ok(()));
                        serve_inbox(app, inbox).await;
                    };
                    if let Err(error) = block_on(work) {
                        let _ = sender.send(Err(error));
                    }
                });
            }
            for start in starts.iter().take(threads) {
                start?;
            }
            block_on(accept_all(self.listener, &inboxes))?
        })
    }
}

/// Gives each new connection to the next thread.
///
/// If the threads accepted the connections themselves, the first one that wakes would take most of
/// them.
async fn accept_all(listener: net::TcpListener, inboxes: &[Inbox]) -> io::Result<()> {
    let listener = TcpListener::from_std(listener)?;
    let mut next = inboxes.iter().cycle();
    loop {
        match listener.accept_std().await {
            Ok((stream, _)) => next.next().expect("a thread").send(stream),
            Err(_) => sleep(ACCEPT_PAUSE).await,
        }
    }
}

/// The new connections of a thread.
#[derive(Default)]
struct Inbox {
    state: Mutex<InboxState>,
}

#[derive(Default)]
struct InboxState {
    streams: VecDeque<net::TcpStream>,
    waker: Option<Waker>,
    is_closed: bool,
}

impl Inbox {
    fn send(&self, stream: net::TcpStream) {
        self.change(|state| state.streams.push_back(stream));
    }

    fn change(&self, change: impl FnOnce(&mut InboxState)) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut state);
        let waker = state.waker.take();
        drop(state);
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Waits for the next connection. It returns `None` after the end.
    async fn receive(&self) -> Option<net::TcpStream> {
        poll_fn(|context| {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let stream = state.streams.pop_front();
            if stream.is_none() && !state.is_closed {
                state.waker = Some(context.waker().clone());
                return Poll::Pending;
            }
            Poll::Ready(stream)
        })
        .await
    }
}

/// Ends the threads, so that [`Server::run`] can return an error.
struct CloseOnDrop<'a>(&'a [Inbox]);

impl Drop for CloseOnDrop<'_> {
    fn drop(&mut self) {
        for inbox in self.0 {
            inbox.change(|state| state.is_closed = true);
        }
    }
}

async fn serve_inbox(app: &Arc<App>, inbox: &Inbox) {
    while let Some(stream) = inbox.receive().await {
        let app = Arc::clone(app);
        let serve = async move {
            let stream = TcpStream::from_std(stream)?;
            serve_connection(&app, &stream).await
        };
        spawn(async {
            // An error means that the client is gone, so nobody needs to know it.
            let _ = serve.await;
        })
        .detach();
    }
}

/// Returns `None` when the future panics, so that the thread and its other connections go on. The panic
/// hook has already reported the panic.
async fn without_panic<T>(future: impl Future<Output = T>) -> Option<T> {
    let mut future = pin!(future);
    poll_fn(|context| {
        // Nothing polls the future again, and the app is only shared through `&`.
        let poll = AssertUnwindSafe(|| future.as_mut().poll(context));
        catch_unwind(poll).map_or(Poll::Ready(None), |poll| poll.map(Some))
    })
    .await
}

async fn serve_connection(app: &App, stream: &TcpStream) -> io::Result<()> {
    let mut parser = RequestParser::new(Limits::default());
    let mut buffer = [0; READ_SIZE];
    loop {
        let mut out = Vec::new();
        while let Some(message) = parser.parse().transpose() {
            let stays_open = match message {
                Ok(message) => {
                    let method = message.request.method;
                    let response = without_panic(app.request(message.request)).await;
                    response
                        .unwrap_or_else(|| plain(Status::INTERNAL_SERVER_ERROR))
                        .encode(method, message.keep_alive, &mut out)
                }
                Err(error) => plain(error.status()).encode(Method::Get, false, &mut out),
            };
            if !stays_open {
                stream.write_all(&out).await?;
                return close(stream, &mut buffer).await;
            }
            if out.len() >= WRITE_SIZE {
                stream.write_all(&out).await?;
                out.clear();
            }
        }
        if parser.take_continue() {
            out.extend_from_slice(b"HTTP/1.1 100 Continue\r\n\r\n");
        }
        stream.write_all(&out).await?;
        match stream.read(&mut buffer).await? {
            0 => return Ok(()),
            count => parser.push(&buffer[..count]),
        }
    }
}

/// A response of the server itself, for a request that the app did not answer.
fn plain(status: Status) -> Response {
    Response::text(format!("{} {}", status.code(), status.reason())).with_status(status)
}

/// Closes a connection so that the client gets the whole response.
///
/// If the client still sends data when the connection closes, the system of the client drops what the
/// client has not read. So the server first reads that data.
async fn close(stream: &TcpStream, buffer: &mut [u8]) -> io::Result<()> {
    stream.shutdown(Shutdown::Write)?;
    let read = async {
        while stream.read(buffer).await? != 0 {}
        io::Result::Ok(())
    };
    timeout(CLOSE_TIME, read).await.unwrap_or(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_inbox_ends_after_its_last_connection() -> io::Result<()> {
        let inbox = Inbox::default();
        let listener = net::TcpListener::bind("127.0.0.1:0")?;
        let connect = || net::TcpStream::connect(listener.local_addr()?);
        thread::scope(|scope| {
            let close = CloseOnDrop(std::slice::from_ref(&inbox));
            let count = scope.spawn(|| {
                block_on(async {
                    let mut count = 0;
                    while inbox.receive().await.is_some() {
                        count += 1;
                    }
                    count
                })
            });
            inbox.send(connect()?);
            thread::sleep(Duration::from_millis(50));
            inbox.send(connect()?);
            drop(close);
            assert_eq!(count.join().expect("no panic")?, 2);
            Ok(())
        })
    }
}
