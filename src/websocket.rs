use std::{error::Error, fmt, mem};

/// The most bytes in the payload of a ping, a pong or a close (RFC 6455, section 5.5).
const MAX_CONTROL: usize = 125;

/// Two bytes, a length of at most 8 bytes, and a mask of 4 bytes.
const MAX_HEAD: usize = 14;

/// Turns the bytes that a WebSocket client sends into messages, without I/O (RFC 6455).
///
/// It joins the fragments of a message, and refuses everything that the RFC forbids. It knows no extensions,
/// such as compression.
///
/// ```
/// use hokuchi::{WebSocketEvent, WebSocketMessage, WebSocketReader};
///
/// let mut reader = WebSocketReader::new(1024);
/// let mut input = &b"\x81\x82\x37\xfa\x21\x3d\x7f\x93"[..];
/// let event = reader.read(&mut input)?;
/// assert_eq!(event, Some(WebSocketEvent::Message(WebSocketMessage::Text("Hi".into()))));
/// assert!(input.is_empty());
/// assert_eq!(reader.read(&mut input)?, None);
/// # Ok::<(), hokuchi::InvalidWebSocket>(())
/// ```
#[derive(Debug)]
pub struct WebSocketReader {
    max_message: usize,
    state: State,
    /// The start of a frame, until it is complete.
    head: Vec<u8>,
    /// What the message is, if some of its fragments are still missing.
    kind: Option<Kind>,
    /// The message so far.
    message: Vec<u8>,
    /// How many bytes of the message are known to be UTF-8.
    checked: usize,
    /// The payload of a ping, a pong or a close, which can come between two fragments.
    control: Vec<u8>,
}

/// What [`WebSocketReader::read`] finds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WebSocketEvent {
    /// A whole message.
    Message(WebSocketMessage),
    /// The client wants a [`Pong`](Self::Pong) with the same bytes, at most 125.
    Ping(Vec<u8>),
    /// The answer to a ping. It can also come without one, and then needs no answer.
    Pong(Vec<u8>),
    /// The client sends nothing more, and waits for a `Close`. The reason can be missing.
    Close(Option<WebSocketClose>),
}

/// A message of a WebSocket.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WebSocketMessage {
    /// A text, which a page gets as a string.
    Text(String),
    /// Bytes, which a page gets as a `Blob` or an `ArrayBuffer`.
    Binary(Vec<u8>),
}

/// Why one side closes a WebSocket.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WebSocketClose {
    /// The [code](https://developer.mozilla.org/docs/Web/API/CloseEvent/code): 1000 after the work is done, or a
    /// number from 3000 to 4999 with a meaning of your own. RFC 6455 and IANA define others up to 1014.
    pub code: u16,
    /// A text for the program on the other side, of at most 123 bytes. It can be empty.
    pub reason: String,
}

#[derive(Debug)]
enum State {
    Head,
    Payload(Frame),
    /// The client has sent a close, so the bytes behind it have no meaning.
    Closed,
    Failed(InvalidWebSocket),
}

#[derive(Clone, Copy, Debug)]
struct Frame {
    /// It is `None` for a part of a message.
    control: Option<Control>,
    is_last: bool,
    /// The mask for the next byte comes first.
    mask: [u8; 4],
    /// How many bytes are still missing.
    missing: usize,
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Text,
    Binary,
}

#[derive(Clone, Copy, Debug)]
enum Control {
    Close,
    Ping,
    Pong,
}

impl WebSocketReader {
    /// Creates a reader for a new connection. It refuses a message of more than `max_message` bytes as soon as
    /// the client announces it, also if it comes in several frames.
    pub fn new(max_message: usize) -> Self {
        Self {
            max_message,
            state: State::Head,
            head: Vec::with_capacity(MAX_HEAD),
            kind: None,
            message: Vec::new(),
            checked: 0,
            control: Vec::new(),
        }
    }

    /// Reads up to the end of the next event, and removes these bytes from the input. It returns `None` if the
    /// event needs more bytes, and the input is then empty.
    ///
    /// Call it until it returns `None`. After a [`Close`](WebSocketEvent::Close), it ignores the rest. After an
    /// error, every call returns the error again. Send its [`close_code`](InvalidWebSocket::close_code), and
    /// close the connection.
    pub fn read(&mut self, input: &mut &[u8]) -> Result<Option<WebSocketEvent>, InvalidWebSocket> {
        let result = self.advance(input);
        if let Err(error) = result {
            self.state = State::Failed(error);
        }
        result
    }

