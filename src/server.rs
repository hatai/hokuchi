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
    time::{Duration, Instant},
};

/// How many bytes one read takes from a connection.
const READ_SIZE: usize = 8_192;
/// Answers to several requests go out together, up to about this size.
const WRITE_SIZE: usize = 65_536;
/// How long the server waits for the first byte of the next request.
const IDLE_TIME: Duration = Duration::from_secs(60);
/// How long a client has for the headers of a request, from their first byte to their last one.
const HEADER_TIME: Duration = Duration::from_secs(30);
/// How long the server waits for the next part of a body.
const BODY_TIME: Duration = Duration::from_secs(30);
/// How much of the time for a body each of its bytes gives back. So a client that sends less than
/// 1000 bytes per second for a long time is too slow, although it never stops.
const BODY_BYTE_TIME: Duration = Duration::from_millis(1);
/// How long the server waits until the client takes the next part of an answer. A part can be large,
/// because the system asks for more only when a third of its buffer is free.
const WRITE_TIME: Duration = Duration::from_secs(60);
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
/// It closes a connection whose client is too slow, or sends no request for a minute. When a handler
/// panics, its client gets the status 500, and the other connections go on.
pub struct Server {
    app: Arc<App>,
    listener: net::TcpListener,
    limits: TimeLimits,
}

#[derive(Clone, Copy)]
struct TimeLimits {
    idle: Duration,
    header: Duration,
    body: Duration,
    write: Duration,
    close: Duration,
}

