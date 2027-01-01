use crate::{
    App, BodyStream, Error, HttpDate, Method, Remote, Request, RequestParser, Response,
    ServerOptions, Status, body::BodyInput, http1::Framing, listener::Listener, log::Log,
};
use hokuchi_runtime::{Socket, Task, TcpStream, block_on, on_stop_signal, sleep, spawn, timeout};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    future::{self, poll_fn},
    io,
    net::{self, Shutdown, SocketAddr, ToSocketAddrs},
    num::NonZero,
    panic::{AssertUnwindSafe, catch_unwind},
    pin::{Pin, pin},
    rc::Rc,
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc},
    task::{Poll, Waker},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// How many bytes one read takes from a connection.
const READ_SIZE: usize = 8_192;
/// Answers to several requests go out together, up to about this size.
const WRITE_SIZE: usize = 65_536;
/// Tells a client that it can send the body.
const CONTINUE: &[u8] = b"HTTP/1.1 100 Continue\r\n\r\n";
/// A line that every client of server-sent events ignores. It does not end the event before it.
const COMMENT: &[u8] = b":\n";
/// How long the server waits after it failed to accept a connection. The usual reason is that no file
/// descriptor is free, and then the next attempt would fail at once too.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);
/// How long the end of the server waits for an output of the log that is slow.
const LOG_TIME: Duration = Duration::from_secs(2);
/// How many clients that wait to be accepted still get their answers when the server stops. Without a
/// limit, new clients could keep the server busy forever.
const BACKLOG: usize = 4_096;

/// Serves an app over HTTP/1.1 at an address, until the process gets the signal SIGTERM or SIGINT (Ctrl+C).
///
/// It is a short form of [`Server::bind`] and [`Server::run_until_signal`].
///
/// ```no_run
/// use hokuchi::{App, serve};
///
/// let mut app = App::new();
/// app.get("/", async |c| c.text("Hello"));
/// serve(app, "127.0.0.1:3000")?;
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn serve<S, V>(app: App<S, V>, address: impl ToSocketAddrs) -> io::Result<()>
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    Server::bind(app, address)?.run_until_signal()
}

/// An HTTP/1.1 server for an [`App`]. It works on Linux, macOS, and Windows 11 or
/// Windows Server 2022 and later.
///
/// It closes a connection whose client is too slow, or sends no request for a minute. When a handler
/// panics, its client gets the status 500, and the other connections go on.
///
/// A [`ServerHandle`] stops it:
///
/// ```
/// use hokuchi::{App, Server};
/// use std::thread;
///
/// let server = Server::bind(App::new(), "127.0.0.1:0")?;
/// let handle = server.handle();
/// let running = thread::spawn(|| server.run());
/// handle.stop();
/// running.join().expect("no panic")?;
/// # Ok::<(), std::io::Error>(())
/// ```
pub struct Server<S = (), V: Default = ()> {
    app: Arc<App<S, V>>,
    listener: Listener,
    options: ServerOptions,
    stop: Arc<Channel<()>>,
}

/// Stops a [`Server`] from another thread. [`Server::handle`] returns it.
#[derive(Clone)]
pub struct ServerHandle {
    stop: Arc<Channel<()>>,
}

impl ServerHandle {
    /// Lets the server finish the requests that it receives or answers now, and then ends
    /// [`Server::run`]. It does not wait for that.
    ///
    /// The server takes no new connections. It ends the ones that wait for their next request at once, and
    /// the ones that have had no request yet after 1 second. After 30 seconds, it closes the others too. A
    /// thread notices the stop only when no handler computes there without an `await`, so such a handler
    /// delays the end.
    pub fn stop(&self) {
        self.stop.send(());
    }
}

impl<S, V> Server<S, V>
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    /// Starts to listen. With port 0, the system chooses a free port. Clients can connect from now on,
    /// but they get answers only from [`run`](Self::run).
    ///
    /// # Panics
    ///
    /// Panics if the app has no state. See [`App::without_state`].
    pub fn bind(app: App<S, V>, address: impl ToSocketAddrs) -> io::Result<Self> {
        app.state();
        Ok(Self::new(app, Listener::bind(address)?))
    }

    /// Starts to listen at the path of a Unix socket, for clients on the same machine, such as a reverse
    /// proxy.
    ///
    /// The file stays after the end of the server. If no program listens there any more, the next
    /// `bind_unix` replaces it. At any other file, it fails with the error
    /// [`AddrInUse`](io::ErrorKind::AddrInUse).
    ///
    /// Who can connect depends on the permissions of the file, which the `umask` of the process decides,
    /// and on the ones of its directory.
    ///
    /// # Panics
    ///
    /// Panics if the app has no state. See [`App::without_state`].
    #[cfg(unix)]
    pub fn bind_unix(app: App<S, V>, path: impl AsRef<std::path::Path>) -> io::Result<Self> {
        app.state();
        Ok(Self::new(app, Listener::bind_unix(path.as_ref())?))
    }

    fn new(app: App<S, V>, listener: Listener) -> Self {
        Self {
            app: Arc::new(app),
            listener,
            options: ServerOptions::default(),
            stop: Arc::default(),
        }
    }

    /// Replaces the settings.
    pub fn with_options(self, options: ServerOptions) -> Self {
        Self {
            options: options.corrected(),
            ..self
        }
    }

    /// Returns the address that it listens on. A Unix socket has none, so the error is
    /// [`Unsupported`](io::ErrorKind::Unsupported) then.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Returns a handle that stops the server. It also works before [`run`](Self::run).
    pub fn handle(&self) -> ServerHandle {
        ServerHandle {
            stop: Arc::clone(&self.stop),
        }
    }

    /// Like [`run`](Self::run), but the first signal SIGTERM or SIGINT (Ctrl+C) also stops the server, as
    /// [`ServerHandle::stop`] does. A second one ends the process at once, with the status 128 plus the
    /// number of the signal.
    ///
    /// On Windows, Ctrl+C, Ctrl+Break and the end of the console do the same. The status is then 0xC000013A.
    pub fn run_until_signal(self) -> io::Result<()> {
        let handle = self.handle();
        let _signal = on_stop_signal(move || handle.stop())?;
        self.run()
    }

    /// Answers requests, with one thread for each core. It returns after [`ServerHandle::stop`], or
    /// when it cannot start.
    ///
    /// Signals do what the program decides. Use [`run_until_signal`](Self::run_until_signal) to stop on them.
    ///
    /// The connections are divided evenly between the threads. Each one stays on its thread, so a
    /// handler that computes for a long time delays the other connections of that thread.
    pub fn run(self) -> io::Result<()> {
        let threads = thread::available_parallelism().map_or(1, NonZero::get);
        let places = Arc::new(Places::new(self.options.max_connections));
        let inboxes: Vec<_> = (0..threads).map(|_| Channel::default()).collect();
        let writer = self.app.log.start_writer()?;
        let result = thread::scope(|scope| {
            let _close = CloseOnDrop(&inboxes);
            let (sender, starts) = mpsc::channel();
            for inbox in &inboxes {
                let (app, sender) = (&self.app, sender.clone());
                scope.spawn(move || {
                    let work = async {
                        let _ = sender.send(Ok(()));
                        serve_inbox(app, inbox, self.options).await;
                    };
                    if let Err(error) = block_on(work) {
                        let _ = sender.send(Err(error));
                    }
                });
            }
            for start in starts.iter().take(threads) {
                start?;
            }
            block_on(accept_all(self.listener, &places, &inboxes, &self.stop))?
        });
        self.app.log.close(&writer, LOG_TIME);
        result
    }
}