    fn advance(&mut self, input: &mut &[u8]) -> Result<Option<WebSocketEvent>, InvalidWebSocket> {
        loop {
            match &mut self.state {
                State::Head => {
                    let Some(frame) = self.read_head(input)? else {
                        return Ok(None);
                    };
                    self.state = State::Payload(frame);
                }
                State::Payload(frame) => {
                    let payload = match frame.control {
                        Some(_) => &mut self.control,
                        None => &mut self.message,
                    };
                    let count = frame.missing.min(input.len());
                    unmask_into(payload, take(input, count), frame.mask);
                    frame.mask.rotate_left(count % 4);
                    frame.missing -= count;
                    let frame = *frame;
                    if frame.missing == 0 {
                        self.state = State::Head;
                        self.head.clear();
                        match frame.control {
                            Some(control) => return self.finish_control(control).map(Some),
                            None if frame.is_last => return self.finish_message().map(Some),
                            None => {}
                        }
                    }
                    self.check_text()?;
                    if frame.missing > 0 {
                        return Ok(None);
                    }
                }
                State::Closed => {
                    *input = &[];
                    return Ok(None);
                }
                State::Failed(error) => return Err(*error),
            }
        }
    }

    /// Returns the frame that starts, or `None` if its head is not complete yet.
    fn read_head(&mut self, input: &mut &[u8]) -> Result<Option<Frame>, InvalidWebSocket> {
        let Some([first, second]) = self.head_bytes(input, 0) else {
            return Ok(None);
        };
        let is_last = first & 0x80 != 0;
        // The three bits after the first one belong to extensions, so no opcode has them.
        let (control, kind) = match first & 0x7f {
            0x0 => (None, None),
            0x1 => (None, Some(Kind::Text)),
            0x2 => (None, Some(Kind::Binary)),
            0x8 => (Some(Control::Close), None),
            0x9 => (Some(Control::Ping), None),
            0xa => (Some(Control::Pong), None),
            _ => return Err(InvalidWebSocket::Protocol),
        };
        let short = second & 0x7f;
        let is_valid = match control {
            Some(_) => is_last && usize::from(short) <= MAX_CONTROL,
            // Only the first frame of a message says what it is.
            None => kind.is_some() != self.kind.is_some(),
        };
        // A client has to mask each frame, so that a page cannot send bytes that a proxy takes for HTTP.
        if !is_valid || second & 0x80 == 0 {
            return Err(InvalidWebSocket::Protocol);
        }

        let (length, end) = match short {
            126 => {
                let Some(bytes) = self.head_bytes(input, 2) else {
                    return Ok(None);
                };
                (u64::from(u16::from_be_bytes(bytes)), 4)
            }
            127 => {
                let Some(bytes) = self.head_bytes(input, 2) else {
                    return Ok(None);
                };
                (u64::from_be_bytes(bytes), 10)
            }
            length => (length.into(), 2),
        };
        // A length has to use as few bytes as possible, and its first bit is always 0.
        if end == 4 && length < 126 || end == 10 && !(0x1_0000..1 << 63).contains(&length) {
            return Err(InvalidWebSocket::Protocol);
        }
        if control.is_none() && length > (self.max_message - self.message.len()) as u64 {
            return Err(InvalidWebSocket::Size);
        }
        let Some(mask) = self.head_bytes(input, end) else {
            return Ok(None);
        };
        self.kind = kind.or(self.kind);
        Ok(Some(Frame {
            control,
            is_last,
            mask,
            missing: length as usize,
        }))
    }

    /// Returns `N` bytes of the head, or `None` if they are not here yet. The ones before them must be here.
    fn head_bytes<const N: usize>(&mut self, input: &mut &[u8], start: usize) -> Option<[u8; N]> {
        let missing = (start + N).saturating_sub(self.head.len());
        self.head
            .extend_from_slice(take(input, missing.min(input.len())));
        self.head.get(start..start + N)?.try_into().ok()
    }

    /// Refuses invalid UTF-8 before the message is complete. The end can have only the start of a character.
    fn check_text(&mut self) -> Result<(), InvalidWebSocket> {
        if let Some(Kind::Text) = self.kind {
            self.checked = match str::from_utf8(&self.message[self.checked..]) {
                Ok(_) => self.message.len(),
                Err(error) if error.error_len().is_none() => self.checked + error.valid_up_to(),
                Err(_) => return Err(InvalidWebSocket::Encoding),
            };
        }
        Ok(())
    }

    fn finish_message(&mut self) -> Result<WebSocketEvent, InvalidWebSocket> {
        let message = mem::take(&mut self.message);
        self.checked = 0;
        Ok(WebSocketEvent::Message(match self.kind.take() {
            Some(Kind::Text) => WebSocketMessage::Text(to_text(message)?),
            _ => WebSocketMessage::Binary(message),
        }))
    }

    fn finish_control(&mut self, control: Control) -> Result<WebSocketEvent, InvalidWebSocket> {
        let payload = mem::take(&mut self.control);
        Ok(match control {
            Control::Ping => WebSocketEvent::Ping(payload),
            Control::Pong => WebSocketEvent::Pong(payload),
            Control::Close => {
                self.state = State::Closed;
                WebSocketEvent::Close(match payload.split_first_chunk() {
                    None if payload.is_empty() => None,
                    Some((code, reason)) if is_close_code(u16::from_be_bytes(*code)) => {
                        Some(WebSocketClose {
                            code: u16::from_be_bytes(*code),
                            reason: to_text(reason.to_vec())?,
                        })
                    }
                    _ => return Err(InvalidWebSocket::Protocol),
                })
            }
        })
    }
}

