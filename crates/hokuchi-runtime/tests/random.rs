//! Tests `random_bytes`.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

use hokuchi_runtime::random_bytes;
use std::io;

/// Checks that each byte changes. A byte has the same value in all of 32 calls with a chance of 2^-248.
fn check_size<const N: usize>() -> io::Result<()> {
    let first = random_bytes::<N>()?;
    let mut has_changed = [false; N];
    for _ in 1..32 {
        let next = random_bytes::<N>()?;
        for (index, has_changed) in has_changed.iter_mut().enumerate() {
            *has_changed |= next[index] != first[index];
        }
    }
    assert_eq!(has_changed, [true; N]);
    Ok(())
}

#[test]
fn every_byte_is_random() -> io::Result<()> {
    check_size::<0>()?;
    check_size::<1>()?;
    // The system gives at most 256 bytes at once.
    check_size::<256>()?;
    check_size::<257>()?;
    check_size::<1000>()
}

#[test]
fn two_calls_differ() -> io::Result<()> {
    assert_ne!(random_bytes::<16>()?, random_bytes::<16>()?);
    Ok(())
}

#[test]
fn the_pieces_of_a_large_buffer_differ() -> io::Result<()> {
    let bytes = random_bytes::<512>()?;
    assert_ne!(bytes[..256], bytes[256..]);
    Ok(())
}