/// Gives each new connection to the next thread, until the server stops.
///
/// If the threads accepted the connections themselves, the first one that wakes would take most of
/// them.
async fn accept_all(
    listener: Listener,
    places: &Arc<Places>,
    inboxes: &[Channel<Client>],
    stop: &Channel<()>,
) -> io::Result<()> {
    listener.set_nonblocking()?;
    let listener = Socket::new(listener)?;
    let mut next = inboxes.iter().cycle();
    let mut give = |client| next.next().expect("a thread").send(client);
    {
        let mut accept = pin!(async {
            loop {
                let place = places.take().await;
                match listener.read_with(Listener::accept).await {
                    Ok((stream, remote)) => give(Client {
                        stream,
                        remote,
                        place,
                    }),
                    Err(_) => sleep(ACCEPT_PAUSE).await,
                }
            }
        });
        let mut stop = pin!(stop.receive());
        poll_fn(|context| {
            let _: Poll<()> = accept.as_mut().poll(context);
            stop.as_mut().poll(context)
        })
        .await;
    }
    // The clients that are already there still get their answers, as far as there are places. An error can
    // concern only one of them. While the system has no descriptor left, the rest of them get none.
    (0..BACKLOG)
        .map_while(|_| places.try_take())
        .map(|place| Ok((listener.get_ref().accept()?, place)))
        .take_while(|result: &io::Result<_>| {
            let error = result.as_ref().err().map(io::Error::kind);
            error != Some(io::ErrorKind::WouldBlock)
        })
        .flatten()
        .for_each(|((stream, remote), place)| {
            give(Client {
                stream,
                remote,
                place,
            })
        });
    Ok(())
}

/// A connection on its way to a thread.
struct Client {
    stream: net::TcpStream,
    remote: Remote,
    place: Place,
}

/// The places for connections. All threads share them, so that the server never has more connections than
/// its options allow.
struct Places {
    state: Mutex<PlacesState>,
}

struct PlacesState {
    free: usize,
    /// Waits for a free place.
    waker: Option<Waker>,
}

/// The place of one connection. Its end makes the place free again.
struct Place(Arc<Places>);

impl Places {
    fn new(count: usize) -> Self {
        Self {
            state: Mutex::new(PlacesState {
                free: count,
                waker: None,
            }),
        }
    }

    /// Waits for a free place.
    async fn take(self: &Arc<Self>) -> Place {
        poll_fn(|context| {
            let mut state = self.lock();
            let Some(free) = state.free.checked_sub(1) else {
                state.waker = Some(context.waker().clone());
                return Poll::Pending;
            };
            state.free = free;
            Poll::Ready(Place(Arc::clone(self)))
        })
        .await
    }

    fn try_take(self: &Arc<Self>) -> Option<Place> {
        let mut state = self.lock();
        state.free = state.free.checked_sub(1)?;
        Some(Place(Arc::clone(self)))
    }

    fn lock(&self) -> MutexGuard<'_, PlacesState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.free += 1;
        let waker = state.waker.take();
        drop(state);
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

/// A queue between threads. Only one of them receives.
struct Channel<T> {
    state: Mutex<ChannelState<T>>,
}

struct ChannelState<T> {
    items: VecDeque<T>,
    waker: Option<Waker>,
    is_closed: bool,
}

impl<T> Default for Channel<T> {
    fn default() -> Self {
        Self {
            state: Mutex::new(ChannelState {
                items: VecDeque::new(),
                waker: None,
                is_closed: false,
            }),
        }
    }
}

impl<T> Channel<T> {
    fn send(&self, item: T) {
        self.change(|state| state.items.push_back(item));
    }

    fn change(&self, change: impl FnOnce(&mut ChannelState<T>)) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut state);
        let waker = state.waker.take();
        drop(state);
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Waits for the next item. It returns `None` after the end.
    async fn receive(&self) -> Option<T> {
        poll_fn(|context| {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let item = state.items.pop_front();
            if item.is_none() && !state.is_closed {
                state.waker = Some(context.waker().clone());
                return Poll::Pending;
            }
            Poll::Ready(item)
        })
        .await
    }
}

/// Tells the threads that no more connections come, also when [`Server::run`] returns an error.
struct CloseOnDrop<'a>(&'a [Channel<Client>]);

impl Drop for CloseOnDrop<'_> {
    fn drop(&mut self) {
        for inbox in self.0 {
            inbox.change(|state| state.is_closed = true);
        }
    }
}

async fn serve_inbox<S, V>(app: &Arc<App<S, V>>, inbox: &Channel<Client>, options: ServerOptions)
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    let connections = Rc::new(Connections::default());
    while let Some(client) = inbox.receive().await {
        connections.add(Arc::clone(app), client, options);
    }
    connections.stop(options.stop_time).await;
}

/// The connections of a thread.
#[derive(Default)]
struct Connections {
    open: RefCell<HashMap<u64, Connection>>,
    next_id: Cell<u64>,
    is_stopping: Cell<bool>,
    /// Waits until no connection is open.
    waker: Cell<Option<Waker>>,
}

struct Connection {
    /// Its end cancels the work for the connection, and closes it.
    task: Task<()>,
    /// Wakes it when the server stops, if it waits for a request that has not begun.
    waker: Rc<Cell<Option<Waker>>>,
}

