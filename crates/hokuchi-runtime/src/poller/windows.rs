//! See "Winsock socket state notifications" in the documentation of Microsoft. They need Windows 11 or Windows
//! Server 2022.

use super::{AsSource, Event, NOTIFY};
use std::{
    ffi::c_void,
    io,
    os::windows::io::{AsRawHandle, AsRawSocket, FromRawHandle, OwnedHandle, RawHandle, RawSocket},
    ptr,
    time::Duration,
};

pub type RawSource = RawSocket;

const EVENT_IN: u32 = 0x1;
const EVENT_OUT: u32 = 0x2;
const EVENT_HANGUP: u32 = 0x4;
const EVENT_ERR: u32 = 0x40;
/// The other side has ended its data (`HANGUP`), or the connection is broken. Reading then makes progress.
const READABLE: u32 = EVENT_IN | EVENT_HANGUP | EVENT_ERR;
const WRITABLE: u32 = EVENT_OUT | EVENT_HANGUP | EVENT_ERR;
const OP_ENABLE: u8 = 0x1;
const OP_REMOVE: u8 = 0x4;
const TRIGGER_PERSISTENT: u8 = 0x2;
const TRIGGER_EDGE: u8 = 0x8;
const POLLRDNORM: i16 = 0x100;
const POLLWRNORM: i16 = 0x10;
const INVALID_HANDLE_VALUE: RawHandle = ptr::without_provenance_mut(usize::MAX);
const INFINITE: u32 = u32::MAX;
const WAIT_TIMEOUT: i32 = 258;

/// `OVERLAPPED_ENTRY`. Nobody uses the pointer in it.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawEvent {
    key: usize,
    overlapped: usize,
    internal: usize,
    /// For a socket, these are its events. Otherwise it is the number of bytes.
    events: u32,
}

/// `SOCK_NOTIFY_REGISTRATION`
#[repr(C)]
struct Registration {
    socket: RawSocket,
    key: usize,
    events: u16,
    operation: u8,
    trigger: u8,
    result: u32,
}

/// `WSAPOLLFD`
#[repr(C)]
struct PollFd {
    socket: RawSocket,
    events: i16,
    found: i16,
}

// `raw-dylib` needs no import library, and that of older tools does not have the first function.
#[link(name = "ws2_32", kind = "raw-dylib")]
unsafe extern "system" {
    fn ProcessSocketNotifications(
        port: RawHandle,
        registration_count: u32,
        registrations: *mut Registration,
        timeout: u32,
        event_count: u32,
        events: *mut RawEvent,
        found: *mut u32,
    ) -> u32;
    fn WSAPoll(sockets: *mut PollFd, count: u32, timeout: i32) -> i32;
}

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CreateIoCompletionPort(
        file: RawHandle,
        port: RawHandle,
        key: usize,
        threads: u32,
    ) -> RawHandle;
    fn GetQueuedCompletionStatusEx(
        port: RawHandle,
        events: *mut RawEvent,
        count: u32,
        found: *mut u32,
        timeout: u32,
        is_alertable: i32,
    ) -> i32;
    fn PostQueuedCompletionStatus(
        port: RawHandle,
        bytes: u32,
        key: usize,
        overlapped: *mut c_void,
    ) -> i32;
}

pub fn raw(source: &impl AsSource) -> RawSource {
    source.as_socket().as_raw_socket()
}

#[derive(Debug)]
pub struct Selector {
    /// An I/O completion port. The system puts the events of the sockets into its queue.
    port: OwnedHandle,
}

impl Selector {
    pub fn new() -> io::Result<Self> {
        // SAFETY: Without a file, the call only creates a port.
        let port = unsafe { CreateIoCompletionPort(INVALID_HANDLE_VALUE, ptr::null_mut(), 0, 1) };
        if port.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: The call returned a new handle, which nothing else owns.
        let port = unsafe { OwnedHandle::from_raw_handle(port) };
        Ok(Self { port })
    }

    pub fn add(&self, socket: RawSocket, token: usize) -> io::Result<()> {
        self.register(Registration {
            socket,
            key: token,
            events: (EVENT_IN | EVENT_OUT | EVENT_HANGUP) as u16,
            operation: OP_ENABLE,
            trigger: TRIGGER_PERSISTENT | TRIGGER_EDGE,
            result: 0,
        })?;
        // The system reports only what changes from now on.
        match ready_events(socket)? {
            0 => Ok(()),
            events => self.post(events, token),
        }
    }

    pub fn remove(&self, socket: RawSocket) -> io::Result<()> {
        self.register(Registration {
            socket,
            key: 0,
            events: 0,
            operation: OP_REMOVE,
            trigger: 0,
            result: 0,
        })
    }

