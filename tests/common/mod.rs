//! Helpers for the tests. Each test file uses only some of them.
#![allow(dead_code)]

pub fn columns<const N: usize>(line: &str) -> [&str; N] {
    let columns: Vec<_> = line.split('\t').collect();
    columns.try_into().expect("the right number of columns")
}

/// Replaces `\r`, `\n` and each `\xHH` with the byte that it names. `""` is the empty string.
pub fn unescape(text: &str) -> Vec<u8> {
    if text == "\"\"" {
        return Vec::new();
    }
    let text = text.replace("\\r", "\r").replace("\\n", "\n");
    let mut parts = text.split("\\x");
    let mut bytes = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        let (hex, rest) = part.split_at(2);
        bytes.push(u8::from_str_radix(hex, 16).expect("two hex digits"));
        bytes.extend_from_slice(rest.as_bytes());
    }
    bytes
}

/// Does the opposite of [`unescape`].
pub fn escape(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "\"\"".to_owned();
    }
    let escaped = bytes.iter().map(|byte| match byte {
        b'\r' => "\\r".to_owned(),
        b'\n' => "\\n".to_owned(),
        b' '..=b'[' | b']'..=b'~' => char::from(*byte).to_string(),
        _ => format!("\\x{byte:02x}"),
    });
    escaped.collect()
}

/// Runs a future that wakes itself, on this thread.
pub fn block_on<T>(future: impl Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
    }
}

/// Waits once before it finishes.
pub fn yield_now() -> impl Future<Output = ()> {
    let mut waited = false;
    std::future::poll_fn(move |_| {
        if std::mem::replace(&mut waited, true) {
            std::task::Poll::Ready(())
        } else {
            std::task::Poll::Pending
        }
    })
}

/// Puts the name of a middleware around the body.
pub fn wrap(name: &str, mut response: raden::Response) -> raden::Response {
    let body = String::from_utf8(response.body).expect("UTF-8");
    response.body = format!("{name}({body})").into_bytes();
    response
}