impl Connections {
    fn add<S, V>(self: &Rc<Self>, app: Arc<App<S, V>>, client: Client, options: ServerOptions)
    where
        S: Send + Sync + 'static,
        V: Default + Send + 'static,
    {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        let waker = Rc::<Cell<_>>::default();
        let connections = Rc::clone(self);
        let waker_too = Rc::clone(&waker);
        let task = spawn(async move {
            let Client {
                stream,
                remote,
                place,
            } = client;
            let serve = async {
                let stream = TcpStream::from_std(stream)?;
                let is_stopping = &connections.is_stopping;
                serve_connection(&app, &stream, remote, &options, is_stopping, &waker_too).await
            };
            // An error means that the client is gone, so nobody needs to know it.
            let _ = serve.await;
            drop(place);
            connections.remove(id);
        });
        self.open
            .borrow_mut()
            .insert(id, Connection { task, waker });
    }

    /// Forgets a connection at the end of its task.
    fn remove(&self, id: u64) {
        let connection = self.open.borrow_mut().remove(&id);
        if let Some(connection) = connection {
            connection.task.detach();
        }
        if let Some(waker) = self.waker.take() {
            waker.wake();
        }
    }

    /// Tells the connections that the server stops, and waits for their end for a while.
    async fn stop(&self, time: Duration) {
        self.is_stopping.set(true);
        for connection in self.open.borrow().values() {
            if let Some(waker) = connection.waker.take() {
                waker.wake();
            }
        }
        let end = poll_fn(|context| {
            if self.open.borrow().is_empty() {
                return Poll::Ready(());
            }
            self.waker.set(Some(context.waker().clone()));
            Poll::Pending
        });
        // The end of the thread closes the connections that remain.
        let _ = timeout(time, end).await;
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
    /// Since when the server does not read, because the app takes its time.
    pause: Option<Instant>,
    /// Counts only for a client that has sent no request before the server stops.
    first_request: Option<Instant>,
}

impl Deadlines {
    /// Returns when the server stops to wait for more data, after it has read `count` bytes.
    fn next(
        &mut self,
        parser: &RequestParser,
        options: &ServerOptions,
        count: usize,
        now: Instant,
    ) -> Instant {
        if parser.is_idle() {
            // Empty lines can come before a request. They do not give more time.
            self.header = None;
            return *self.idle.get_or_insert(now + options.idle_time);
        }
        if parser.is_before_body() {
            return *self.header.get_or_insert(now + options.header_time);
        }
        let most = options.body_time;
        let given = options.time_for(count);
        let deadline = self
            .body
            .map_or(now + most, |deadline| extend(deadline, now, given, most));
        *self.body.insert(deadline)
    }

    /// The server reads again, so it moves the end of the body by the time since `pause`.
    fn go_on(&mut self, now: Instant) {
        if let (Some(start), Some(body)) = (self.pause.take(), &mut self.body) {
            *body += now - start;
        }
    }
}

/// Gives a client more time for the bytes that it has sent or taken, but never more than `most` from now.
fn extend(deadline: Instant, now: Instant, given: Duration, most: Duration) -> Instant {
    // The deadline can have passed while a handler computed and nobody looked at the connection.
    (now + most).min(deadline.max(now) + given.min(most))
}

/// Returns `None` when the server stops before the future is ready.
async fn before_stop<T>(
    is_stopping: &Cell<bool>,
    waker: &Cell<Option<Waker>>,
    future: impl Future<Output = T>,
) -> Option<T> {
    let mut future = pin!(future);
    poll_fn(|context| {
        if is_stopping.get() {
            return Poll::Ready(None);
        }
        waker.set(Some(context.waker().clone()));
        future.as_mut().poll(context).map(Some)
    })
    .await
}

async fn serve_connection<S, V>(
    app: &App<S, V>,
    stream: &TcpStream,
    remote: Remote,
    options: &ServerOptions,
    is_stopping: &Cell<bool>,
    waker: &Cell<Option<Waker>>,
) -> io::Result<()>
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    let mut parser = RequestParser::new(options.limits);
    let mut buffer = [0; READ_SIZE];
    let mut count = 0;
    let mut deadlines = Deadlines::default();
    let mut had_request = false;
    let mut write_deadline = Instant::now();
    let mut out = Vec::new();
    loop {
        while let Some(message) = parser
            .parse_or_stream(|request| app.streams(request, remote))
            .transpose()
        {
            deadlines = Deadlines::default();
            had_request = true;
            let stays_open = match message {
                Ok(mut message) => {
                    message.request.remote = Some(remote);
                    message.request.time = http_now();
                    let mut exchange = Exchange {
                        stream,
                        log: &app.log,
                        parser: &mut parser,
                        buffer: &mut buffer,
                        out: &mut out,
                        options,
                        write_deadline: &mut write_deadline,
                        input: None,
                        deadlines: Deadlines::default(),
                        count: 0,
                    };
                    let method = message.request.method;
                    let response = if exchange.parser.is_streaming() {
                        exchange.respond(app, message.request).await?
                    } else {
                        without_panic(app.request(message.request)).await
                    };
                    let response = response.unwrap_or_else(|| plain(Status::INTERNAL_SERVER_ERROR));
                    let can_go_on = message.keep_alive && !is_stopping.get();
                    let encoded = response.encode_start(
                        method,
                        can_go_on && !exchange.parser.is_streaming(),
                        message.framing,
                        http_now(),
                        exchange.out,
                    );
                    let is_whole =
                        if let (Some(framing), Some(body)) = (encoded.rest, response.stream) {
                            exchange.send(body, &response.body, framing).await?
                        } else {
                            true
                        };
                    // Without the end of the body, the client notices that something is wrong.
                    is_whole && encoded.keep_alive
                }
                Err(error) => {
                    plain(error.status()).encode(Method::Get, false, http_now(), &mut out)
                }
            };
            if !stays_open {
                return finish(stream, &out, &mut buffer, options, write_deadline).await;
            }
            if out.len() >= WRITE_SIZE {
                send(stream, &out, options, &mut write_deadline).await?;
                out.clear();
            }
        }
        if parser.take_continue() {
            out.extend_from_slice(CONTINUE);
        }
        send(stream, &out, options, &mut write_deadline).await?;
        out.clear();
        // The next answer uses the same memory, but a large one does not keep it.
        out.shrink_to(WRITE_SIZE);
        let now = Instant::now();
        let deadline = deadlines.next(&parser, options, count, now);
        let read = timeout(
            deadline.saturating_duration_since(now),
            stream.read(&mut buffer),
        );
        let result = if parser.is_idle() {
            match before_stop(is_stopping, waker, read).await {
                Some(result) => result,
                None => {
                    let result = if had_request {
                        // A request that has already arrived still gets its answer.
                        stream.try_read(&mut buffer).ok().map(Ok)
                    } else {
                        let now = Instant::now();
                        let deadline = deadlines
                            .first_request
                            .get_or_insert(now + options.first_request_time);
                        let time = deadline.saturating_duration_since(now);
                        timeout(time, stream.read(&mut buffer)).await.ok()
                    };
                    match result {
                        Some(result) => Ok(result),
                        None => {
                            return finish(stream, b"", &mut buffer, options, write_deadline).await;
                        }
                    }
                }
            }
        } else {
            read.await
        };
        match result {
            Ok(result) => {
                count = result?;
                if count == 0 {
                    return Ok(());
                }
                parser.push(&buffer[..count]);
            }
            Err(_) if parser.is_idle() => return Ok(()),
            Err(_) => {
                plain(Status::REQUEST_TIMEOUT).encode(Method::Get, false, http_now(), &mut out);
                return finish(stream, &out, &mut buffer, options, write_deadline).await;
            }
        }
    }
}

