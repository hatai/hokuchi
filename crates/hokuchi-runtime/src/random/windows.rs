//! See `BCryptGenRandom` in the documentation of Microsoft.

use super::check_status;
use std::{ffi::c_void, io, ptr};

const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x2;

#[link(name = "bcrypt", kind = "raw-dylib")]
unsafe extern "system" {
    fn BCryptGenRandom(algorithm: *mut c_void, buffer: *mut u8, len: u32, flags: u32) -> i32;
}

/// Fills the whole buffer, or returns an error.
pub fn fill(bytes: &mut [u8]) -> io::Result<()> {
    let len = u32::try_from(bytes.len()).map_err(io::Error::other)?;
    // SAFETY: With this flag, the algorithm must be null. The system writes `len` bytes to the buffer, which has
    // this length and which this function borrows until the end of the call.
    let status = unsafe {
        BCryptGenRandom(
            ptr::null_mut(),
            bytes.as_mut_ptr(),
            len,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    check_status(status)
}
