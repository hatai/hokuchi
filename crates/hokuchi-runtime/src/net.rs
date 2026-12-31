use crate::{
    executor::{Executor, current},
    poller::AsSource,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    future::poll_fn,
    io::{self, Read, Write},
    net::{self, Shutdown, SocketAddr},
    rc::{Rc, Weak},
    task::{Context, Poll, Waker},
};

/// Accepts TCP connections without blocking the thread.
///
/// It works only in the [`block_on`](crate::block_on) in which it was made. Several tasks can use it at
/// the same time.
///
/// ```
/// use hokuchi_runtime::{TcpListener, block_on, spawn};
/// use std::{io, net};
///
/// block_on(async {
///     let listener = TcpListener::bind(([127, 0, 0, 1], 0).into())?;
///     let client = net::TcpStream::connect(listener.local_addr()?)?;
///
///     let (stream, address) = listener.accept().await?;
///     assert_eq!(address, client.local_addr()?);
///     stream.write_all(b"hello").await?;
///     drop(stream);
///     assert_eq!(io::read_to_string(client)?, "hello");
///     io::Result::Ok(())
/// })??;
/// # Ok::<(), std::io::Error>(())
/// ```
#[derive(Debug)]
pub struct TcpListener {
    socket: Socket<net::TcpListener>,
}

impl TcpListener {
    /// Listens on `address`. With port 0, the system chooses a free port.
    ///
    /// # Panics
    ///
    /// It panics outside [`block_on`](crate::block_on).
    #[track_caller]
    pub fn bind(address: SocketAddr) -> io::Result<Self> {
        Self::from_std(net::TcpListener::bind(address)?)
    }

    /// Takes a listener of the standard library. With its `try_clone`, several threads can accept the
    /// connections of one address, except on Windows, where only one of the copies can be used.
    ///
    /// # Panics
    ///
    /// It panics outside [`block_on`](crate::block_on).
    #[track_caller]
    pub fn from_std(listener: net::TcpListener) -> io::Result<Self> {
        listener.set_nonblocking(true)?;
        let socket = Socket::new(listener)?;
        Ok(Self { socket })
    }

    /// Returns the address that it listens on.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.inner.local_addr()
    }

    /// Waits for the next connection, and returns it with the address of the client.
    ///
    /// To use the connection on another thread, call [`accept_std`](Self::accept_std) instead.
    ///
    /// An error can concern only one connection, or pass when other connections close, so a server should
    /// go on after it. But it should [`sleep`](crate::sleep) first: when the process has no free file
    /// descriptor, the next call fails at once too.
    pub async fn accept(&self) -> io::Result<(TcpStream, SocketAddr)> {
        let (stream, address) = self.accept_std().await?;
        Ok((TcpStream::from_std(stream)?, address))
    }

    /// Does the same as [`accept`](Self::accept), but returns a connection of the standard library. It
    /// can move to another thread, which passes it to [`TcpStream::from_std`].
    pub async fn accept_std(&self) -> io::Result<(net::TcpStream, SocketAddr)> {
        self.socket.run(|source| &source.read, accept).await
    }

    /// Takes a connection that is already there, and does not wait. Without one, the error is
    /// [`WouldBlock`](io::ErrorKind::WouldBlock).
    pub fn try_accept_std(&self) -> io::Result<(net::TcpStream, SocketAddr)> {
        accept(&self.socket.inner)
    }
}

fn accept(listener: &net::TcpListener) -> io::Result<(net::TcpStream, SocketAddr)> {
    let (stream, address) = listener.accept()?;
    // Small writes go out at once. It fails only if the connection is already gone.
    let _ = stream.set_nodelay(true);
    Ok((stream, address))
}

/// A TCP connection that does not block the thread.
///
/// It works only in the [`block_on`](crate::block_on) in which it was made. One task can read while
/// another one writes. Dropping it closes the connection.
///
/// The futures of one task share a limit of 128 operations before the other tasks run. If the first one
/// is always busy, the next ones can wait for a long time, so give independent work its own task.
#[derive(Debug)]
pub struct TcpStream {
    socket: Socket<net::TcpStream>,
}

