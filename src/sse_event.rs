use crate::{BodyStream, BodyWriter, Context, Response, Result};
use std::{error::Error, fmt};

/// The space for the names of the fields and the ends of the lines. It fits most events, so they allocate once.
const EXTRA_BYTES: usize = 64;

/// An event for a page that listens with
/// [`EventSource`](https://developer.mozilla.org/docs/Web/API/EventSource), which is called a server-sent event.
///
/// [`BodyWriter::write_event`] sends it in a response of [`Context::stream_events`].
///
/// ```
/// use hokuchi::SseEvent;
///
/// let event = SseEvent { id: Some("7".into()), ..SseEvent::new("two\nlines") };
/// assert_eq!(event.to_text()?, "id: 7\ndata: two\ndata: lines\n\n");
/// # Ok::<(), hokuchi::InvalidSseEvent>(())
/// ```
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SseEvent {
    /// The text that the page gets. It can have several lines. The page gets each `\r\n` and `\r` as `\n`.
    pub data: String,
    /// The name that the page listens to. It is `message` without this, and when it is empty.
    pub event: Option<String>,
    /// The browser sends the last ID in the header `last-event-id` when it connects again.
    pub id: Option<String>,
    /// How many milliseconds the browser waits before it connects again.
    pub retry: Option<u64>,
}

impl SseEvent {
    /// Creates an event with only this data.
    pub fn new(data: impl Into<String>) -> Self {
        Self {
            data: data.into(),
            ..Self::default()
        }
    }

    /// Returns the lines of the event. No value can add a field or another event.
    pub fn to_text(&self) -> std::result::Result<String, InvalidSseEvent> {
        let [event, id] = [&self.event, &self.id].map(|value| value.as_deref().unwrap_or_default());
        if event.contains(['\r', '\n']) {
            return Err(InvalidSseEvent::Event);
        }
        // A browser ignores an ID with a NUL.
        if id.contains(['\r', '\n', '\0']) {
            return Err(InvalidSseEvent::Id);
        }

        let mut text = String::with_capacity(EXTRA_BYTES.saturating_add(self.data.len()));
        let mut push = |name, value: &str| {
            text.push_str(name);
            text.push_str(value);
            text.push('\n');
        };
        if self.event.is_some() {
            push("event: ", event);
        }
        if self.id.is_some() {
            push("id: ", id);
        }
        if let Some(retry) = self.retry {
            push("retry: ", &retry.to_string());
        }
        let mut rest = self.data.as_str();
        while let Some(end) = rest.find(['\r', '\n']) {
            push("data: ", &rest[..end]);
            let next = &rest[end..];
            rest = next.strip_prefix("\r\n").unwrap_or(&next[1..]);
        }
        push("data: ", rest);
        text.push('\n');
        Ok(text)
    }
}

impl<S, V: Default> Context<S, V> {
    /// Creates a response whose body is a stream of server-sent events, which the producer writes over time.
    ///
    /// It works like [`stream`](Self::stream), and has the `content-type` `text/event-stream` and the
    /// `cache-control` `no-cache`. While the producer waits, the server sends a comment after each
    /// [`comment_time`](crate::ServerOptions::comment_time), so that a proxy does not close the connection.
    /// A page does not see the comments.
    ///
    /// ```
    /// use hokuchi::{App, SseEvent};
    ///
    /// let mut app = App::new();
    /// app.get("/events", async |c| {
    ///     let first = c.last_event_id().and_then(|id| id.parse().ok()).map_or(1, |id: u64| id.saturating_add(1));
    ///     c.stream_events(async move |mut out| {
    ///         for number in first..=3 {
    ///             let event = SseEvent { id: Some(number.to_string()), ..SseEvent::new("Hello") };
    ///             out.write_event(&event).await?;
    ///         }
    ///         Ok(())
    ///     })
    /// });
    /// ```
    pub fn stream_events<F>(&self, producer: impl FnOnce(BodyWriter) -> F) -> Result
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        let mut response = Response::new(self.status);
        response
            .headers
            .append("content-type", "text/event-stream")?;
        response.headers.append("cache-control", "no-cache")?;
        response.stream = Some(BodyStream::with_log(
            Some(self.log_handle()),
            true,
            producer,
        ));
        Ok(response)
    }

    /// Returns the ID of the last event that the browser got before it lost the connection, from the header
    /// `last-event-id`.
    ///
    /// It is `None` for the first connection of a page. A client can send any ID, also one that no event had.
    pub fn last_event_id(&self) -> Option<&str> {
        let id = str::from_utf8(self.request().headers.get("last-event-id")?).ok()?;
        (!id.is_empty()).then_some(id)
    }
}

impl BodyWriter {
    /// Sends an event, and waits as [`write`](Self::write) does. An invalid event sends nothing.
    ///
    /// The producer of [`Context::stream_events`] uses it.
    pub async fn write_event(&mut self, event: &SseEvent) -> Result<()> {
        self.write(event.to_text()?).await
    }
}

/// The error for an event that a browser would read differently.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvalidSseEvent {
    /// The name has a line break.
    Event,
    /// The ID has a line break or a NUL.
    Id,
}

impl fmt::Display for InvalidSseEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Event => "invalid event name",
            Self::Id => "invalid event ID",
        })
    }
}

impl Error for InvalidSseEvent {}