/// The connection while the app answers a request.
struct Exchange<'a> {
    stream: &'a TcpStream,
    log: &'a Arc<Log>,
    /// Keeps what the client sends before the end of the answer.
    parser: &'a mut RequestParser,
    buffer: &'a mut [u8],
    out: &'a mut Vec<u8>,
    options: &'a ServerOptions,
    write_deadline: &'a mut Instant,
    /// Where the rest of the request body goes, if the app reads it in pieces.
    input: Option<BodyInput>,
    deadlines: Deadlines,
    /// The size of the last part of the request body.
    count: usize,
}

impl Exchange<'_> {
    /// Runs the app for a request whose body comes in pieces, and gives it the body. It returns `None` if the app
    /// panics.
    async fn respond<S, V>(
        &mut self,
        app: &App<S, V>,
        mut request: Request,
    ) -> io::Result<Option<Response>>
    where
        S: Send + Sync + 'static,
        V: Default + Send + 'static,
    {
        // The client can wait for the answers to its earlier requests before it sends the body.
        self.flush().await?;
        let (input, body) = BodyStream::pipe();
        self.input = Some(input);
        request.stream = Some(body);
        let handler = pin!(without_panic(app.request(request)));
        let feed = async {
            self.feed().await;
            future::pending().await
        };
        let response = before_end(feed, handler).await.flatten();
        let has_stream = response
            .as_ref()
            .is_some_and(|response| response.stream.is_some());
        let is_unread = self.input.as_ref().is_some_and(BodyInput::is_closed);
        if self.parser.is_streaming() && (is_unread || !has_stream) {
            // The connection can stay open if the rest of the body is here already. An error comes again.
            let _ = self.parser.next_piece();
            self.input = None;
        }
        Ok(response)
    }

    /// Gives the app the body of the request, as fast as it reads. It returns `false` if the client does not
    /// send all of it.
    ///
    /// The caller can drop it at any `await` and start it again.
    async fn feed(&mut self) -> bool {
        let Some(input) = &self.input else {
            return true;
        };
        while self.parser.is_streaming() {
            // The time that the app takes does not count for the client, also if this future is dropped meanwhile.
            self.deadlines.pause.get_or_insert_with(Instant::now);
            if !input.is_wanted().await {
                return true;
            }
            self.deadlines.go_on(Instant::now());
            let error = match self.parser.next_piece() {
                Ok(piece) if !piece.is_empty() => {
                    input.write(piece);
                    continue;
                }
                Ok(_) if !self.parser.is_streaming() => break,
                Ok(_) => {
                    if self.parser.take_continue() {
                        self.out.extend_from_slice(CONTINUE);
                    }
                    let received = async {
                        while !self.out.is_empty() {
                            let count = self.stream.write(self.out).await?;
                            self.out.drain(..count);
                        }
                        self.stream.read(self.buffer).await
                    };
                    let now = Instant::now();
                    let count = std::mem::take(&mut self.count);
                    let deadline = self.deadlines.next(self.parser, self.options, count, now);
                    match timeout(deadline.saturating_duration_since(now), received).await {
                        Ok(Ok(count @ 1..)) => {
                            self.count = count;
                            self.parser.push(&self.buffer[..count]);
                            continue;
                        }
                        Ok(_) => Status::BAD_REQUEST,
                        Err(_) => Status::REQUEST_TIMEOUT,
                    }
                }
                Err(error) => error.status(),
            };
            input.end(Err(Error::from_status(error)));
            return false;
        }
        input.end(Ok(()));
        true
    }

    /// Returns whether the body is complete. Its last part is still in `out`.
    async fn send(
        &mut self,
        mut body: BodyStream,
        start: &[u8],
        mut framing: Framing,
    ) -> io::Result<bool> {
        let mut is_right = framing.write(start, self.out);
        // A comment has no place in a body whose length is known.
        let has_comments = body.has_events() && !matches!(framing, Framing::Length(_));
        let mut is_line_end = start.is_empty() || start.ends_with(b"\n");
        // The answer has begun, so it is too late for the status 100.
        self.parser.take_continue();
        while is_right {
            // The producer can compute for a long time before the next piece.
            self.flush().await?;
            let piece = {
                let mut next = pin!(without_panic(body.next()));
                match poll_once(next.as_mut()).await {
                    Some(piece) => piece,
                    None => loop {
                        let time = self.options.comment_time;
                        let piece = before_end(self.client_end(), next.as_mut());
                        let result = if has_comments {
                            timeout(time, piece).await
                        } else {
                            Ok(piece.await)
                        };
                        match result {
                            Ok(Some(piece)) => break piece,
                            Ok(None) => return Ok(false),
                            // In the middle of a line, the comment would become a part of the event.
                            Err(_) if is_line_end => {
                                framing.write(COMMENT, self.out);
                                self.flush().await?;
                            }
                            Err(_) => {}
                        }
                    },
                }
            };
            match piece {
                Some(Some(Ok(piece))) => {
                    is_line_end = piece.ends_with(b"\n");
                    is_right = framing.write(&piece, self.out);
                }
                Some(None) if framing.finish(self.out) => return Ok(true),
                Some(Some(Err(error))) => {
                    body.log_error(&error, self.log);
                    is_right = false;
                }
                // The body is too short, or the producer has panicked.
                _ => is_right = false,
            }
        }
        Ok(false)
    }

    async fn flush(&mut self) -> io::Result<()> {
        send(self.stream, self.out, self.options, self.write_deadline).await?;
        self.out.clear();
        Ok(())
    }

    /// Gives the producer the rest of the request body, and waits until the client closes the connection.
    ///
    /// It keeps the next requests. While too many of them wait, it waits forever, so that they do not fill the memory.
    async fn client_end(&mut self) {
        if !self.feed().await {
            return;
        }
        while self.parser.unread() < WRITE_SIZE {
            match self.stream.read(self.buffer).await {
                Ok(count @ 1..) => self.parser.push(&self.buffer[..count]),
                _ => return,
            }
        }
        future::pending().await
    }
}

