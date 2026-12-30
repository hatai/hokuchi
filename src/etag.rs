use crate::{Conditions, Context, Method, Next, Response, Result, Status};

/// A middleware that adds an `ETag` to responses, and answers 304 when the client has the content
/// already.
///
/// The tag is a hash of the body, so the handler still runs and only the transfer is saved. A
/// response keeps the `ETag` that it has. Only a response to `GET` or `HEAD` with the status 200 gets
/// a new one. [`Conditions`] describes the answers with 304 and 412. `If-Match` is not checked against a
/// response without a tag.
///
/// The hash is fast, but not safe against an author who builds two bodies with the same tag on purpose.
/// Clients could then keep the old one. Set an `ETag` of your own if that matters.
///
/// Add this before any middleware that changes the body, because the tag must fit the final body.
///
/// ```
/// use hokuchi::{App, Method, Request, etag};
///
/// let mut app = App::new();
/// app.middleware("*", etag);
/// app.get("/", async |c| c.text("Hello"));
///
/// # let run = std::pin::pin!(async {
/// let response = app.request(Request::new(Method::Get, "/")?).await;
/// assert_eq!(response.headers.get("etag"), Some(&br#""5-6051a5adb1ca71b3""#[..]));
/// # Ok::<(), hokuchi::InvalidTarget>(()) });
/// # let mut context = std::task::Context::from_waker(std::task::Waker::noop());
/// # assert_eq!(run.poll(&mut context), std::task::Poll::Ready(Ok(())));
/// ```
pub async fn etag<S, V>(context: Context<S, V>, next: Next<S, V>) -> Result
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    let method = context.request().method;
    let mut conditions = Conditions::of(context.request());
    let mut response = next.run(context).await;
    if needs_tag(method, &response) {
        let tag = tag_of(&response.body);
        let name = b"etag".iter().copied();
        response.headers.push(name, tag.as_bytes());
    }
    if response.headers.get("etag").is_none() {
        // The tag is unknown, which does not mean that it is a wrong one.
        conditions.if_match = None;
    }
    Ok(conditions.apply(response))
}

fn needs_tag(method: Method, response: &Response) -> bool {
    // A handler for `HEAD` can leave the body out. A tag of the empty body would then be wrong.
    let has_content = match method {
        Method::Get => true,
        Method::Head => !response.body.is_empty(),
        _ => false,
    };
    // The tag of a streamed body would need the whole body in memory.
    let is_whole = response.stream.is_none();
    has_content
        && is_whole
        && response.status == Status::OK
        && response.headers.get("etag").is_none()
}

/// Returns a strong tag from the length and the hash of a body.
fn tag_of(body: &[u8]) -> String {
    format!("\"{:x}-{:016x}\"", body.len(), hash(body))
}

/// MurmurHash64A by Austin Appleby, with the seed 0. It is fast, but anyone can find two texts with the
/// same hash.
fn hash(bytes: &[u8]) -> u64 {
    const FACTOR: u64 = 0xc6a4_a793_5bd1_e995;
    let (words, rest) = bytes.as_chunks::<8>();
    let mut hash = (bytes.len() as u64).wrapping_mul(FACTOR);
    for word in words {
        let mut word = u64::from_le_bytes(*word).wrapping_mul(FACTOR);
        word ^= word >> 47;
        hash = (hash ^ word.wrapping_mul(FACTOR)).wrapping_mul(FACTOR);
    }
    if !rest.is_empty() {
        let mut word = [0; 8];
        word[..rest.len()].copy_from_slice(rest);
        hash = (hash ^ u64::from_le_bytes(word)).wrapping_mul(FACTOR);
    }
    hash ^= hash >> 47;
    hash = hash.wrapping_mul(FACTOR);
    hash ^ (hash >> 47)
}