impl Server {
    /// Starts to listen. With port 0, the system chooses a free port. Clients can connect from now on,
    /// but they get answers only from [`run`](Self::run).
    pub fn bind(app: App, address: impl ToSocketAddrs) -> io::Result<Self> {
        Ok(Self {
            app: Arc::new(app),
            listener: net::TcpListener::bind(address)?,
            limits: TimeLimits {
                idle: IDLE_TIME,
                header: HEADER_TIME,
                body: BODY_TIME,
                write: WRITE_TIME,
                close: CLOSE_TIME,
            },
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
                        serve_inbox(app, inbox, self.limits).await;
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

async fn serve_inbox(app: &Arc<App>, inbox: &Inbox, limits: TimeLimits) {
    while let Some(stream) = inbox.receive().await {
        let app = Arc::clone(app);
        let serve = async move {
            let stream = TcpStream::from_std(stream)?;
            serve_connection(&app, &stream, limits).await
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

/// The times when the server stops to wait for the next request. They start when the request before it
/// has its answer.
#[derive(Default)]
struct Deadlines {
    idle: Option<Instant>,
    header: Option<Instant>,
    body: Option<Instant>,
}

impl Deadlines {
    /// Returns when the server stops to wait for more data, after it has read `count` bytes.
    fn next(
        &mut self,
        parser: &RequestParser,
        limits: &TimeLimits,
        count: usize,
        now: Instant,
    ) -> Instant {
        if parser.is_idle() {
            // Empty lines can come before a request. They do not give more time.
            self.header = None;
            return *self.idle.get_or_insert(now + limits.idle);
        }
        if parser.is_before_body() {
            return *self.header.get_or_insert(now + limits.header);
        }
        let latest = now + limits.body;
        let given = BODY_BYTE_TIME * u32::try_from(count).unwrap_or(u32::MAX);
        let deadline = self
            .body
            .map_or(latest, |deadline| latest.min(deadline + given));
        *self.body.insert(deadline)
    }
}

async fn serve_connection(app: &App, stream: &TcpStream, limits: TimeLimits) -> io::Result<()> {
    let mut parser = RequestParser::new(Limits::default());
    let mut buffer = [0; READ_SIZE];
    let mut count = 0;
    let mut deadlines = Deadlines::default();
    loop {
        let mut out = Vec::new();
        while let Some(message) = parser.parse().transpose() {
            deadlines = Deadlines::default();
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
                return finish(stream, &out, &mut buffer, limits).await;
            }
            if out.len() >= WRITE_SIZE {
                send(stream, &out, limits.write).await?;
                out.clear();
            }
        }
        if parser.take_continue() {
            out.extend_from_slice(b"HTTP/1.1 100 Continue\r\n\r\n");
        }
        send(stream, &out, limits.write).await?;
        let now = Instant::now();
        let deadline = deadlines.next(&parser, &limits, count, now);
        if parser.is_idle() && deadline <= now {
            // The client goes on to send empty lines.
            return Ok(());
        }
        let time = deadline.saturating_duration_since(now);
        match timeout(time, stream.read(&mut buffer)).await {
            Ok(result) => {
                count = result?;
                if count == 0 {
                    return Ok(());
                }
                parser.push(&buffer[..count]);
            }
            Err(_) if parser.is_idle() => return Ok(()),
            Err(_) => {
                out.clear();
                plain(Status::REQUEST_TIMEOUT).encode(Method::Get, false, &mut out);
                return finish(stream, &out, &mut buffer, limits).await;
            }
        }
    }
}

/// Sends all of `data`. Each part of it has the same time.
async fn send(stream: &TcpStream, mut data: &[u8], time: Duration) -> io::Result<()> {
    while !data.is_empty() {
        let count = timeout(time, stream.write(data)).await;
        data = &data[count.map_err(|_| io::ErrorKind::TimedOut)??..];
    }
    Ok(())
}

/// A response of the server itself, for a request that the app did not answer.
fn plain(status: Status) -> Response {
    Response::text(format!("{} {}", status.code(), status.reason())).with_status(status)
}

/// Sends the last answers, and closes the connection so that the client gets all of them.
///
/// If the client still sends data when the connection closes, the system of the client drops what the
/// client has not read. So the server first reads that data.
async fn finish(
    stream: &TcpStream,
    out: &[u8],
    buffer: &mut [u8],
    limits: TimeLimits,
) -> io::Result<()> {
    send(stream, out, limits.write).await?;
    stream.shutdown(Shutdown::Write)?;
    let read = async {
        while stream.read(buffer).await? != 0 {}
        io::Result::Ok(())
    };
    timeout(limits.close, read).await.unwrap_or(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{ErrorKind, Read, Write},
        iter,
    };

    const REQUEST: &[u8] = b"GET / HTTP/1.1\r\nHost: a\r\n\r\n";
    /// No test waits for so long.
    const LONG: Duration = Duration::from_secs(60);
    const NO_LIMITS: TimeLimits = TimeLimits {
        idle: LONG,
        header: LONG,
        body: LONG,
        write: LONG,
        close: LONG,
    };

    /// Starts a server that runs until the end of the test.
    fn start(limits: TimeLimits) -> io::Result<SocketAddr> {
        let mut app = App::new();
        app.get("/", async |c| c.text("Hello"));
        app.post("/", async |mut c| {
            let body = c.take_body();
            c.text(body.len().to_string())
        });
        app.get("/large", async |c| c.text("x".repeat(3_000_000)));
        let mut server = Server::bind(app, "127.0.0.1:0")?;
        server.limits = limits;
        let address = server.local_addr()?;
        thread::spawn(|| server.run());
        Ok(address)
    }

    fn connect(address: SocketAddr) -> io::Result<net::TcpStream> {
        let client = net::TcpStream::connect(address)?;
        client.set_nodelay(true)?;
        client.set_read_timeout(Some(Duration::from_secs(5)))?;
        Ok(client)
    }

    fn is_timeout_answer(answer: &str) -> bool {
        answer.starts_with("HTTP/1.1 408 Request Timeout\r\n")
            && answer.contains("\r\nconnection: close\r\n")
            && answer.ends_with("\r\n\r\n408 Request Timeout")
    }

    #[test]
    fn a_connection_without_a_request_closes_without_an_answer() -> io::Result<()> {
        let idle = Duration::from_millis(300);
        let address = start(TimeLimits { idle, ..NO_LIMITS })?;
        assert_eq!(io::read_to_string(connect(address)?)?, "");

        // Each request gives the connection the whole time again.
        let mut client = connect(address)?;
        let begin = Instant::now();
        for _ in 0..3 {
            thread::sleep(idle / 2);
            client.write_all(REQUEST)?;
        }
        let answers = io::read_to_string(client)?;
        assert_eq!(answers.matches("Hello").count(), 3, "{answers}");
        assert!(answers.ends_with("Hello"), "{answers}");
        assert!(begin.elapsed() >= idle / 2 * 3 + idle);
        Ok(())
    }

    #[test]
    fn empty_lines_do_not_keep_a_connection() -> io::Result<()> {
        let idle = Duration::from_millis(300);
        let address = start(TimeLimits { idle, ..NO_LIMITS })?;
        let mut client = connect(address)?;
        let begin = Instant::now();
        // The server always finds more of them.
        while client.write_all(&b"\r\n".repeat(50_000)).is_ok() {
            assert!(begin.elapsed() < idle * 10);
        }
        assert!(begin.elapsed() >= idle);
        Ok(())
    }

    #[test]
    fn slow_headers_get_the_status_408() -> io::Result<()> {
        let header = Duration::from_millis(300);
        let address = start(TimeLimits {
            header,
            ..NO_LIMITS
        })?;
        let mut client = connect(address)?;
        // The time for the headers of the second request starts with their first byte.
        client.write_all(REQUEST)?;
        thread::sleep(header);
        client.write_all(REQUEST)?;
        thread::sleep(header);
        let begin = Instant::now();
        let mut writer = client.try_clone()?;
        thread::spawn(move || {
            // Many small parts do not give more time.
            writer.write_all(b"GET / HTTP/1.1\r\nA: ")?;
            while writer.write_all(b"x").is_ok() {
                thread::sleep(Duration::from_millis(20));
            }
            io::Result::Ok(())
        });
        let mut answers = String::new();
        client.read_to_string(&mut answers)?;
        assert!(begin.elapsed() >= header);
        let (first, last) = answers.split_at(answers.rfind("HTTP/1.1").expect("an answer"));
        assert_eq!(first.matches("Hello").count(), 2, "{answers}");
        assert!(is_timeout_answer(last), "{answers}");
        Ok(())
    }

    #[test]
    fn a_body_that_stops_gets_the_status_408() -> io::Result<()> {
        let body = Duration::from_millis(400);
        let address = start(TimeLimits { body, ..NO_LIMITS })?;
        let mut client = connect(address)?;
        let begin = Instant::now();
        // The bytes of a part give enough time for the next one.
        client.write_all(b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 2500\r\n\r\n")?;
        for _ in 0..5 {
            thread::sleep(body / 4);
            client.write_all(&[b'x'; 500])?;
        }
        client.write_all(b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 5\r\n\r\nxx")?;
        let answers = io::read_to_string(client)?;
        assert!(begin.elapsed() >= body / 4 * 5 + body);
        let (first, last) = answers.split_at(answers.rfind("HTTP/1.1").expect("an answer"));
        assert!(first.starts_with("HTTP/1.1 200 OK\r\n"), "{answers}");
        assert!(first.ends_with("\r\n\r\n2500"), "{answers}");
        assert!(is_timeout_answer(last), "{answers}");
        Ok(())
    }

    #[test]
    fn deadlines_move_only_for_enough_data() {
        let second = Duration::from_secs(1);
        let limits = TimeLimits {
            idle: second * 60,
            header: second * 30,
            body: second * 20,
            ..NO_LIMITS
        };
        let start = Instant::now();
        let mut parser = RequestParser::new(Limits::default());
        let mut deadlines = Deadlines::default();
        let mut next = |data: &[u8], count, seconds| {
            parser.push(data);
            assert_eq!(parser.parse(), Ok(None));
            deadlines.next(&parser, &limits, count, start + second * seconds) - start
        };
        assert_eq!(next(b"", 0, 0), second * 60);
        // Empty lines do not give more time, also when they come in two parts.
        assert_eq!(next(b"\r\n", 2, 10), second * 60);
        assert_eq!(next(b"\r", 1, 20), second * 50);
        assert_eq!(next(b"\n", 1, 25), second * 60);
        assert_eq!(next(b"POST / HTTP/1.1\r\n", 17, 55), second * 85);
        assert_eq!(
            next(b"Host: a\r\nContent-Length: 9\r\n", 28, 60),
            second * 85
        );
        assert_eq!(next(b"\r\n", 2, 70), second * 90);
        // Each byte of the body gives a millisecond, up to the whole time.
        assert_eq!(next(b"x", 1, 80), second * 90 + Duration::from_millis(1));
        assert_eq!(
            next(b"x", 5_000, 80),
            second * 95 + Duration::from_millis(1)
        );
        assert_eq!(next(b"x", 8_000, 80), second * 100);
    }

    #[test]
    fn a_client_that_takes_no_answer_loses_its_connection() -> io::Result<()> {
        let write = Duration::from_millis(300);
        let address = start(TimeLimits { write, ..NO_LIMITS })?;
        let mut client = connect(address)?;
        client.write_all(&b"GET /large HTTP/1.1\r\nHost: a\r\n\r\n".repeat(5))?;
        // The server does not read while it waits, so its system resets the connection.
        client.write_all(REQUEST)?;
        thread::sleep(write * 3);
        let mut answers = Vec::new();
        let result = client.read_to_end(&mut answers);
        assert!(answers.len() < 5 * 3_000_000, "{}", answers.len());
        assert!(result.map_or_else(|error| error.kind() != ErrorKind::WouldBlock, |_| true));
        Ok(())
    }

    #[test]
    fn slow_clients_do_not_stop_others() -> io::Result<()> {
        let address = start(NO_LIMITS)?;
        // Each thread of the server gets one of each kind.
        let starts: [&[u8]; 4] = [
            b"",
            b"GET / HT",
            b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 5\r\n\r\nx",
            b"GET /large HTTP/1.1\r\nHost: a\r\n\r\n",
        ];
        let mut slow = Vec::new();
        let threads = thread::available_parallelism()?.get();
        for start in starts
            .iter()
            .flat_map(|start| iter::repeat_n(start, threads))
        {
            let mut client = connect(address)?;
            client.write_all(start)?;
            slow.push(client);
        }
        for _ in 0..100 {
            let mut client = connect(address)?;
            client.write_all(REQUEST)?;
            client.shutdown(Shutdown::Write)?;
            assert!(io::read_to_string(client)?.ends_with("Hello"));
        }
        Ok(())
    }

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