/// Returns the result if the future is ready without waiting.
async fn poll_once<T>(mut future: Pin<&mut impl Future<Output = T>>) -> Option<T> {
    poll_fn(|context| match future.as_mut().poll(context) {
        Poll::Ready(result) => Poll::Ready(Some(result)),
        Poll::Pending => Poll::Ready(None),
    })
    .await
}

/// Returns `None` if `end` is ready before the future.
async fn before_end<T>(
    end: impl Future<Output = ()>,
    mut future: Pin<&mut impl Future<Output = T>>,
) -> Option<T> {
    let mut end = pin!(end);
    poll_fn(|context| {
        if let Poll::Ready(result) = future.as_mut().poll(context) {
            return Poll::Ready(Some(result));
        }
        end.as_mut().poll(context).map(|()| None)
    })
    .await
}

/// Sends all of `data`, unless the client is too slow.
///
/// The deadline stays with the connection, because the systems can still hold a large part of the last
/// answer when the next one begins.
async fn send(
    stream: &TcpStream,
    mut data: &[u8],
    options: &ServerOptions,
    deadline: &mut Instant,
) -> io::Result<()> {
    let mut now = Instant::now();
    *deadline = (*deadline).max(now + options.write_time);
    while !data.is_empty() {
        let time = deadline.saturating_duration_since(now);
        let result = timeout(time, stream.write(data)).await;
        now = Instant::now();
        // The system reports room only when a third of its buffer is free, which can be more than a
        // megabyte. So the server looks for itself before it gives up.
        let count = result.unwrap_or_else(|_| stream.try_write(data))?;
        let given = options.time_for(count);
        *deadline = extend(*deadline, now, given, options.max_write_time);
        data = &data[count..];
    }
    Ok(())
}

