//! See `man 3 getentropy`.

use crate::poller::check;
use std::{
    ffi::{c_int, c_void},
    io,
};

unsafe extern "C" {
    fn getentropy(buffer: *mut c_void, len: usize) -> c_int;
}

/// Fills the whole buffer, or returns an error. It can have at most 256 bytes.
pub fn fill(bytes: &mut [u8]) -> io::Result<()> {
    // SAFETY: The system writes at most `len` bytes to the buffer, which this function borrows until the end of
    // the call.
    check(unsafe { getentropy(bytes.as_mut_ptr().cast(), bytes.len()) })?;
    Ok(())
}
