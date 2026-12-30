use super::{InvalidJson, JsonReader, read::FromJson, read::from_json, write::indent};
use crate::{Context, Next, Response, Result};

/// The largest text with indentation, 64 MiB. Deep nesting makes a text much longer.
const MAX_BYTES: usize = 67_108_864;

/// Middleware that indents JSON responses if the query of the request has the name `pretty`.
///
/// It works for the content type `application/json` and for types that end with `+json`. A body that
/// is not valid JSON stays as it is, and so do a part of a body with `content-range`, a streamed
/// body, and a body that would become much longer. The limit is 32 times its length plus 64 KiB, and at most 64 MiB.
///
/// ```
/// use hokuchi::{App, pretty_json};
///
/// let mut app = App::new();
/// app.middleware("*", pretty_json)
///     .get("/scores", async |c| c.json(&vec![3, 5])); // `/scores?pretty` has line breaks
/// ```
pub async fn pretty_json<S, V>(context: Context<S, V>, next: Next<S, V>) -> Result
where
    S: Send + Sync + 'static,
    V: Default + Send + 'static,
{
    let is_asked = context.request().query("pretty").is_some();
    let mut response = next.run(context).await;
    if is_asked
        && is_json(&response)
        && response.stream.is_none()
        && response.headers.get("content-range").is_none()
        && let Some(body) = indent_body(&response.body)
    {
        response.body = body.into_bytes();
        // They describe the old body. hokuchi computes the length again when it sends the response. An
        // `etag` can stay, because the same URL and body always give the same text.
        for name in ["content-length", "content-digest", "repr-digest"] {
            response.headers.remove(name);
        }
        // The parts of a file are those of the old text. A weak tag keeps a client from joining them with the new
        // one.
        if response.headers.get("accept-ranges").is_some() {
            response.headers.remove("accept-ranges");
            let tag = response.headers.get("etag").unwrap_or_default();
            if tag.starts_with(b"\"") {
                let tag = [b"W/", tag].concat();
                let header = response.headers.set("etag", tag);
                header.expect("no character that a header cannot have");
            }
        }
    }
    Ok(response)
}

fn is_json(response: &Response) -> bool {
    let content_type = response.headers.get("content-type").unwrap_or_default();
    let end = content_type.iter().position(|byte| *byte == b';');
    let media_type = content_type[..end.unwrap_or(content_type.len())].trim_ascii();
    let suffix = media_type.last_chunk().unwrap_or(&[0; 5]);
    media_type.eq_ignore_ascii_case(b"application/json") || suffix.eq_ignore_ascii_case(b"+json")
}

fn indent_body(body: &[u8]) -> Option<String> {
    from_json::<AnyValue>(body).ok()?;
    let limit = (body.len() * 32 + 65_536).min(MAX_BYTES);
    indent(str::from_utf8(body).ok()?, limit)
}

/// Checks a value without keeping it.
struct AnyValue;

impl FromJson for AnyValue {
    fn read_json(reader: &mut JsonReader<'_>) -> std::result::Result<Self, InvalidJson> {
        reader.skip().map(|()| Self)
    }
}