impl WebSocketEvent {
    /// Returns the frame that sends this to a client.
    ///
    /// It is an error if a ping or a pong has more than 125 bytes, if a reason has more than 123 bytes, or if
    /// nobody can send the code.
    ///
    /// ```
    /// use hokuchi::{WebSocketClose, WebSocketEvent};
    ///
    /// let close = WebSocketClose { code: 1000, reason: "Bye".into() };
    /// let frame = WebSocketEvent::Close(Some(close)).to_frame()?;
    /// assert_eq!(frame, b"\x88\x05\x03\xe8Bye");
    /// # Ok::<(), hokuchi::InvalidWebSocket>(())
    /// ```
    pub fn to_frame(&self) -> Result<Vec<u8>, InvalidWebSocket> {
        match self {
            Self::Message(message) => Ok(message.to_frame()),
            Self::Ping(payload) => control_frame(0x89, payload),
            Self::Pong(payload) => control_frame(0x8a, payload),
            Self::Close(None) => control_frame(0x88, b""),
            Self::Close(Some(WebSocketClose { code, .. })) if !is_close_code(*code) => {
                Err(InvalidWebSocket::Protocol)
            }
            Self::Close(Some(WebSocketClose { code, reason })) => {
                control_frame(0x88, &[&code.to_be_bytes(), reason.as_bytes()].concat())
            }
        }
    }
}

impl WebSocketMessage {
    /// Returns the frame that sends this to a client. The same frame can go to many clients.
    pub fn to_frame(&self) -> Vec<u8> {
        match self {
            Self::Text(text) => frame(0x81, text.as_bytes()),
            Self::Binary(bytes) => frame(0x82, bytes),
        }
    }
}

fn control_frame(first: u8, payload: &[u8]) -> Result<Vec<u8>, InvalidWebSocket> {
    if payload.len() > MAX_CONTROL {
        return Err(InvalidWebSocket::Protocol);
    }
    Ok(frame(first, payload))
}

/// Returns a whole message or a control frame. The first byte is the opcode with the bit for the last frame. A server
/// does not mask its frames.
fn frame(first: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(MAX_HEAD + payload.len());
    frame.push(first);
    match payload.len() {
        length @ ..126 => frame.push(length as u8),
        length @ ..=0xffff => {
            frame.push(126);
            frame.extend_from_slice(&(length as u16).to_be_bytes());
        }
        length => {
            frame.push(127);
            frame.extend_from_slice(&(length as u64).to_be_bytes());
        }
    }
    frame.extend_from_slice(payload);
    frame
}

/// Returns whether an endpoint can send this code (RFC 6455, section 7.4, and the registry of IANA).
fn is_close_code(code: u16) -> bool {
    matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999)
}

fn to_text(bytes: Vec<u8>) -> Result<String, InvalidWebSocket> {
    String::from_utf8(bytes).map_err(|_| InvalidWebSocket::Encoding)
}

/// Removes the first bytes from the input.
fn take<'a>(input: &mut &'a [u8], count: usize) -> &'a [u8] {
    let (taken, rest) = input.split_at(count);
    *input = rest;
    taken
}

fn unmask_into(payload: &mut Vec<u8>, masked: &[u8], mask: [u8; 4]) {
    let start = payload.len();
    payload.extend_from_slice(masked);
    let (groups, rest) = payload[start..].as_chunks_mut();
    for group in groups {
        *group = (u32::from_ne_bytes(*group) ^ u32::from_ne_bytes(mask)).to_ne_bytes();
    }
    for (byte, mask) in rest.iter_mut().zip(mask) {
        *byte ^= mask;
    }
}

/// The error for bytes that [`WebSocketReader`] refuses, and for an event that nobody can send.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvalidWebSocket {
    /// A frame breaks a rule of RFC 6455, such as the one that a client masks its frames.
    Protocol,
    /// A text is not UTF-8.
    Encoding,
    /// A message is larger than the limit of the reader.
    Size,
}

impl InvalidWebSocket {
    /// Returns the code that tells the client why the server closes the connection.
    pub const fn close_code(self) -> u16 {
        match self {
            Self::Protocol => 1002,
            Self::Encoding => 1007,
            Self::Size => 1009,
        }
    }
}

impl fmt::Display for InvalidWebSocket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Protocol => "invalid WebSocket frame",
            Self::Encoding => "WebSocket text is not UTF-8",
            Self::Size => "WebSocket message too large",
        })
    }
}

impl Error for InvalidWebSocket {}
