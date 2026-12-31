//! See `man 7 epoll` and `man 2 eventfd`.

use super::{Event, NOTIFY, check};
use std::{
    ffi::{c_int, c_uint},
    fs::File,
    io::{self, Write},
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    ptr,
    time::Duration,
};

pub type RawSource = RawFd;

const EPOLL_CLOEXEC: c_int = 0o2000000;
const EPOLL_CTL_ADD: c_int = 1;
const EPOLL_CTL_DEL: c_int = 2;
const EPOLLIN: u32 = 0x1;
const EPOLLPRI: u32 = 0x2;
const EPOLLOUT: u32 = 0x4;
const EPOLLERR: u32 = 0x8;
const EPOLLHUP: u32 = 0x10;
const EPOLLRDHUP: u32 = 0x2000;
const EPOLLET: u32 = 1 << 31;
/// The events of a source, once each time that they begin (`EPOLLET`).
const SOURCE: u32 = EPOLLIN | EPOLLPRI | EPOLLOUT | EPOLLRDHUP | EPOLLET;
/// An eventfd is always ready to write, so only reading is of interest.
const NOTIFIER: u32 = EPOLLIN | EPOLLET;
/// An urgent byte (`EPOLLPRI`) can come with data. The kernel always reports errors and closed
/// connections, and then reading and writing make progress.
const READABLE: u32 = EPOLLIN | EPOLLPRI | EPOLLRDHUP | EPOLLERR | EPOLLHUP;
const WRITABLE: u32 = EPOLLOUT | EPOLLERR | EPOLLHUP;
/// A read stops at an urgent byte (`EPOLLPRI`), and before the end or an error.
const MORE_AFTER_SHORT_READ: u32 = EPOLLPRI | EPOLLRDHUP | EPOLLERR | EPOLLHUP;
const EFD_CLOEXEC: c_int = 0o2000000;
const EFD_NONBLOCK: c_int = 0o4000;

/// The kernel refuses a list whose size in bytes is more than `c_int::MAX`.
const MAX_EVENTS: usize = 100_000_000;

/// `struct epoll_event`. Only x86-64 packs it.
#[repr(C)]
#[cfg_attr(target_arch = "x86_64", repr(packed))]
#[derive(Clone, Copy)]
pub struct RawEvent {
    events: u32,
    data: u64,
}

unsafe extern "C" {
    safe fn epoll_create1(flags: c_int) -> c_int;
    fn epoll_ctl(epoll: c_int, operation: c_int, fd: c_int, event: *mut RawEvent) -> c_int;
    fn epoll_wait(epoll: c_int, events: *mut RawEvent, count: c_int, timeout: c_int) -> c_int;
    safe fn eventfd(value: c_uint, flags: c_int) -> c_int;
}

#[derive(Debug)]
pub struct Selector {
    epoll: OwnedFd,
    /// Each write to this eventfd is an event.
    notifier: File,
}

impl Selector {
    pub fn new() -> io::Result<Self> {
        let epoll = check(epoll_create1(EPOLL_CLOEXEC))?;
        // SAFETY: The call returned a new descriptor, which nothing else owns.
        let epoll = unsafe { OwnedFd::from_raw_fd(epoll) };
        let notifier = check(eventfd(0, EFD_CLOEXEC | EFD_NONBLOCK))?;
        // SAFETY: The call returned a new descriptor, which nothing else owns.
        let notifier = unsafe { File::from_raw_fd(notifier) };
        let selector = Self { epoll, notifier };
        selector.add_for(NOTIFIER, selector.notifier.as_raw_fd(), NOTIFY)?;
        Ok(selector)
    }

    pub fn add(&self, fd: RawFd, token: usize) -> io::Result<()> {
        self.add_for(SOURCE, fd, token)
    }

    fn add_for(&self, events: u32, fd: RawFd, token: usize) -> io::Result<()> {
        let mut event = RawEvent {
            events,
            data: token as u64,
        };
        // SAFETY: `event` is valid for the call, and the kernel copies it.
        check(unsafe { epoll_ctl(self.epoll.as_raw_fd(), EPOLL_CTL_ADD, fd, &mut event) })?;
        Ok(())
    }

    pub fn remove(&self, fd: RawFd) -> io::Result<()> {
        let epoll = self.epoll.as_raw_fd();
        // SAFETY: Linux ignores the event of this operation since version 2.6.9, so it can be null.
        check(unsafe { epoll_ctl(epoll, EPOLL_CTL_DEL, fd, ptr::null_mut()) })?;
        Ok(())
    }

    /// Fills the start of `events`, and returns how many there are.
    pub fn wait(&self, events: &mut [RawEvent], timeout: Option<Duration>) -> io::Result<usize> {
        // It rounds up, so that the wait does not end before the time and repeats without a pause.
        let timeout = timeout.map_or(-1, |timeout| {
            c_int::try_from(timeout.as_nanos().div_ceil(1_000_000)).unwrap_or(c_int::MAX)
        });
        let count = events.len().min(MAX_EVENTS) as c_int;
        let epoll = self.epoll.as_raw_fd();
        // SAFETY: The kernel writes at most `count` events, and `events` has room for them.
        let found = check(unsafe { epoll_wait(epoll, events.as_mut_ptr(), count, timeout) })?;
        Ok(found as usize)
    }

    pub fn notify(&self) -> io::Result<()> {
        (&self.notifier).write_all(&1u64.to_ne_bytes())
    }
}

impl RawEvent {
    pub const EMPTY: Self = Self { events: 0, data: 0 };

    pub fn event(&self) -> Event {
        Event {
            token: self.data as usize,
            is_readable: self.events & READABLE != 0,
            is_writable: self.events & WRITABLE != 0,
            has_more_after_short_read: self.events & MORE_AFTER_SHORT_READ != 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_ends_the_wait_for_reading_and_for_writing() {
        let ready = |events| {
            let event = RawEvent { events, data: 0 }.event();
            (
                event.is_readable,
                event.is_writable,
                event.has_more_after_short_read,
            )
        };
        assert_eq!(ready(EPOLLIN), (true, false, false));
        assert_eq!(ready(EPOLLPRI), (true, false, true));
        assert_eq!(ready(EPOLLRDHUP), (true, false, true));
        assert_eq!(ready(EPOLLOUT), (false, true, false));
        assert_eq!(ready(EPOLLERR), (true, true, true));
        assert_eq!(ready(EPOLLHUP), (true, true, true));
    }
}