    fn register(&self, mut registration: Registration) -> io::Result<()> {
        let port = self.port.as_raw_handle();
        let registration_pointer = &raw mut registration;
        let (events, found) = (ptr::null_mut(), ptr::null_mut());
        // SAFETY: The system reads and writes one registration, which is valid for the call. It has no room
        // for events, so it writes none.
        let result = unsafe {
            ProcessSocketNotifications(port, 1, registration_pointer, 0, 0, events, found)
        };
        // The first error concerns the whole call, and the second one only the socket.
        let error = if result == 0 {
            registration.result
        } else {
            result
        };
        match error {
            0 => Ok(()),
            error => Err(io::Error::from_raw_os_error(error as i32)),
        }
    }

    /// Fills the start of `events`, and returns how many there are.
    pub fn wait(&self, events: &mut [RawEvent], timeout: Option<Duration>) -> io::Result<usize> {
        let timeout = to_milliseconds(timeout);
        let count = u32::try_from(events.len()).unwrap_or(u32::MAX);
        let port = self.port.as_raw_handle();
        let pointer = events.as_mut_ptr();
        let mut found = 0;
        // SAFETY: The system writes at most `count` events, and `events` has room for them.
        let is_done =
            unsafe { GetQueuedCompletionStatusEx(port, pointer, count, &mut found, timeout, 0) };
        if is_done != 0 {
            return Ok(found as usize);
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(WAIT_TIMEOUT) {
            return Ok(0);
        }
        Err(error)
    }

    pub fn notify(&self) -> io::Result<()> {
        self.post(0, NOTIFY)
    }

    fn post(&self, events: u32, token: usize) -> io::Result<()> {
        let port = self.port.as_raw_handle();
        // SAFETY: The system only copies the values, and nobody uses the pointer.
        let is_done = unsafe { PostQueuedCompletionStatus(port, events, token, ptr::null_mut()) };
        if is_done == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

/// It rounds up, so that the end of a wait does not repeat without a pause. The system can still end a wait up to
/// one tick of its clock early. A time that is too long for it ends early too, because `INFINITE` would never end.
fn to_milliseconds(timeout: Option<Duration>) -> u32 {
    timeout.map_or(INFINITE, |timeout| {
        let time = timeout.as_nanos().div_ceil(1_000_000);
        u32::try_from(time).unwrap_or(INFINITE).min(INFINITE - 1)
    })
}

/// Returns the events that a socket has already.
fn ready_events(socket: RawSocket) -> io::Result<u32> {
    let mut poll = PollFd {
        socket,
        events: POLLRDNORM | POLLWRNORM,
        found: 0,
    };
    // SAFETY: The system reads and writes one entry, which is valid for the call.
    if unsafe { WSAPoll(&mut poll, 1, 0) } == -1 {
        return Err(io::Error::last_os_error());
    }
    // The other flags are the end of the connection and an error.
    Ok(match poll.found {
        0 => 0,
        POLLRDNORM => EVENT_IN,
        POLLWRNORM => EVENT_OUT,
        _ => EVENT_IN | EVENT_OUT,
    })
}

impl RawEvent {
    pub const EMPTY: Self = Self {
        key: 0,
        overlapped: 0,
        internal: 0,
        events: 0,
    };

    pub fn event(&self) -> Event {
        Event {
            token: self.key,
            is_readable: self.events & READABLE != 0,
            is_writable: self.events & WRITABLE != 0,
            // The system reports new data only after a read has found none.
            has_more_after_short_read: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_ends_the_wait_for_reading_and_for_writing() {
        let ready = |events| {
            let raw = RawEvent {
                events,
                ..RawEvent::EMPTY
            };
            let event = raw.event();
            (event.is_readable, event.is_writable)
        };
        assert_eq!(ready(EVENT_IN), (true, false));
        assert_eq!(ready(EVENT_OUT), (false, true));
        assert_eq!(ready(EVENT_HANGUP), (true, true));
        assert_eq!(ready(EVENT_ERR), (true, true));
    }

    #[test]
    fn a_long_time_still_ends() {
        assert_eq!(to_milliseconds(None), INFINITE);
        assert_eq!(to_milliseconds(Some(Duration::MAX)), INFINITE - 1);
        let same_number = Duration::from_millis(INFINITE.into());
        assert_eq!(to_milliseconds(Some(same_number)), INFINITE - 1);
        assert_eq!(to_milliseconds(Some(Duration::from_micros(1001))), 2);
        assert_eq!(to_milliseconds(Some(Duration::ZERO)), 0);
    }
}