impl TcpStream {
    /// Takes a connection of the standard library, for example from another thread.
    ///
    /// # Panics
    ///
    /// It panics outside [`block_on`](crate::block_on).
    #[track_caller]
    pub fn from_std(stream: net::TcpStream) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        let socket = Socket::new(stream)?;
        Ok(Self { socket })
    }

    /// Waits for data, and returns how many bytes it has written to the start of `buffer`. It returns 0
    /// when the other side sends no more data.
    ///
    /// No data is lost when the future is dropped before its end.
    pub async fn read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        let size = buffer.len();
        let read = |mut stream: &net::TcpStream| stream.read(buffer);
        let count = self.socket.run(|source| &source.read, read).await?;
        // The buffer had room for more, so this was all the data, and the poller reports the next change.
        // An attempt that finds nothing is not needed, except after an event that said otherwise.
        let source = &self.socket.source;
        if count < size && !source.has_more_after_short_read.get() {
            source.read.is_ready.set(false);
        }
        Ok(count)
    }

    /// Reads data that is already there, and does not wait. Without data, the error is
    /// [`WouldBlock`](io::ErrorKind::WouldBlock).
    ///
    /// Unlike a [`read`](Self::read) in a [`timeout`](crate::timeout) of zero, it also finds data that
    /// came since the thread last looked for events.
    pub fn try_read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        (&self.socket.inner).read(buffer)
    }

    /// Sends a part of `data`, and returns how many bytes that is. It waits while the other side is slower.
    pub async fn write(&self, data: &[u8]) -> io::Result<usize> {
        let write = |mut stream: &net::TcpStream| stream.write(data);
        self.socket.run(|source| &source.write, write).await
    }

    /// Sends a part of `data` if the system has room for it, and does not wait. Without room, the error is
    /// [`WouldBlock`](io::ErrorKind::WouldBlock).
    ///
    /// It also finds room that is too small for the system to report it. So after a
    /// [`write`](Self::write) in a [`timeout`](crate::timeout), it shows whether the other side is only
    /// slow.
    pub fn try_write(&self, data: &[u8]) -> io::Result<usize> {
        let count = (&self.socket.inner).write(data)?;
        // The poller reports only the end of a wait, and there may be no more wait.
        self.socket.source.write.is_ready.set(true);
        Ok(count)
    }

    /// Sends all of `data`. It waits while the other side is slower.
    ///
    /// If the future is dropped before its end, a part of the data can be sent.
    pub async fn write_all(&self, mut data: &[u8]) -> io::Result<()> {
        while !data.is_empty() {
            let count = self.write(data).await?;
            data = &data[count..];
        }
        Ok(())
    }

    /// Ends one or both directions of the connection. After the end of writing, the other side reads
    /// the end of the data, and can still answer.
    pub fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        self.socket.inner.shutdown(how)
    }
}

/// Any socket that has no type of its own here, such as a [`UdpSocket`]. The caller says how to use it.
///
/// It works only in the [`block_on`](crate::block_on) in which it was made. Dropping it closes the socket.
///
/// ```
/// use hokuchi_runtime::{Socket, block_on};
/// use std::{io, net::UdpSocket};
///
/// let server = UdpSocket::bind("127.0.0.1:0")?;
/// let address = server.local_addr()?;
/// server.set_nonblocking(true)?;
/// block_on(async {
///     let server = Socket::new(server)?;
///     UdpSocket::bind("127.0.0.1:0")?.send_to(b"hello", address)?;
///     let mut buffer = [0; 8];
///     let count = server.read_with(|socket| socket.recv(&mut buffer)).await?;
///     assert_eq!(&buffer[..count], b"hello");
///     io::Result::Ok(())
/// })??;
/// # Ok::<(), std::io::Error>(())
/// ```
///
/// [`UdpSocket`]: std::net::UdpSocket
#[derive(Debug)]
pub struct Socket<S: AsSource> {
    inner: S,
    source: Rc<Source>,
    executor: Weak<Executor>,
}

impl<S: AsSource> Socket<S> {
    /// Takes a socket that does not block. If it blocks, it stops the whole thread.
    ///
    /// # Panics
    ///
    /// It panics outside [`block_on`](crate::block_on).
    #[track_caller]
    pub fn new(inner: S) -> io::Result<Self> {
        let executor = current().expect("a socket needs a block_on on this thread");
        let source = executor.sources.borrow_mut().add();
        // From here on, a drop removes the source.
        let socket = Self {
            inner,
            source,
            executor: Rc::downgrade(&executor),
        };
        executor.poller().add(&socket.inner, socket.source.id)?;
        Ok(socket)
    }

    /// Returns the socket itself.
    pub fn get_ref(&self) -> &S {
        &self.inner
    }

    /// Reads or accepts with `operation`. While its error is [`WouldBlock`](io::ErrorKind::WouldBlock), it
    /// waits until there is something to read, and tries again.
    pub async fn read_with<T>(&self, operation: impl FnMut(&S) -> io::Result<T>) -> io::Result<T> {
        self.run(|source| &source.read, operation).await
    }

