//! See `man 2 kqueue`.

use super::{Event, check};
use std::{
    ffi::{c_int, c_long},
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    ptr,
    time::Duration,
};

pub type RawSource = RawFd;

const EVFILT_READ: i16 = -1;
const EVFILT_WRITE: i16 = -2;
const EVFILT_USER: i16 = -10;
const EV_ADD: u16 = 0x1;
const EV_DELETE: u16 = 0x2;
const EV_CLEAR: u16 = 0x20;
const NOTE_TRIGGER: u32 = 0x0100_0000;

/// `struct kevent`. The field `udata` is a pointer in C, but the kernel only copies it.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawEvent {
    ident: usize,
    filter: i16,
    flags: u16,
    fflags: u32,
    data: isize,
    udata: usize,
}

/// `struct timespec`
#[repr(C)]
struct Timespec {
    seconds: c_long,
    nanoseconds: c_long,
}

unsafe extern "C" {
    safe fn kqueue() -> c_int;
    fn kevent(
        kqueue: c_int,
        changes: *const RawEvent,
        change_count: c_int,
        events: *mut RawEvent,
        event_count: c_int,
        timeout: *const Timespec,
    ) -> c_int;
}

#[derive(Debug)]
pub struct Selector {
    kqueue: OwnedFd,
}

impl Selector {
    pub fn new() -> io::Result<Self> {
        let kqueue = check(kqueue())?;
        // SAFETY: The call returned a new descriptor, which nothing else owns.
        let kqueue = unsafe { OwnedFd::from_raw_fd(kqueue) };
        let selector = Self { kqueue };
        selector.change(RawEvent {
            filter: EVFILT_USER,
            flags: EV_ADD | EV_CLEAR,
            ..RawEvent::EMPTY
        })?;
        Ok(selector)
    }

    pub fn add(&self, fd: RawFd, token: usize) -> io::Result<()> {
        // Reading and writing are separate sources for the kernel.
        self.change(source(fd, EVFILT_READ, EV_ADD | EV_CLEAR, token))?;
        let added = self.change(source(fd, EVFILT_WRITE, EV_ADD | EV_CLEAR, token));
        if added.is_err() {
            // A failure must not leave half of the source behind. The first error counts.
            let _ = self.change(source(fd, EVFILT_READ, EV_DELETE, 0));
        }
        added
    }

    pub fn remove(&self, fd: RawFd) -> io::Result<()> {
        let reading = self.change(source(fd, EVFILT_READ, EV_DELETE, 0));
        let writing = self.change(source(fd, EVFILT_WRITE, EV_DELETE, 0));
        reading.or(writing)
    }

    /// Fills the start of `events`, and returns how many there are.
    pub fn wait(&self, events: &mut [RawEvent], timeout: Option<Duration>) -> io::Result<usize> {
        let timeout = timeout.map(|timeout| Timespec {
            // The kernel refuses more than 100 million seconds.
            seconds: timeout.as_secs().min(100_000_000) as c_long,
            nanoseconds: timeout.subsec_nanos().into(),
        });
        let timeout = timeout.as_ref().map_or(ptr::null(), ptr::from_ref);
        let count = c_int::try_from(events.len()).unwrap_or(c_int::MAX);
        let kqueue = self.kqueue.as_raw_fd();
        // SAFETY: There are no changes. The kernel writes at most `count` events, and `events` has
        // room for them. `timeout` is null or points to a value that lives until the end.
        let found =
            check(unsafe { kevent(kqueue, ptr::null(), 0, events.as_mut_ptr(), count, timeout) })?;
        Ok(found as usize)
    }

    /// Its event is neither readable nor writable, so [`Events::iter`](super::Events::iter) leaves it out.
    pub fn notify(&self) -> io::Result<()> {
        self.change(RawEvent {
            filter: EVFILT_USER,
            fflags: NOTE_TRIGGER,
            ..RawEvent::EMPTY
        })
    }

    fn change(&self, change: RawEvent) -> io::Result<()> {
        let kqueue = self.kqueue.as_raw_fd();
        // SAFETY: The kernel reads one change, which is valid for the call. It has no room for events,
        // so it writes none.
        check(unsafe { kevent(kqueue, &change, 1, ptr::null_mut(), 0, ptr::null()) })?;
        Ok(())
    }
}

fn source(fd: RawFd, filter: i16, flags: u16, token: usize) -> RawEvent {
    RawEvent {
        ident: fd as usize,
        filter,
        flags,
        udata: token,
        ..RawEvent::EMPTY
    }
}

impl RawEvent {
    pub const EMPTY: Self = Self {
        ident: 0,
        filter: 0,
        flags: 0,
        fflags: 0,
        data: 0,
        udata: 0,
    };

    pub fn event(&self) -> Event {
        Event {
            token: self.udata,
            is_readable: self.filter == EVFILT_READ,
            is_writable: self.filter == EVFILT_WRITE,
            // An urgent byte can split the data, so reads here always continue until `WouldBlock`.
            has_more_after_short_read: true,
        }
    }
}