/// Returns the time for the header `date` and for a request, or `None` if the clock of the system is far off.
fn http_now() -> Option<HttpDate> {
    let time = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    HttpDate::from_unix_seconds(time.as_secs().try_into().ok()?).ok()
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
    options: &ServerOptions,
    mut write_deadline: Instant,
) -> io::Result<()> {
    send(stream, out, options, &mut write_deadline).await?;
    stream.shutdown(Shutdown::Write)?;
    let read = async {
        while stream.read(buffer).await? != 0 {}
        io::Result::Ok(())
    };
    timeout(options.close_time, read).await.unwrap_or(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Limits;
    use std::{
        collections::HashSet,
        io::{ErrorKind, Read, Write},
        iter,
    };

    const REQUEST: &[u8] = b"GET / HTTP/1.1\r\nHost: a\r\n\r\n";
    /// No test waits for so long.
    const LONG: Duration = Duration::from_secs(60);
    const NO_LIMITS: ServerOptions = ServerOptions {
        limits: Limits {
            request_line: 100,
            headers: 100,
            body: 5_000,
        },
        max_connections: 1_000,
        idle_time: LONG,
        header_time: LONG,
        body_time: LONG,
        byte_time: Duration::from_millis(1),
        write_time: LONG,
        max_write_time: LONG,
        close_time: LONG,
        comment_time: LONG,
        first_request_time: LONG,
        stop_time: LONG,
    };

    /// Starts a server that runs until the end of the test.
    fn start(options: ServerOptions) -> io::Result<SocketAddr> {
        let mut app = App::new();
        app.get("/", async |c| c.text("Hello"));
        app.post("/", async |mut c| {
            let body = c.take_body();
            c.text(body.len().to_string())
        });
        app.get("/large", async |c| c.text("x".repeat(3_000_000)));
        let mut server = Server::bind(app, "127.0.0.1:0")?;
        server = server.with_options(options);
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

    /// Gives a connection a place of its own.
    fn client(stream: net::TcpStream) -> Client {
        let place = Arc::new(Places::new(1)).try_take().expect("a place");
        Client {
            stream,
            remote: Remote::Tcp(SocketAddr::from(([127, 0, 0, 1], 1))),
            place,
        }
    }

    /// Waits until all data of `count` clients that ended their data has arrived at the server.
    ///
    /// A client can go on before its data arrives, also on one machine. Until the server accepts a
    /// connection, only the system knows its data.
    fn wait_for_requests(address: SocketAddr, count: usize) -> io::Result<()> {
        if !cfg!(target_os = "linux") {
            thread::sleep(Duration::from_millis(200));
            return Ok(());
        }
        let port = format!(":{:04X}", address.port());
        let start = Instant::now();
        loop {
            let table = std::fs::read_to_string("/proc/self/net/tcp")?;
            // The table can list a connection twice, so count the addresses of the clients.
            let arrived: HashSet<_> = table
                .lines()
                .filter_map(|line| {
                    let mut fields = line.split_whitespace().skip(1);
                    let (local, client, state) = (fields.next()?, fields.next()?, fields.next()?);
                    // In the state 08, the end of the data has arrived.
                    (local.ends_with(&port) && state == "08").then_some(client)
                })
                .collect();
            if arrived.len() >= count {
                return Ok(());
            }
            assert!(start.elapsed() < Duration::from_secs(5), "no requests");
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn is_timeout_answer(answer: &str) -> bool {
        answer.starts_with("HTTP/1.1 408 Request Timeout\r\n")
            && answer.contains("\r\nconnection: close\r\n")
            && answer.ends_with("\r\n\r\n408 Request Timeout")
    }

    #[test]
    fn poll_once_does_not_wait() {
        assert_eq!(
            hokuchi_runtime::block_on(poll_once(pin!(async { 1 }))).expect("a runtime"),
            Some(1)
        );
        assert_eq!(
            hokuchi_runtime::block_on(poll_once(pin!(future::pending::<()>()))).expect("a runtime"),
            None
        );
    }

    #[test]
    fn a_connection_without_a_request_closes_without_an_answer() -> io::Result<()> {
        // A pause of the client can take much longer on a busy machine, so half of the time is a lot.
        let idle = Duration::from_millis(800);
        let address = start(ServerOptions {
            idle_time: idle,
            ..NO_LIMITS
        })?;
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
    fn slow_headers_get_the_status_408() -> io::Result<()> {
        let header = Duration::from_millis(300);
        let address = start(ServerOptions {
            header_time: header,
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
        let address = start(ServerOptions {
            body_time: body,
            ..NO_LIMITS
        })?;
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
        let options = ServerOptions {
            idle_time: second * 60,
            header_time: second * 30,
            body_time: second * 20,
            byte_time: Duration::from_millis(2),
            ..NO_LIMITS
        };
        let start = Instant::now();
        let mut parser = RequestParser::new(NO_LIMITS.limits);
        let mut deadlines = Deadlines::default();
        let mut next = |data: &[u8], count, seconds| {
            parser.push(data);
            assert_eq!(parser.parse(), Ok(None));
            deadlines.next(&parser, &options, count, start + second * seconds) - start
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
        // Each byte of the body gives two milliseconds, up to the whole time.
        assert_eq!(next(b"x", 1, 80), second * 90 + Duration::from_millis(2));
        assert_eq!(
            next(b"x", 2_500, 80),
            second * 95 + Duration::from_millis(2)
        );
        assert_eq!(next(b"x", 8_000, 80), second * 100);
        assert_eq!(next(b"x", 500, 110), second * 111);
        let now = start + second * 110;
        deadlines.pause = Some(now - second * 5);
        deadlines.go_on(now);
        // It goes on only once.
        deadlines.go_on(now + second);
        assert_eq!(
            deadlines.next(&parser, &options, 0, now),
            start + second * 116
        );
    }

    #[test]
    fn a_time_that_the_clock_cannot_count_is_no_limit() -> io::Result<()> {
        let forever = Duration::MAX;
        let (address, handle, _) = start_with_handle(ServerOptions {
            limits: NO_LIMITS.limits,
            max_connections: usize::MAX,
            idle_time: forever,
            header_time: forever,
            body_time: forever,
            byte_time: forever,
            write_time: forever,
            max_write_time: forever,
            close_time: forever,
            comment_time: forever,
            first_request_time: forever,
            stop_time: forever,
        })?;
        let mut client = connect(address)?;
        for part in [
            "POST / HT",
            "TP/1.1\r\nHost: a\r\nContent-Length: 4\r\n\r\nxx",
        ] {
            client.write_all(part.as_bytes())?;
            thread::sleep(Duration::from_millis(50));
        }
        client.write_all(b"xx")?;
        client.shutdown(Shutdown::Write)?;
        assert!(io::read_to_string(client)?.ends_with("\r\n\r\nThanks"));

        let mut late = connect(address)?;
        thread::sleep(Duration::from_millis(50));
        handle.stop();
        thread::sleep(Duration::from_millis(50));
        late.write_all(REQUEST)?;
        assert!(io::read_to_string(late)?.ends_with("\r\n\r\nHello"));
        Ok(())
    }

    #[test]
    fn a_long_time_for_an_answer_also_counts_after_its_first_part() -> io::Result<()> {
        let mut client = connect(start(ServerOptions {
            write_time: LONG,
            max_write_time: Duration::from_millis(100),
            ..NO_LIMITS
        })?)?;
        client.write_all(b"GET /large HTTP/1.1\r\nHost: a\r\n\r\n")?;
        client.shutdown(Shutdown::Write)?;
        thread::sleep(Duration::from_millis(400));
        assert!(io::read_to_string(client)?.len() > 3_000_000);
        Ok(())
    }

    #[test]
    fn a_closing_connection_waits_for_the_client_as_long_as_the_options_say() -> io::Result<()> {
        let close = Duration::from_millis(300);
        let mut client = connect(start(ServerOptions {
            close_time: close,
            ..NO_LIMITS
        })?)?;
        let begin = Instant::now();
        client.write_all(b"GET / HTTP/1.0\r\n\r\n")?;
        let mut answer = String::new();
        client.read_to_string(&mut answer)?;
        assert!(answer.ends_with("\r\n\r\nHello"), "{answer}");
        while client.write_all(b"x").is_ok() {
            assert!(begin.elapsed() < Duration::from_secs(5), "still open");
            thread::sleep(Duration::from_millis(1));
        }
        assert!(begin.elapsed() >= close);
        Ok(())
    }

    #[test]
    fn a_request_can_be_as_large_as_the_options_say() -> io::Result<()> {
        let address = start(NO_LIMITS)?;
        for (size, end) in [
            (5_000, "\r\n\r\n5000"),
            (5_001, "\r\n\r\n413 Content Too Large"),
        ] {
            let mut client = connect(address)?;
            write!(
                client,
                "POST / HTTP/1.1\r\nHost: a\r\nContent-Length: {size}\r\n\r\n"
            )?;
            client.write_all(&vec![b'x'; size])?;
            client.shutdown(Shutdown::Write)?;
            let answer = io::read_to_string(client)?;
            assert!(answer.ends_with(end), "{answer}");
        }
        Ok(())
    }

    /// The buffers of the system take a part of the answer, so only `max_write_time` limits the time here.
    #[test]
    fn a_client_that_takes_no_answer_loses_its_connection() -> io::Result<()> {
        let write = Duration::from_millis(300);
        let address = start(ServerOptions {
            write_time: write,
            max_write_time: write,
            ..NO_LIMITS
        })?;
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
    fn the_time_for_an_answer_grows_with_its_bytes() {
        let second = Duration::from_secs(1);
        let start = Instant::now();
        let next = |deadline, count, now| {
            let (deadline, now) = (start + second * deadline, start + second * now);
            extend(deadline, now, NO_LIMITS.time_for(count), second * 600) - start
        };
        assert_eq!(next(60, 0, 20), second * 60);
        assert_eq!(next(60, 1, 20), second * 60 + Duration::from_millis(1));
        assert_eq!(next(60, 5_000, 20), second * 65);
        // Nobody looked at the connection when the deadline passed.
        assert_eq!(next(60, 1_000, 70), second * 71);
        assert_eq!(next(60, 1_000_000, 20), second * 620);
    }

    #[test]
    fn a_steady_client_gets_the_whole_answer() -> io::Result<()> {
        // Within the time limit, the client has to read more than its system holds back. macOS opens the
        // window only when a quarter of the buffer is free, which can be 1 MiB. The client reads many
        // times as much there, because each pause can take much longer on a busy machine.
        let (size, part, time, pause) = if cfg!(target_os = "macos") {
            let (time, pause) = (Duration::from_secs(1), Duration::from_millis(20));
            (80_000_000, 400_000, time, pause)
        } else {
            let (time, pause) = (Duration::from_millis(600), Duration::from_millis(50));
            (10_000_000, 50_000, time, pause)
        };
        let options = ServerOptions {
            write_time: time,
            max_write_time: time,
            ..NO_LIMITS
        };
        let listener = net::TcpListener::bind("127.0.0.1:0")?;
        let mut client = connect(listener.local_addr()?)?;
        let stream = listener.accept()?.0;
        let reader = thread::spawn(move || {
            let mut buffer = vec![0; part];
            let start = Instant::now();
            let mut count = 0;
            // The system of the server, unless it is macOS, reports so little only after the time limit.
            while start.elapsed() < time * 5 / 2 {
                client.read_exact(&mut buffer)?;
                count += buffer.len();
                thread::sleep(pause);
            }
            io::Result::Ok(count + client.read_to_end(&mut Vec::new())?)
        });
        block_on(async {
            let stream = TcpStream::from_std(stream)?;
            let mut deadline = Instant::now();
            send(&stream, &vec![b'x'; size], &options, &mut deadline).await
        })??;
        assert_eq!(reader.join().expect("no panic")?, size);
        Ok(())
    }

    #[test]
    fn an_answer_waits_for_the_ones_before_it() -> io::Result<()> {
        // The time comes either from the start of the answer or from the answers before it.
        for (write, left) in [(LONG, Duration::ZERO), (Duration::ZERO, LONG)] {
            let options = ServerOptions {
                write_time: write,
                ..NO_LIMITS
            };
            let listener = net::TcpListener::bind("127.0.0.1:0")?;
            let client = connect(listener.local_addr()?)?;
            let stream = listener.accept()?.0;
            let reader = block_on(async {
                let stream = TcpStream::from_std(stream)?;
                let mut size = 0;
                while let Ok(count) = stream.try_write(&[b'x'; 100_000]) {
                    size += count;
                }
                let reader = thread::spawn(move || {
                    thread::sleep(Duration::from_millis(100));
                    io::read_to_string(client).map(|answers| answers.len() - size)
                });
                let mut deadline = Instant::now() + left;
                send(&stream, b"next", &options, &mut deadline).await?;
                io::Result::Ok(reader)
            })??;
            assert_eq!(reader.join().expect("no panic")?, 4);
        }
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
        let inbox = Channel::default();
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
            inbox.send(client(connect()?));
            thread::sleep(Duration::from_millis(50));
            inbox.send(client(connect()?));
            drop(close);
            assert_eq!(count.join().expect("no panic")?, 2);
            Ok(())
        })
    }

    /// Runs a server, and returns how to stop it and how to wait for its end.
    fn start_with_handle(
        options: ServerOptions,
    ) -> io::Result<(SocketAddr, ServerHandle, thread::JoinHandle<io::Result<()>>)> {
        let mut app = App::new();
        app.get("/", async |c| c.text("Hello"));
        app.post("/", async |c| c.text("Thanks"));
        app.get("/slow", async |c| {
            let begin = Instant::now();
            poll_fn(|context| {
                context.waker().wake_by_ref();
                let is_done = begin.elapsed() >= Duration::from_secs(1);
                if is_done {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            })
            .await;
            c.text("Done")
        });
        let mut server = Server::bind(app, "127.0.0.1:0")?;
        server = server.with_options(options);
        let (address, handle) = (server.local_addr()?, server.handle());
        Ok((address, handle, thread::spawn(|| server.run())))
    }

    #[test]
    fn a_server_finishes_its_requests_before_it_stops() -> io::Result<()> {
        let (address, handle, running) = start_with_handle(NO_LIMITS)?;
        let mut idle = connect(address)?;
        idle.write_all(REQUEST)?;
        let mut computing = connect(address)?;
        // The second request has not begun when the server stops, so it gets no answer.
        computing.write_all(&b"GET /slow HTTP/1.1\r\nHost: a\r\n\r\n".repeat(2))?;
        let mut sending = connect(address)?;
        sending.write_all(b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 2\r\n\r\nx")?;
        // The first byte shows that the server has the request of the idle client. Nothing shows this for
        // the other two, so they get a lot of time.
        idle.peek(&mut [0])?;
        thread::sleep(Duration::from_millis(300));
        let begin = Instant::now();
        handle.clone().stop();

        let answer = io::read_to_string(idle)?;
        assert!(answer.ends_with("\r\n\r\nHello"), "{answer}");
        assert!(!answer.contains("connection: close"), "{answer}");
        // The slow answer takes longer, so the idle client did not wait for it.
        assert!(begin.elapsed() < Duration::from_millis(500));
        thread::sleep(Duration::from_millis(50));
        assert!(net::TcpStream::connect(address).is_err());
        sending.write_all(b"x")?;
        for (client, body) in [(sending, "Thanks"), (computing, "Done")] {
            let answer = io::read_to_string(client)?;
            assert_eq!(answer.matches("HTTP/1.1 200 OK").count(), 1, "{answer}");
            assert!(answer.contains("\r\nconnection: close\r\n"), "{answer}");
            assert!(answer.ends_with(body), "{answer}");
        }
        running.join().expect("no panic")
    }

    #[test]
    fn a_server_that_stops_does_not_wait_forever() -> io::Result<()> {
        let stop = Duration::from_millis(300);
        let (address, handle, running) = start_with_handle(ServerOptions {
            stop_time: stop,
            ..NO_LIMITS
        })?;
        let mut client = connect(address)?;
        client.write_all(b"GET / HT")?;
        // Nothing shows that the server has the data, so it gets a lot of time.
        thread::sleep(Duration::from_millis(300));
        let begin = Instant::now();
        handle.stop();
        assert_eq!(io::read_to_string(client)?, "");
        assert!(begin.elapsed() >= stop);
        running.join().expect("no panic")
    }

    #[test]
    fn a_thread_serves_several_connections() -> io::Result<()> {
        let mut app = App::new();
        app.get("/", async |c| c.text("Hello"));
        let app = Arc::new(app);
        let listener = net::TcpListener::bind("127.0.0.1:0")?;
        let connections = Rc::new(Connections::default());
        let clients = block_on(async {
            let mut clients = Vec::new();
            for _ in 0..3 {
                let mut stream = connect(listener.local_addr()?)?;
                stream.write_all(REQUEST)?;
                stream.shutdown(Shutdown::Write)?;
                connections.add(Arc::clone(&app), client(listener.accept()?.0), NO_LIMITS);
                clients.push(stream);
            }
            wait_for_requests(listener.local_addr()?, clients.len())?;
            connections.stop(LONG).await;
            io::Result::Ok(clients)
        })??;
        for client in clients {
            assert!(io::read_to_string(client)?.ends_with("\r\n\r\nHello"));
        }
        Ok(())
    }

    #[test]
    fn clients_that_came_before_the_stop_get_their_answers() -> io::Result<()> {
        // The executor accepts 128 connections at a time. Only Linux lets one more wait.
        let count = if cfg!(target_os = "linux") { 129 } else { 100 };
        let mut app = App::new();
        app.get("/", async |c| c.text("Hello"));
        let server = Server::bind(app, "127.0.0.1:0")?;
        let mut clients = Vec::new();
        for _ in 0..count {
            let mut client = connect(server.local_addr()?)?;
            client.write_all(REQUEST)?;
            client.shutdown(Shutdown::Write)?;
            clients.push(client);
        }
        wait_for_requests(server.local_addr()?, count)?;
        server.handle().stop();
        server.run()?;
        for client in clients {
            assert!(io::read_to_string(client)?.ends_with("\r\n\r\nHello"));
        }
        Ok(())
    }

    #[test]
    fn a_new_client_has_time_for_its_first_request_after_the_stop() -> io::Result<()> {
        let (address, handle, running) = start_with_handle(NO_LIMITS)?;
        let mut client = connect(address)?;
        // The server has to accept the client before it stops.
        thread::sleep(Duration::from_millis(100));
        handle.stop();
        thread::sleep(Duration::from_millis(100));
        // The second request gets no answer.
        client.write_all(&REQUEST.repeat(2))?;
        client.shutdown(Shutdown::Write)?;
        let answer = io::read_to_string(client)?;
        assert_eq!(answer.matches("HTTP/1.1 200 OK").count(), 1, "{answer}");
        assert!(answer.contains("\r\nconnection: close\r\n"), "{answer}");
        assert!(answer.ends_with("\r\n\r\nHello"), "{answer}");
        running.join().expect("no panic")
    }

    #[test]
    fn a_first_request_can_end_later_than_the_time_for_its_first_byte() -> io::Result<()> {
        let first_request = Duration::from_millis(400);
        let options = ServerOptions {
            first_request_time: first_request,
            ..NO_LIMITS
        };
        let (address, handle, running) = start_with_handle(options)?;
        let mut client = connect(address)?;
        thread::sleep(Duration::from_millis(100));
        handle.stop();
        client.write_all(&REQUEST[..8])?;
        thread::sleep(first_request * 2);
        client.write_all(&REQUEST[8..])?;
        client.shutdown(Shutdown::Write)?;
        assert!(io::read_to_string(client)?.ends_with("\r\n\r\nHello"));
        running.join().expect("no panic")
    }

    #[test]
    fn a_new_client_without_a_request_does_not_delay_the_stop_for_long() -> io::Result<()> {
        let first_request = Duration::from_millis(600);
        let options = ServerOptions {
            first_request_time: first_request,
            ..NO_LIMITS
        };
        let (address, handle, running) = start_with_handle(options)?;
        let mut client = connect(address)?;
        thread::sleep(Duration::from_millis(100));
        let begin = Instant::now();
        handle.stop();
        // Empty lines can come before a request. They do not give more time.
        thread::sleep(first_request / 2);
        client.write_all(b"\r\n")?;
        assert_eq!(client.read(&mut [0])?, 0);
        let time = begin.elapsed();
        assert!(
            time >= first_request && time < first_request * 3,
            "{time:?}"
        );
        drop(client);
        running.join().expect("no panic")
    }

    #[test]
    fn a_server_that_stops_waits_for_the_end_of_idle_clients() -> io::Result<()> {
        let (address, handle, server) = start_with_handle(NO_LIMITS)?;
        let mut client = connect(address)?;
        client.write_all(REQUEST)?;
        client.read_exact(&mut [0; 17])?;
        thread::sleep(Duration::from_millis(50));
        handle.stop();
        // The client gets the end of the answer and of the data, but the connection is still open.
        let mut rest = String::new();
        client.read_to_string(&mut rest)?;
        assert!(rest.ends_with("\r\n\r\nHello"), "{rest}");
        thread::sleep(Duration::from_millis(50));
        assert!(!server.is_finished());
        client.shutdown(Shutdown::Write)?;
        server.join().expect("no panic")
    }

    #[test]
    fn an_idle_client_that_sends_just_before_the_stop_gets_its_answer() -> io::Result<()> {
        let mut app = App::new();
        app.get("/", async |c| c.text("Hello"));
        let listener = net::TcpListener::bind("127.0.0.1:0")?;
        let connections = Rc::new(Connections::default());
        let mut client = connect(listener.local_addr()?)?;
        block_on(async {
            let stream = listener.accept()?.0;
            let arrivals = stream.try_clone()?;
            connections.add(Arc::new(app), self::client(stream), NO_LIMITS);
            // The first answer makes the client an idle one.
            client.write_all(REQUEST)?;
            client.set_nonblocking(true)?;
            let mut answer = Vec::new();
            let start = Instant::now();
            while !answer.ends_with(b"Hello") {
                assert!(start.elapsed() < Duration::from_secs(5), "no answer");
                sleep(Duration::from_millis(1)).await;
                let mut part = [0; 1_000];
                if let Ok(count) = client.read(&mut part) {
                    answer.extend_from_slice(&part[..count]);
                }
            }
            client.set_nonblocking(false)?;
            // The thread does not look for events between these lines.
            client.write_all(REQUEST)?;
            client.shutdown(Shutdown::Write)?;
            // The request can arrive a moment later, also on one machine.
            let start = Instant::now();
            while !matches!(arrivals.peek(&mut [0; REQUEST.len()]), Ok(count) if count == REQUEST.len())
            {
                assert!(start.elapsed() < Duration::from_secs(5), "no request");
                thread::sleep(Duration::from_millis(1));
            }
            connections.stop(LONG).await;
            io::Result::Ok(())
        })??;
        let answer = io::read_to_string(client)?;
        assert!(answer.contains("\r\nconnection: close\r\n"), "{answer}");
        assert!(answer.ends_with("\r\n\r\nHello"), "{answer}");
        Ok(())
    }
}