    /// Repeats `operation` until it does not need to wait.
    async fn run<T>(
        &self,
        direction: impl Fn(&Source) -> &Direction,
        mut operation: impl FnMut(&S) -> io::Result<T>,
    ) -> io::Result<T> {
        let mut wait = Wait {
            direction: direction(&self.source),
            id: None,
        };
        poll_fn(|context| self.poll(&mut wait, &mut operation, context)).await
    }

    fn poll<T>(
        &self,
        wait: &mut Wait<'_>,
        mut operation: impl FnMut(&S) -> io::Result<T>,
        context: &mut Context<'_>,
    ) -> Poll<io::Result<T>> {
        let Some(executor) = self.executor.upgrade() else {
            return Poll::Ready(Err(io::Error::other("the block_on of the socket is over")));
        };
        while wait.direction.is_ready.get() {
            if !executor.spend() {
                // The other tasks run first.
                context.waker().wake_by_ref();
                return Poll::Pending;
            }
            match operation(&self.inner) {
                // The poller reports the next change, because it comes after this attempt.
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    wait.direction.is_ready.set(false);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                result => return Poll::Ready(result),
            }
        }
        wait.start(context.waker());
        Poll::Pending
    }
}

impl<S: AsSource> Drop for Socket<S> {
    fn drop(&mut self) {
        if let Some(executor) = self.executor.upgrade() {
            let source = executor.sources.borrow_mut().map.remove(&self.source.id);
            drop(source);
            // It fails only if the poller does not know the socket, and then there is nothing to do.
            let _ = executor.poller().remove(&self.inner);
        }
    }
}

/// The sockets of an executor.
#[derive(Debug, Default)]
pub struct Sources {
    map: HashMap<usize, Rc<Source>>,
    next_id: usize,
}

impl Sources {
    fn add(&mut self) -> Rc<Source> {
        let source = Rc::new(Source {
            id: self.next_id,
            // Windows reports new data only after a read has found none, also before the first event.
            has_more_after_short_read: Cell::new(cfg!(windows)),
            read: Direction::default(),
            write: Direction::default(),
        });
        // An id is never used again, so a late event of a closed socket finds nothing.
        self.next_id += 1;
        self.map.insert(source.id, Rc::clone(&source));
        source
    }

    pub fn get(&self, id: usize) -> Option<Rc<Source>> {
        self.map.get(&id).cloned()
    }
}

#[derive(Debug)]
pub struct Source {
    id: usize,
    /// Whether an event had [`has_more_after_short_read`](crate::Event). It stays set.
    pub has_more_after_short_read: Cell<bool>,
    pub read: Direction,
    pub write: Direction,
}

/// Reading or writing.
#[derive(Debug)]
pub struct Direction {
    /// Whether an attempt can succeed. It is false from an attempt that must wait to the next event.
    is_ready: Cell<bool>,
    /// Each waiting operation has an id, because one task can wait for several operations.
    wakers: RefCell<Vec<(u64, Waker)>>,
    next_id: Cell<u64>,
}

impl Default for Direction {
    fn default() -> Self {
        Self {
            is_ready: Cell::new(true),
            wakers: RefCell::default(),
            next_id: Cell::new(0),
        }
    }
}

impl Direction {
    pub fn set_ready(&self) {
        self.is_ready.set(true);
        for (_, waker) in self.wakers.take() {
            waker.wake();
        }
    }
}

/// One operation that waits for a direction of a socket. Its waker leaves the socket when it is dropped.
struct Wait<'a> {
    direction: &'a Direction,
    id: Option<u64>,
}

impl Wait<'_> {
    fn start(&mut self, waker: &Waker) {
        self.stop();
        // A clone can run the code of a user, so nothing is borrowed then.
        let waker = waker.clone();
        let id = self.direction.next_id.get();
        self.direction.next_id.set(id + 1);
        self.id = Some(id);
        self.direction.wakers.borrow_mut().push((id, waker));
    }

    fn stop(&mut self) {
        let Some(own) = self.id.take() else {
            return;
        };
        let mut wakers = self.direction.wakers.borrow_mut();
        // An event may have taken it already.
        let index = wakers.iter().position(|(id, _)| *id == own);
        let waker = index.map(|index| wakers.swap_remove(index));
        // The drop of a waker can run the code of a user too.
        drop(wakers);
        drop(waker);
    }
}

