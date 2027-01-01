use crate::{
    Base64, Error, Headers, Method, Request, Response, Result, Sha1, Status,
    http1::{has_token, tokens},
};

/// The text that RFC 6455 adds to the key of the client.
const KEY_SUFFIX: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Returns the response that accepts the WebSocket of this request (RFC 6455, section 4.2). It has no I/O, and
/// the server cannot turn a connection into a WebSocket yet.
///
/// It has the status 101. If the client asks for subprotocols, the response has the first one of them that is
/// in `protocols`, or none. A page closes the connection if it asked for one and got none.
///
/// A request that starts no WebSocket gives an [`Error::http`] with the status 426, or 405 if its method is not
/// `GET`, or 400 if its key is invalid.
///
/// It does not look at `Origin`. Every page that a user opens can start a WebSocket to this app, and the browser
/// then sends the cookies of the user, so check it before you trust them.
///
/// ```
/// use hokuchi::{Method, Request, websocket_handshake};
///
/// let mut request = Request::new(Method::Get, "/chat")?;
/// request.headers.append("connection", "Upgrade")?;
/// request.headers.append("upgrade", "websocket")?;
/// request.headers.append("sec-websocket-version", "13")?;
/// request.headers.append("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")?;
/// request.headers.append("sec-websocket-protocol", "chat.v2, chat.v1")?;
///
/// let response = websocket_handshake(&request, &["chat.v1"])?;
/// assert_eq!(response.status.code(), 101);
/// assert_eq!(response.headers.get("sec-websocket-accept"), Some(&b"s3pPLMBiTxaQ9kYGzzhZRbK+xOo="[..]));
/// assert_eq!(response.headers.get("sec-websocket-protocol"), Some(&b"chat.v1"[..]));
/// # Ok::<(), hokuchi::Error>(())
/// ```
pub fn websocket_handshake(request: &Request, protocols: &[&str]) -> Result {
    let headers = &request.headers;
    if !has_token(headers, "connection", "upgrade") || !has_token(headers, "upgrade", "websocket") {
        let text = "this address needs a WebSocket";
        return Err(refuse(Status::UPGRADE_REQUIRED, text, &UPGRADE));
    }
    if request.method != Method::Get {
        let text = "a WebSocket needs the method GET";
        return Err(refuse(
            Status::METHOD_NOT_ALLOWED,
            text,
            &[("allow", b"GET")],
        ));
    }
    if !headers.get_all("sec-websocket-version").eq([b"13"]) {
        let [upgrade, connection] = UPGRADE;
        let headers = [upgrade, connection, ("sec-websocket-version", b"13")];
        let text = "the version of the WebSocket must be 13";
        return Err(refuse(Status::UPGRADE_REQUIRED, text, &headers));
    }
    let mut keys = headers.get_all("sec-websocket-key");
    let (Some(key), None) = (keys.next(), keys.next()) else {
        return Err(invalid_key());
    };
    if !Base64::Standard
        .decode(key)
        .is_ok_and(|key| key.len() == 16)
    {
        return Err(invalid_key());
    }

    let mut hash = Sha1::new();
    hash.update(key);
    hash.update(KEY_SUFFIX);
    let accept = Base64::Standard.encode(hash.finish());
    let mut response = Response::text("").with_status(Status::SWITCHING_PROTOCOLS);
    response.headers = Headers::new();
    add(&mut response, &UPGRADE);
    add(
        &mut response,
        &[("sec-websocket-accept", accept.as_bytes())],
    );
    let mut wanted = tokens(headers, "sec-websocket-protocol");
    let protocol = wanted.find(|wanted| protocols.iter().any(|known| known.as_bytes() == *wanted));
    if let Some(protocol) = protocol {
        add(&mut response, &[("sec-websocket-protocol", protocol)]);
    }
    Ok(response)
}

type Header<'a> = (&'a str, &'a [u8]);

const UPGRADE: [Header<'_>; 2] = [("connection", b"Upgrade"), ("upgrade", b"websocket")];

fn invalid_key() -> Error {
    Error::http(Status::BAD_REQUEST, "invalid Sec-WebSocket-Key")
}

fn refuse(status: Status, text: &str, headers: &[Header<'_>]) -> Error {
    let mut response = Response::text(text);
    add(&mut response, headers);
    Error::http(status, text).with_response(response)
}

fn add(response: &mut Response, headers: &[Header<'_>]) {
    for (name, value) in headers {
        response.headers.push(name.bytes(), value);
    }
}
