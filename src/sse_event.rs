use crate::{BodyWriter, Result};
use std::{error::Error, fmt};

/// The space for the names of the fields and the ends of the lines. It fits most events, so they allocate once.
const EXTRA_BYTES: usize = 64;

/// An event for a page that listens with
/// [`EventSource`](https://developer.mozilla.org/docs/Web/API/EventSource), which is called a server-sent event.
///
/// [`BodyWriter::write_event`] sends it. The response needs the `content-type` `text/event-stream`.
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

impl BodyWriter {
    /// Sends an event, and waits as [`write`](Self::write) does. An invalid event sends nothing.
    ///
    /// ```
    /// use hokuchi::{App, SseEvent};
    ///
    /// let mut app = App::new();
    /// app.get("/events", async |c| {
    ///     let mut response = c.stream(async |mut out| {
    ///         out.write_event(&SseEvent::new("Hello")).await?;
    ///         out.write_event(&SseEvent { event: Some("end".into()), ..SseEvent::default() }).await
    ///     })?;
    ///     response.headers.set("content-type", "text/event-stream")?;
    ///     Ok(response)
    /// });
    /// ```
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