impl Drop for Wait<'_> {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block_on;

    #[test]
    fn a_socket_waits_once_and_is_removed_when_it_closes() {
        let count = || current().map(|executor| executor.sources.borrow().map.len());
        block_on(async {
            let listener = TcpListener::bind(([127, 0, 0, 1], 0).into())?;
            let _client = net::TcpStream::connect(listener.local_addr()?)?;
            let (stream, _) = listener.accept().await?;
            assert_eq!(count(), Some(2));

            // A read waits only once, also when it is polled again, and not after its drop.
            let waiting = || stream.socket.source.read.wakers.borrow().len();
            let mut buffer = [0];
            let mut read = Box::pin(stream.read(&mut buffer));
            for _ in 0..2 {
                let mut context = Context::from_waker(Waker::noop());
                assert!(read.as_mut().poll(&mut context).is_pending());
                assert_eq!(waiting(), 1);
            }
            drop(read);
            assert_eq!(waiting(), 0);
            // A signal during an operation is no error.
            let mut attempts = 0;
            let interrupted = |_: &net::TcpStream| {
                attempts += 1;
                match attempts {
                    1 => Err(io::ErrorKind::Interrupted.into()),
                    _ => Ok(attempts),
                }
            };
            let result = stream.socket.run(|source| &source.write, interrupted);
            assert_eq!(result.await?, 2);

            drop(stream);
            assert_eq!(count(), Some(1));
            drop(listener);
            assert_eq!(count(), Some(0));
            io::Result::Ok(())
        })
        .expect("no error")
        .expect("no error");
    }
}

/// Only epoll says that a read took all the data.
#[cfg(all(test, target_os = "linux"))]
mod linux_tests {
    use super::*;
    use crate::{block_on, sleep, timeout};
    use std::{
        ffi::{c_int, c_void},
        os::fd::{AsRawFd, RawFd},
        time::Duration,
    };

    const MSG_OOB: c_int = 1;

    unsafe extern "C" {
        fn send(fd: RawFd, data: *const c_void, len: usize, flags: c_int) -> isize;
    }

    fn send_urgent_byte(client: &net::TcpStream) {
        // SAFETY: `client` keeps the descriptor open, and the kernel only reads one byte, which lives
        // until the end of the call.
        let sent = unsafe { send(client.as_raw_fd(), b"!".as_ptr().cast(), 1, MSG_OOB) };
        assert_eq!(sent, 1);
    }

    #[test]
    fn a_read_that_takes_all_data_makes_the_next_one_wait() {
        block_on(async {
            let listener = TcpListener::bind(([127, 0, 0, 1], 0).into())?;
            let mut client = net::TcpStream::connect(listener.local_addr()?)?;
            let (stream, _) = listener.accept().await?;
            let is_ready = || stream.socket.source.read.is_ready.get();
            let mut buffer = [0; 4];
            client.write_all(b"123456")?;
            assert_eq!(stream.read(&mut buffer).await?, 4);
            assert!(is_ready());
            assert_eq!(stream.read(&mut buffer).await?, 2);
            assert!(!is_ready());

            // The end of the data comes together with the last part, so no other event reports it.
            client.write_all(b"78")?;
            client.shutdown(Shutdown::Write)?;
            sleep(Duration::from_millis(20)).await;
            assert_eq!(stream.read(&mut buffer).await?, 2);
            assert!(is_ready());
            assert_eq!(stream.read(&mut buffer).await?, 0);
            io::Result::Ok(())
        })
        .expect("no error")
        .expect("no error");
    }

    #[test]
    fn an_urgent_byte_does_not_hide_the_data_after_it() {
        block_on(async {
            let listener = TcpListener::bind(([127, 0, 0, 1], 0).into())?;
            let mut client = net::TcpStream::connect(listener.local_addr()?)?;
            let (stream, _) = listener.accept().await?;
            client.write_all(b"12")?;
            send_urgent_byte(&client);
            client.write_all(b"34")?;
            // One event reports all of it.
            sleep(Duration::from_millis(20)).await;

            let mut buffer = [0; 8];
            assert_eq!(stream.read(&mut buffer).await?, 2);
            let rest = timeout(Duration::from_secs(2), stream.read(&mut buffer));
            assert_eq!(rest.await.expect("the data is there")?, 2);
            assert_eq!(&buffer[..2], b"34");
            io::Result::Ok(())
        })
        .expect("no error")
        .expect("no error");
    }

    #[test]
    fn an_urgent_byte_does_not_delay_the_data_of_a_waiting_read() {
        block_on(async {
            let listener = TcpListener::bind(([127, 0, 0, 1], 0).into())?;
            let mut client = net::TcpStream::connect(listener.local_addr()?)?;
            let (stream, _) = listener.accept().await?;
            let mut buffer = [0; 8];
            client.write_all(b"1")?;
            assert_eq!(stream.read(&mut buffer).await?, 1);

            send_urgent_byte(&client);
            client.write_all(b"2")?;
            let next = timeout(Duration::from_secs(2), stream.read(&mut buffer));
            assert_eq!(next.await.expect("the data is there")?, 1);
            assert_eq!(buffer[0], b'2');
            io::Result::Ok(())
        })
        .expect("no error")
        .expect("no error");
    }
}
