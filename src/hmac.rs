//! HMAC with SHA-256, SHA-384 and SHA-512, as RFC 2104 defines it, and a comparison for secrets.

use crate::sha::{Sha256, Sha384, Sha512};
use std::hint::black_box;

macro_rules! hmac {
    ($name:ident, $hash:ident, $block:literal, $length:literal) => {
        impl $name {
            /// Starts a tag with this key. It accepts a key of any length, also an empty one.
            pub fn new(key: impl AsRef<[u8]>) -> Self {
                let key: [u8; $block] = key_block(key.as_ref(), |key| $hash::digest(key));
                let (mut inner, mut outer) = ($hash::new(), $hash::new());
                inner.update(xor(key, 0x36));
                outer.update(xor(key, 0x5c));
                Self { inner, outer }
            }

            /// Adds the next piece of the data. The size of the pieces does not change the tag.
            pub fn update(&mut self, data: impl AsRef<[u8]>) {
                self.inner.update(data);
            }

            /// Returns the tag of all pieces.
            pub fn finish(mut self) -> [u8; $length] {
                self.outer.update(self.inner.finish());
                self.outer.finish()
            }

            /// Returns whether this is the tag of all pieces. The comparison uses
            /// [`constant_time_eq`], so it also refuses a tag of another length.
            pub fn verify(self, tag: impl AsRef<[u8]>) -> bool {
                constant_time_eq(self.finish(), tag)
            }
        }
    };
}

/// HMAC with SHA-256. It signs data with a secret key, and its tag has 32 bytes.
///
/// Nobody has audited this code for security. The key must be random, secret, and at least as long as
/// the tag. Check a tag with [`verify`](Self::verify) and not with `==`.
///
/// To sign several messages with one key, clone a value that has no data yet. The clone starts after the
/// key, so it does not hash the key again.
///
/// ```
/// use hokuchi::HmacSha256;
///
/// let mut hmac = HmacSha256::new("only an example of a key");
/// hmac.update("user=42");
/// let tag = hmac.clone().finish();
/// assert!(hmac.clone().verify(tag));
///
/// hmac.update("0");
/// assert!(!hmac.verify(tag));
/// ```
#[derive(Clone)]
pub struct HmacSha256 {
    /// Both hashes have taken in the key already.
    inner: Sha256,
    outer: Sha256,
}

/// HMAC with SHA-384. Its tag has 48 bytes. The warnings of [`HmacSha256`] also hold here.
#[derive(Clone)]
pub struct HmacSha384 {
    inner: Sha384,
    outer: Sha384,
}

/// HMAC with SHA-512. Its tag has 64 bytes. The warnings of [`HmacSha256`] also hold here.
#[derive(Clone)]
pub struct HmacSha512 {
    inner: Sha512,
    outer: Sha512,
}

hmac!(HmacSha256, Sha256, 64, 32);
hmac!(HmacSha384, Sha384, 128, 48);
hmac!(HmacSha512, Sha512, 128, 64);

/// Fills the key with zeros up to a block of the hash. A longer key is hashed first.
fn key_block<const BLOCK: usize, const N: usize>(
    key: &[u8],
    digest: impl Fn(&[u8]) -> [u8; N],
) -> [u8; BLOCK] {
    let mut block = [0; BLOCK];
    if key.len() > BLOCK {
        block[..N].copy_from_slice(&digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    block
}

fn xor<const N: usize>(block: [u8; N], pad: u8) -> [u8; N] {
    block.map(|byte| byte ^ pad)
}

/// Returns whether two secrets are equal, in a time that does not show where they differ.
///
/// `==` can stop at the first difference. An attacker who measures the time can then guess a secret
/// byte by byte. This function always reads all bytes, unless the lengths differ. So the time can show
/// the length of a secret.
///
/// Rust does not promise that a compiler keeps the time constant. A test of hokuchi measures it.
/// Nobody has audited this code for security.
///
/// ```
/// use hokuchi::constant_time_eq;
///
/// assert!(constant_time_eq("secret", "secret"));
/// assert!(!constant_time_eq("secret", "secreT"));
/// ```
pub fn constant_time_eq(a: impl AsRef<[u8]>, b: impl AsRef<[u8]>) -> bool {
    let (a, b) = (a.as_ref(), b.as_ref());
    if a.len() != b.len() {
        return false;
    }
    let mut difference = 0;
    for (a, b) in a.iter().zip(b) {
        // Without `black_box`, the compiler could stop as soon as a bit is set, because it stays set.
        difference = black_box(difference | (a ^ b));
    }
    difference == 0
}
