use std::io;

#[cfg(not(windows))]
mod unix;
#[cfg(not(windows))]
use unix as sys;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as sys;

/// `getentropy` refuses to write more bytes at once.
const MAX_PIECE: usize = 256;

/// Returns `N` random bytes from the operating system, for secrets such as tokens, session IDs and keys.
///
/// Nobody can predict them, also not from the bytes of other calls. If the system has none, this returns its
/// error, and never weaker bytes. On Linux, a call can wait shortly after the start of the machine, until the
/// system has collected enough randomness.
///
/// ```
/// use hokuchi_runtime::random_bytes;
///
/// let key = random_bytes::<32>()?;
/// assert_ne!(key, random_bytes::<32>()?);
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn random_bytes<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    fill(&mut bytes, sys::fill)?;
    Ok(bytes)
}

/// Lets the source write each piece of the buffer, and stops at its first error.
fn fill(bytes: &mut [u8], source: impl FnMut(&mut [u8]) -> io::Result<()>) -> io::Result<()> {
    bytes.chunks_mut(MAX_PIECE).try_for_each(source)
}

/// Turns the result of `BCryptGenRandom` into an error. It is an `NTSTATUS`, which `io::Error::last_os_error` does
/// not know. Every negative one is an error. The tests check this on every system.
#[cfg(any(windows, test))]
fn check_status(status: i32) -> io::Result<()> {
    if status < 0 {
        return Err(io::Error::other(format!(
            "BCryptGenRandom failed with the status {status:#x}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_source_fills_every_piece_of_at_most_256_bytes() {
        for (len, expected) in [
            (0, vec![]),
            (1, vec![1]),
            (256, vec![256]),
            (257, vec![256, 1]),
            (1000, vec![256, 256, 256, 232]),
        ] {
            let mut bytes = vec![0; len];
            let mut pieces = Vec::new();
            fill(&mut bytes, |piece| {
                pieces.push(piece.len());
                piece.fill(1);
                Ok(())
            })
            .unwrap();
            assert_eq!(pieces, expected);
            assert_eq!(bytes, vec![1; len]);
        }
    }

    #[test]
    fn an_error_of_the_source_ends_the_call() {
        for failing in 1..=3 {
            let mut calls = 0;
            let result = fill(&mut [0; 600], |_| {
                calls += 1;
                if calls == failing {
                    return Err(io::ErrorKind::Unsupported.into());
                }
                Ok(())
            });
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Unsupported);
            assert_eq!(calls, failing);
        }
    }

    #[test]
    fn a_negative_status_is_an_error() {
        assert!(check_status(0).is_ok());
        let error = check_status(0xc000_0001_u32 as i32).unwrap_err();
        assert_eq!(
            error.to_string(),
            "BCryptGenRandom failed with the status 0xc0000001"
        );
    }

    // Windows has no such limit.
    #[cfg(not(windows))]
    #[test]
    fn the_system_refuses_a_piece_that_is_too_large() {
        assert!(sys::fill(&mut [0; MAX_PIECE + 1]).is_err());
    }
}
