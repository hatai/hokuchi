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
    // The editions would read another escape, such as the `\u` of JSON, differently.
    assert!(
        !text.replace("\\x", "").contains('\\'),
        "write a backslash as \\x5c in {text}"
    );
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
    match bytes {
        b"" => return "\"\"".to_owned(),
        b"\"\"" => return "\\x22\\x22".to_owned(),
        _ => {}
    }
    let escaped = bytes.iter().map(|byte| match byte {
        b'\r' => "\\r".to_owned(),
        b'\n' => "\\n".to_owned(),
        b' '..=b'[' | b']'..=b'~' => char::from(*byte).to_string(),
        _ => format!("\\x{byte:02x}"),
    });
    escaped.collect()
}

/// Reads headers with a `|` between them. `-` means none.
pub fn headers(text: &str) -> hokuchi::Headers {
    let mut headers = hokuchi::Headers::new();
    for header in text.split('|').filter(|header| *header != "-") {
        let (name, value) = header.split_once(": ").expect("a name and a value");
        headers.append(name, unescape(value)).expect("valid");
    }
    headers
}

/// The random numbers for the cases that `scripts/fuzz-editions.mjs` runs. `FUZZ_SEED` selects others.
pub struct Random(u64);

impl Random {
    pub fn from_env() -> Self {
        let seed = std::env::var("FUZZ_SEED").map_or(1, |seed| seed.parse().expect("a number"));
        Self(0x9e37_79b9_7f4a_7c15u64.wrapping_mul(seed) | 1)
    }

    /// xorshift64 (Marsaglia, 2003)
    pub fn bits(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, limit: usize) -> usize {
        (self.bits() % limit as u64) as usize
    }

    pub fn pick<'a, T: ?Sized>(&mut self, items: &[&'a T]) -> &'a T {
        items[self.below(items.len())]
    }

    /// Takes one of the inputs, and changes it once or twice.
    pub fn change(&mut self, inputs: &[Vec<u8>], parts: &[&[u8]]) -> Vec<u8> {
        let mut input = inputs[self.below(inputs.len())].clone();
        for _ in 0..=self.below(2) {
            let start = self.below(input.len() + 1);
            let end = start + self.below((input.len() - start).min(12) + 1);
            let part = match self.below(4) {
                0 => Vec::new(),
                1 => input[start..end].repeat(2),
                2 => inputs[self.below(inputs.len())].clone(),
                _ => self.pick(parts).to_vec(),
            };
            input.splice(start..end, part);
        }
        input
    }
}

/// The number of random cases for each file.
pub const RANDOM_CASES: usize = 20_000;

/// Changes inputs of a shared case file at random. `parts` holds the bytes to insert.
pub fn random_inputs(inputs: &[Vec<u8>], parts: &[&[u8]]) -> impl Iterator<Item = Vec<u8>> {
    let mut random = Random::from_env();
    show_on_panic((0..RANDOM_CASES).map(move |_| random.change(inputs, parts)))
}

/// Prints the last input if the test panics while it uses it.
pub fn show_on_panic<T: AsRef<[u8]>>(inputs: impl Iterator<Item = T>) -> impl Iterator<Item = T> {
    struct Last(Vec<u8>);
    impl Last {
        fn set(&mut self, input: &[u8]) {
            self.0 = input.to_vec();
        }
    }
    impl Drop for Last {
        fn drop(&mut self) {
            if std::thread::panicking() {
                println!("the test panicked with this input: {}", escape(&self.0));
            }
        }
    }
    let mut last = Last(Vec::new());
    inputs.inspect(move |input| last.set(input.as_ref()))
}

/// Writes an optional column. `-` means none, so the text `-` is escaped.
pub fn optional(value: Option<&[u8]>) -> String {
    match value {
        None => "-".to_owned(),
        Some(b"-") => "\\x2d".to_owned(),
        Some(value) => escape(value),
    }
}

/// Writes a shared case file with the answers of the Rust edition to the folder `FUZZ_CASES`.
/// `scripts/fuzz-editions.mjs` then gives them to the Blood edition.
pub fn write_cases<const N: usize>(file: &str, cases: impl Iterator<Item = [Vec<u8>; N]>) {
    let lines = cases.map(|columns| columns.map(|column| escape(&column)).join("\t") + "\n");
    write_lines(file, &lines.collect::<String>());
}

/// Does the same as [`write_cases`] with lines that need no escapes.
pub fn write_lines(file: &str, text: &str) {
    let folder = std::env::var("FUZZ_CASES").expect("the folder to write to");
    assert!(text.lines().count() > 1000, "{file} needs more cases");
    std::fs::write(format!("{folder}/{file}"), text).expect("the file is written");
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
pub fn wrap(name: &str, mut response: hokuchi::Response) -> hokuchi::Response {
    let body = String::from_utf8(response.body).expect("UTF-8");
    response.body = format!("{name}({body})").into_bytes();
    response
}

/// Keeps the lines of a log, without their times.
#[derive(Clone, Default)]
pub struct KeptLog(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

impl KeptLog {
    /// Returns the lines since the last call.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().expect("no panic"))
    }
}

impl hokuchi::LogOutput for KeptLog {
    fn write(&self, record: &hokuchi::LogRecord) {
        let line = hokuchi::LogFormat::Text.line(record);
        let (_, line) = line.trim_end().split_once(' ').expect("a time");
        self.0.lock().expect("no panic").push(line.into());
    }
}
