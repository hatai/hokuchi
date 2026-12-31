use std::{fmt, io, time::Duration};

#[cfg(target_os = "linux")]
mod epoll;
#[cfg(target_os = "linux")]
use epoll as sys;
#[cfg(target_os = "macos")]
mod kqueue;
#[cfg(target_os = "macos")]
use kqueue as sys;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::{self as sys, raw};

/// Everything that has a descriptor. On Windows, only sockets work.
#[cfg(not(windows))]
pub use std::os::fd::AsFd as AsSource;
#[cfg(windows)]
pub use std::os::windows::io::AsSocket as AsSource;

/// The token of [`Poller::notify`], which no source can have.
const NOTIFY: usize = usize::MAX;

/// Waits for many sockets on one thread, with epoll on Linux, kqueue on macOS, and the state notifications of
/// Winsock on Windows, which need Windows 11 or Windows Server 2022.
///
/// It reports a source once each time that the source becomes ready (edge-triggered). Therefore read
/// or write until the source returns [`WouldBlock`](io::ErrorKind::WouldBlock) before you wait again.
///
/// ```
/// use hokuchi_runtime::{Events, Poller};
/// use std::net::{TcpListener, TcpStream};
///
/// let listener = TcpListener::bind("127.0.0.1:0")?;
/// listener.set_nonblocking(true)?;
/// let poller = Poller::new()?;
/// poller.add(&listener, 7)?;
///
/// let _client = TcpStream::connect(listener.local_addr()?)?;
/// let mut events = Events::with_capacity(64);
/// poller.wait(&mut events, None)?;
/// assert!(events.iter().any(|event| event.token == 7 && event.is_readable));
/// # Ok::<(), std::io::Error>(())
/// ```
#[derive(Debug)]
pub struct Poller {
    selector: sys::Selector,
}

/// What a [`Poller`] found. Reuse it for every wait.
pub struct Events {
    buffer: Box<[sys::RawEvent]>,
    len: usize,
}

/// A source that is ready.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Event {
    /// The token that the source was added with.
    pub token: usize,
    /// Whether a read makes progress. The end of the data and an error count too.
    pub is_readable: bool,
    /// Whether a write makes progress. An error counts too.
    pub is_writable: bool,
    /// Whether a read can take less than it has room for although something follows: the end of the
    /// data, an error, or data after an urgent byte. No later event has to report it again.
    pub(crate) has_more_after_short_read: bool,
}

impl Poller {
    /// Creates a poller without sources.
    pub fn new() -> io::Result<Self> {
        let selector = sys::Selector::new()?;
        Ok(Self { selector })
    }

    /// Reports from now on when `source` is ready to read or to write, with this token.
    ///
    /// The source must be in non-blocking mode. The token `usize::MAX` is reserved.
    ///
    /// Do not add a source twice: Linux refuses it, but macOS replaces the token. Call
    /// [`remove`](Self::remove) before you close the source, because Linux otherwise reports it as long
    /// as a duplicate of it is open. Windows refuses a source while another poller has a duplicate of it.
    pub fn add(&self, source: &impl AsSource, token: usize) -> io::Result<()> {
        if token == NOTIFY {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the token usize::MAX is reserved",
            ));
        }
        self.selector.add(raw(source), token)
    }

    /// Stops the reports for `source`.
    ///
    /// On Windows, [`wait`](Self::wait) can still return what happened to it before. So do not give its token
    /// to another source, and [`add`](Self::add) the source again only after such a wait.
    pub fn remove(&self, source: &impl AsSource) -> io::Result<()> {
        self.selector.remove(raw(source))
    }

    /// Waits until a source is ready, [`notify`](Self::notify) is called, or the time is over, and
    /// replaces the content of `events`.
    ///
    /// It can also return early without events, for example because of a signal.
    pub fn wait(&self, events: &mut Events, timeout: Option<Duration>) -> io::Result<()> {
        events.len = 0;
        events.len = none_if_interrupted(self.selector.wait(&mut events.buffer, timeout))?;
        Ok(())
    }

    /// Ends the current [`wait`](Self::wait), or the next one if there is none. Any thread can call it.
    ///
    /// If several threads wait, it can end the wait of only one of them. Several calls can count as one.
    pub fn notify(&self) -> io::Result<()> {
        self.selector.notify()
    }
}

impl Events {
    /// Creates a list for at most `capacity` events per wait. The others wait for the next one.
    ///
    /// It panics if `capacity` is 0.
    pub fn with_capacity(capacity: usize) -> Self {
        assert!(capacity > 0, "the capacity must be greater than 0");
        Self {
            buffer: vec![sys::RawEvent::EMPTY; capacity].into(),
            len: 0,
        }
    }

    /// Returns the events of the last wait. The same token can come twice.
    pub fn iter(&self) -> impl Iterator<Item = Event> {
        let events = self.buffer[..self.len].iter().map(sys::RawEvent::event);
        // On Windows, the end of a source is an event too, but nobody waits for it. On macOS, so is a notification.
        events.filter(|event| event.token != NOTIFY && (event.is_readable || event.is_writable))
    }
}

impl fmt::Debug for Events {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

#[cfg(not(windows))]
fn raw(source: &impl AsSource) -> sys::RawSource {
    std::os::fd::AsRawFd::as_raw_fd(&source.as_fd())
}

/// Turns the result of a system call into an error if it is -1.
#[cfg(not(windows))]
pub fn check(result: i32) -> io::Result<i32> {
    if result == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(result)
}

/// Turns the interruption of a wait by a signal into a wait without events.
fn none_if_interrupted(found: io::Result<usize>) -> io::Result<usize> {
    match found {
        Err(error) if error.kind() == io::ErrorKind::Interrupted => Ok(0),
        found => found,
    }
}

#[cfg(test)]
mod tests {
    use super::none_if_interrupted;
    use std::io::ErrorKind::{Interrupted, InvalidInput};

    #[test]
    fn only_an_interruption_is_no_error() {
        let kind = |found| none_if_interrupted(found).map_err(|error| error.kind());
        assert_eq!(kind(Ok(3)), Ok(3));
        assert_eq!(kind(Err(Interrupted.into())), Ok(0));
        assert_eq!(kind(Err(InvalidInput.into())), Err(InvalidInput));
    }
}
