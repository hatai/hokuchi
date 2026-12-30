use crate::{Context, Next, Result};
use std::hash::{BuildHasher, RandomState};

/// The header with the ID, both in the request and in the response.
pub(crate) const HEADER: &str = "x-request-id";
const MAX_LEN: usize = 255;

/// A middleware that gives each request an ID, to find the same request in several logs.
///
/// The header `x-request-id` has the ID, both in the request that the handler gets and in the response.
/// An ID from the client stays if it has at most 255 characters, and only ASCII letters, digits, `_`,
/// `-` and `=`. Any other one gets replaced with a random UUID.
///
/// An ID is not a secret, and a client can send the same one twice.
///
/// ```
/// use hokuchi::{App, request_id};
///
/// let mut app = App::new();
/// app.middleware("*", request_id);
/// app.get("/", async |c| {
///     let id = c.request().headers.get("x-request-id").unwrap_or_default();
///     c.text(String::from_utf8_lossy(id))
/// });
/// ```
pub async fn request_id<S, V>(mut context: Context<S, V>, next: Next<S, V>) -> Result
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    let id = match context.request().headers.get(HEADER) {
        Some(id) if is_valid(id) => id.to_vec(),
        _ => new_id().into_bytes(),
    };
    context.set_request_id(&id)?;
    let mut response = next.run(context).await;
    response.headers.set(HEADER, id)?;
    Ok(response)
}

fn is_valid(id: &[u8]) -> bool {
    let is_allowed = |byte: &u8| byte.is_ascii_alphanumeric() || b"_-=".contains(byte);
    (1..=MAX_LEN).contains(&id.len()) && id.iter().all(is_allowed)
}

/// Returns a UUID of version 4. Its random bits are the only ones that `std` has: the hashes of a
/// `HashMap` whose keys come from the operating system.
fn new_id() -> String {
    let random = RandomState::new();
    let (high, low) = (random.hash_one(0), random.hash_one(1));
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        high >> 32,
        high >> 16 & 0xffff,
        high & 0xfff,
        low >> 48 & 0x3fff | 0x8000,
        low & 0xffff_ffff_ffff
    )
}
