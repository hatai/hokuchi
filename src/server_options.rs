use crate::Limits;
use std::time::Duration;

/// A time of about 95 years. A longer one could be more than the clock of the system can count.
const MAX_TIME: Duration = Duration::from_secs(3_000_000_000);
const MIN_COMMENT_TIME: Duration = Duration::from_millis(1);

/// The settings of a [`Server`](crate::Server).
///
/// `Duration::MAX` turns a time limit off.
///
/// ```
/// use hokuchi::{App, Limits, Server, ServerOptions};
/// use std::time::Duration;
///
/// let mut limits = Limits::default();
/// limits.body = 50 * 1024 * 1024;
/// let server = Server::bind(App::new(), "127.0.0.1:0")?.with_options(ServerOptions {
///     limits,
///     idle_time: Duration::from_secs(10),
///     ..ServerOptions::default()
/// });
/// # Ok::<(), std::io::Error>(())
/// ```
#[derive(Clone, Copy, Debug)]
pub struct ServerOptions {
    /// The size of the largest request.
    pub limits: Limits,
    /// How many connections can be open at the same time, on all threads together. At this number, the
    /// server accepts the next one only when another one ends, and new clients wait until then. 0 counts as
    /// 1. The default is 10,000.
    ///
    /// Each connection needs a file descriptor. If the process may open fewer files, that limit counts.
    pub max_connections: usize,
    /// How long the server waits for the first byte of the next request. The default is 60 seconds.
    pub idle_time: Duration,
    /// How long a client has for the headers of a request, from their first byte to their last one. The
    /// default is 30 seconds.
    pub header_time: Duration,
    /// How long the server waits for the next part of a body. The default is 30 seconds.
    pub body_time: Duration,
    /// How much time each byte of a body or an answer gives a client. The default is 1 millisecond, so a
    /// client that sends or takes less than 1000 bytes per second for a long time is too slow, although it
    /// never stops.
    pub byte_time: Duration,
    /// How long a client has for an answer, before the bytes that it takes give it more time. The default
    /// is 60 seconds. A time above `max_write_time` raises that one too.
    pub write_time: Duration,
    /// The most time that a client can have left for an answer. The default is 10 minutes.
    ///
    /// The systems of both sides hold data back, so the server sees nothing for a while and then a large
    /// part at once, although the client reads all the time. The default is enough for parts of 600 kB. It
    /// is also the longest time that a client that stops reading can keep its connection, because the
    /// server cannot tell the two apart.
    pub max_write_time: Duration,
    /// How long a closing connection waits for the client to close too. The default is 2 seconds.
    pub close_time: Duration,
    /// How long a response of [`Context::stream_events`](crate::Context::stream_events) can be silent before
    /// the server sends a comment. Many proxies close a connection that is silent for a minute. The default is
    /// 15 seconds. The least is 1 millisecond.
    pub comment_time: Duration,
    /// How long a server that stops waits for the first request of a new client. The request can be on its
    /// way at that moment, and many clients do not send it again. The default is 1 second.
    pub first_request_time: Duration,
    /// How long a server that stops waits for the requests that it still answers. The default is 30
    /// seconds.
    pub stop_time: Duration,
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            max_connections: 10_000,
            idle_time: Duration::from_secs(60),
            header_time: Duration::from_secs(30),
            body_time: Duration::from_secs(30),
            byte_time: Duration::from_millis(1),
            write_time: Duration::from_secs(60),
            max_write_time: Duration::from_secs(600),
            close_time: Duration::from_secs(2),
            comment_time: Duration::from_secs(15),
            first_request_time: Duration::from_secs(1),
            stop_time: Duration::from_secs(30),
        }
    }
}

impl ServerOptions {
    /// Returns how much time a client gets for `count` bytes.
    pub(crate) fn time_for(&self, count: usize) -> Duration {
        let count = u32::try_from(count).unwrap_or(u32::MAX);
        self.byte_time.saturating_mul(count)
    }

    /// Corrects the settings that a server cannot follow.
    pub(crate) fn corrected(self) -> Self {
        let shorten = |time: Duration| time.min(MAX_TIME);
        Self {
            limits: self.limits,
            max_connections: self.max_connections.max(1),
            idle_time: shorten(self.idle_time),
            header_time: shorten(self.header_time),
            body_time: shorten(self.body_time),
            byte_time: shorten(self.byte_time),
            write_time: shorten(self.write_time),
            max_write_time: shorten(self.max_write_time.max(self.write_time)),
            close_time: shorten(self.close_time),
            // Without a pause, the server would write comments all the time.
            comment_time: shorten(self.comment_time.max(MIN_COMMENT_TIME)),
            first_request_time: shorten(self.first_request_time),
            stop_time: shorten(self.stop_time),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_a_pause_between_two_comments() {
        let corrected = |comment_time| {
            let options = ServerOptions {
                comment_time,
                ..ServerOptions::default()
            };
            options.corrected().comment_time
        };
        assert_eq!(corrected(Duration::ZERO), Duration::from_millis(1));
        assert_eq!(corrected(Duration::MAX), MAX_TIME);
    }
}
