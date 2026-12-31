use crate::{ToJson, http_date::push_rfc3339, to_json};
use std::{
    borrow::Cow,
    collections::VecDeque,
    fmt::{self, Write as _},
    io::Write as _,
    mem,
    panic::{self, AssertUnwindSafe},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError,
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, SystemTime},
};

/// How many records can wait for a slow output, for all threads together.
const MAX_WAITING: usize = 10_000;
/// The part of the program that the records of hokuchi itself have.
pub(crate) const TARGET: &str = "hokuchi";

/// How important a [`LogRecord`] is, from the least to the most.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum LogLevel {
    /// Each step, to find out where something goes wrong.
    Trace,
    /// Details for the people who write the program.
    Debug,
    /// What the program does, such as a request.
    Info,
    /// Something that the program could handle, but that a person may want to look at.
    Warn,
    /// Something that failed.
    Error,
}

impl LogLevel {
    /// Returns the name in small letters, such as `info`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

/// The value of a field of a [`LogRecord`]. Texts, numbers and `bool` convert into it with `into`.
#[derive(Clone, Debug, PartialEq)]
pub enum LogValue<'a> {
    /// A text.
    Str(Cow<'a, str>),
    /// An integer that can be negative.
    Int(i64),
    /// An integer that cannot be negative.
    Uint(u64),
    /// A number with a fraction. NaN and the infinities become `null`, as in [`to_json`].
    Float(f64),
    /// `true` or `false`.
    Bool(bool),
}

impl LogValue<'_> {
    fn into_owned(self) -> LogValue<'static> {
        match self {
            Self::Str(text) => LogValue::Str(text.into_owned().into()),
            Self::Int(number) => LogValue::Int(number),
            Self::Uint(number) => LogValue::Uint(number),
            Self::Float(number) => LogValue::Float(number),
            Self::Bool(is_true) => LogValue::Bool(is_true),
        }
    }

    fn write_json(&self, line: &mut String) {
        match self {
            Self::Str(text) => push_quoted(line, text),
            Self::Int(number) => number.write_json(line),
            Self::Uint(number) => number.write_json(line),
            Self::Float(number) => number.write_json(line),
            Self::Bool(is_true) => is_true.write_json(line),
        }
    }
}

macro_rules! into_log_value {
    ($($variant:ident: $($type:ty)*;)*) => {$($(
        impl<'a> From<$type> for LogValue<'a> {
            fn from(value: $type) -> Self {
                Self::$variant(value.into())
            }
        }
    )*)*};
}

into_log_value! {
    Str: &'a str &'a String String;
    Int: i8 i16 i32 i64;
    Uint: u8 u16 u32 u64;
    Float: f32 f64;
    Bool: bool;
}

impl From<usize> for LogValue<'_> {
    fn from(value: usize) -> Self {
        Self::Uint(value as u64)
    }
}

/// One entry of the log. [`Context::log`](crate::Context::log) creates it, and a [`LogOutput`] or a
/// [`LogBridge`] gets it.
///
/// Its `Display` writes the message and the fields, such as `order created id=7 user="Mio K"`. This text has
/// the rules of [`LogFormat::Text`], and is for logging libraries that add the time, the level and the target.
#[derive(Clone, Debug, PartialEq)]
pub struct LogRecord {
    /// When it was created.
    pub time: SystemTime,
    /// How important it is.
    pub level: LogLevel,
    /// The part of the program that it comes from. The records of hokuchi itself have `hokuchi`.
    pub target: &'static str,
    /// What happened.
    pub message: String,
    /// More about it, as names and values. A field `request_id` comes last.
    pub fields: Vec<(&'static str, LogValue<'static>)>,
}

impl fmt::Display for LogRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut text = String::with_capacity(128);
        self.push_text(&mut text);
        f.write_str(&text)
    }
}

impl LogRecord {
    /// Writes the message and the fields for people.
    fn push_text(&self, line: &mut String) {
        // Without quotes, a message such as `no user a status=200` would seem to have a field.
        if self.message.contains(['=', '"']) {
            push_quoted(line, &self.message);
        } else {
            push_escaped(line, &self.message);
        }
        for (name, value) in &self.fields {
            line.push(' ');
            push_escaped(line, name);
            line.push('=');
            match value {
                LogValue::Str(text) if is_word(text) => line.push_str(text),
                value => value.write_json(line),
            }
        }
    }
}

/// Which records an app keeps: the lowest level for the whole app, and others for some of its parts.
///
/// ```
/// use hokuchi::{App, AppOptions, LogLevel, LogLevels};
///
/// let app = App::with_options(AppOptions {
///     log_levels: LogLevels::new(LogLevel::Warn).part("orders", LogLevel::Debug),
///     ..AppOptions::default()
/// });
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LogLevels {
    level: LogLevel,
    parts: Vec<(String, LogLevel)>,
}

impl LogLevels {
    /// Keeps the records with this level, and the more important ones.
    pub fn new(level: LogLevel) -> Self {
        Self {
            level,
            parts: Vec::new(),
        }
    }

    /// Sets another level for one part of the program. The last call for a part counts.
    pub fn part(mut self, target: impl Into<String>, level: LogLevel) -> Self {
        self.parts.insert(0, (target.into(), level));
        self
    }

    /// Whether the app keeps a record.
    pub fn allows(&self, level: LogLevel, target: &str) -> bool {
        let part = self.parts.iter().find(|(part, _)| part == target);
        level >= part.map_or(self.level, |(_, level)| *level)
    }
}

/// Keeps the records from [`LogLevel::Info`] on.
impl Default for LogLevels {
    fn default() -> Self {
        Self::new(LogLevel::Info)
    }
}

/// Where the records of an app go. See [`App::log_to`](crate::App::log_to).
///
/// The server calls it in a thread of its own, so it can wait without delaying a request. Without a
/// server, [`App::request`](crate::App::request) calls it directly.
///
/// An output that collects records can write the rest when it is dropped. The server does not wait for the
/// values of a `thread_local!`, so keep the records in the output itself.
///
/// ```
/// use hokuchi::{App, LogFormat, LogOutput, LogRecord};
/// use std::{fs::File, io::Write};
///
/// struct FileLog(File);
///
/// impl LogOutput for FileLog {
///     fn write(&self, record: &LogRecord) {
///         let _ = (&self.0).write_all(LogFormat::Json.line(record).as_bytes());
///     }
/// }
///
/// # let path = std::env::temp_dir().join(format!("hokuchi-log-{}", std::process::id()));
/// let mut app = App::new();
/// app.log_to(FileLog(File::create(&path)?));
/// # std::fs::remove_file(path)?;
/// # Ok::<(), std::io::Error>(())
/// ```
pub trait LogOutput: Send + Sync {
    /// Writes one record. In the server, a panic loses only this record.
    fn write(&self, record: &LogRecord);
}

/// Passes the records of an app to a logging library, such as `tracing` or `log`. See
/// [`App::log_with`](crate::App::log_with).
///
/// The library gets each record at once, in the thread of the request. A record therefore belongs to the span
/// of `tracing` that the handler runs in. The library also decides about the levels, so
/// [`AppOptions::log_levels`](crate::AppOptions::log_levels) does nothing here.
///
/// Both functions must not wait, because that would stop all requests of the thread. Let the library write to a
/// slow place in a thread of its own. For an output that waits, use [`LogOutput`]. A panic in one of them loses
/// only the record.
///
/// ```
/// use hokuchi::{App, LogBridge, LogLevel, LogRecord};
///
/// /// Stands for a library that has a filter and a function for a line.
/// mod library {
///     pub fn is_enabled(target: &str) -> bool {
///         target != "noise"
///     }
///
///     pub fn log(target: &str, text: &str) {
///         println!("{target}: {text}");
///     }
/// }
///
/// struct Library;
///
/// impl LogBridge for Library {
///     fn allows(&self, _: LogLevel, target: &str) -> bool {
///         library::is_enabled(target)
///     }
///
///     fn write(&self, record: &LogRecord) {
///         library::log(record.target, &record.to_string());
///     }
/// }
///
/// let mut app = App::new();
/// app.log_with(Library);
/// ```
pub trait LogBridge: Send + Sync {
    /// Whether the library keeps a record with this level and target. The app creates only those records.
    fn allows(&self, level: LogLevel, target: &str) -> bool;

    /// Gives one record to the library.
    fn write(&self, record: &LogRecord);
}

/// How to write a [`LogRecord`] as one line.
///
/// No value can start a second line, or send a control code to a terminal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LogFormat {
    /// For people, such as `2026-01-02T03:04:05.678Z info orders order created id=7 user="Mio K"`.
    Text,
    /// A JSON object for tools, with the names `time`, `level`, `target`, `message` and `fields`.
    Json,
}

impl LogFormat {
    /// Returns the line, with a line break at the end.
    pub fn line(self, record: &LogRecord) -> String {
        let mut line = String::with_capacity(256);
        let level = record.level.as_str();
        match self {
            Self::Text => {
                push_rfc3339(&mut line, record.time);
                for text in [level, record.target] {
                    line.push(' ');
                    push_escaped(&mut line, text);
                }
                line.push(' ');
                record.push_text(&mut line);
            }
            Self::Json => {
                line.push_str("{\"time\":\"");
                push_rfc3339(&mut line, record.time);
                line.push_str("\",\"level\":\"");
                line.push_str(level);
                line.push_str("\",\"target\":");
                push_quoted(&mut line, record.target);
                line.push_str(",\"message\":");
                push_quoted(&mut line, &record.message);
                line.push_str(",\"fields\":{");
                for (index, (name, value)) in record.fields.iter().enumerate() {
                    if index > 0 {
                        line.push(',');
                    }
                    push_quoted(&mut line, name);
                    line.push(':');
                    value.write_json(&mut line);
                }
                line.push_str("}}");
            }
        }
        line.push('\n');
        line
    }
}

/// Whether a text needs no quotes in [`LogFormat::Text`].
fn is_word(text: &str) -> bool {
    let needs_quotes = |byte: &u8| b" \"=\\".contains(byte);
    !text.is_empty() && !text.as_bytes().iter().any(needs_quotes) && !text.contains(is_special)
}

/// Writes a JSON string.
fn push_quoted(line: &mut String, text: &str) {
    push_escaped(line, &to_json(text));
}

/// Replaces the characters that can start a line, and the control codes, with the escapes of JSON.
fn push_escaped(line: &mut String, text: &str) {
    if !text.contains(is_special) {
        line.push_str(text);
        return;
    }
    for character in text.chars() {
        if is_special(character) {
            write!(line, "\\u{:04x}", u32::from(character)).expect("a string takes every text");
        } else {
            line.push(character);
        }
    }
}

fn is_special(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

/// A [`LogOutput`] that writes one line to stderr for each record.
///
/// The app goes on when nobody reads its stderr.
///
/// ```
/// use hokuchi::{App, LogFormat, StderrLog};
///
/// let mut app = App::new();
/// app.log_to(StderrLog(LogFormat::Json));
/// ```
#[derive(Clone, Copy, Debug)]
pub struct StderrLog(pub LogFormat);

impl LogOutput for StderrLog {
    fn write(&self, record: &LogRecord) {
        let _ = std::io::stderr().write_all(self.0.line(record).as_bytes());
    }
}

/// The log of an app, for code that has no [`Context`](crate::Context), such as a middleware after
/// [`Next::run`](crate::Next::run), or a task. [`Context::log_handle`](crate::Context::log_handle)
/// returns it.
#[derive(Clone)]
pub struct LogHandle {
    log: Arc<Log>,
    /// The ID, if a middleware has set one. All handles of a request share it. It is `None` without
    /// any middleware, because the place for it costs time.
    request_id: Option<Arc<OnceLock<String>>>,
}

impl fmt::Debug for LogHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LogHandle").finish_non_exhaustive()
    }
}

impl LogHandle {
    pub(crate) fn new(log: Arc<Log>, has_middleware: bool) -> Self {
        Self {
            log,
            request_id: has_middleware.then(Arc::default),
        }
    }

    /// A request keeps its first ID. The middleware can run twice, but then it finds that ID again.
    pub(crate) fn set_request_id(&self, id: &[u8]) {
        if let Some(place) = &self.request_id {
            let _ = place.set(String::from_utf8_lossy(id).into_owned());
        }
    }

    pub(crate) fn request_id(&self) -> Option<&str> {
        self.request_id.as_ref()?.get().map(String::as_str)
    }

    /// Adds a record. See [`Context::log`](crate::Context::log).
    pub fn log(
        &self,
        level: LogLevel,
        target: &'static str,
        message: &str,
        fields: &[(&'static str, LogValue<'_>)],
    ) {
        if self.log.levels.allows(level, target) {
            self.add(level, target, message, fields);
        }
    }

    /// Not a part of [`log`](Self::log), so that a record that nobody keeps costs almost nothing.
    #[cold]
    fn add(
        &self,
        level: LogLevel,
        target: &'static str,
        message: &str,
        fields: &[(&'static str, LogValue<'_>)],
    ) {
        if !self.log.target.allows(level, target) {
            return;
        }
        let id = self.request_id().map(|id| ("request_id", id.into()));
        let fields = fields.iter().cloned().chain(id);
        self.log.add(LogRecord {
            time: SystemTime::now(),
            level,
            target,
            message: message.to_owned(),
            fields: fields
                .map(|(name, value)| (name, value.into_owned()))
                .collect(),
        });
    }
}

/// Who gets the records.
pub(crate) enum LogTarget {
    /// An output that can wait, so the server calls it in a thread of its own.
    Output(Box<dyn LogOutput>),
    /// A library that needs the thread of the request.
    Bridge(Box<dyn LogBridge>),
}

impl LogTarget {
    fn allows(&self, level: LogLevel, target: &str) -> bool {
        match self {
            Self::Output(_) => true,
            Self::Bridge(bridge) => {
                let allows = AssertUnwindSafe(|| bridge.allows(level, target));
                panic::catch_unwind(allows).unwrap_or(false)
            }
        }
    }
}

/// The settings of the log, and the records that wait for its output.
pub(crate) struct Log {
    /// What gets as far as the target. A bridge decides by itself, so everything does.
    levels: LogLevels,
    target: LogTarget,
    queue: Mutex<Queue>,
    /// Tells the writer about a record or the end.
    changed: Condvar,
}

#[derive(Default)]
struct Queue {
    records: VecDeque<LogRecord>,
    /// How many records found no place.
    lost: u64,
    /// Whether a thread writes the records.
    has_writer: bool,
    /// Whether that thread ends after the records that wait now.
    is_closed: bool,
}

impl Log {
    pub(crate) fn new(levels: &LogLevels, target: LogTarget) -> Self {
        let levels = match target {
            LogTarget::Output(_) => levels.clone(),
            LogTarget::Bridge(_) => LogLevels::new(LogLevel::Trace),
        };
        Self {
            levels,
            target,
            queue: Mutex::default(),
            changed: Condvar::new(),
        }
    }

    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, record: LogRecord) {
        let LogTarget::Output(output) = &self.target else {
            return self.write(&record);
        };
        let mut queue = self.queue();
        if !queue.has_writer {
            drop(queue);
            output.write(&record);
        } else if queue.records.len() < MAX_WAITING {
            queue.records.push_back(record);
            if queue.records.len() == 1 {
                self.changed.notify_all();
            }
        } else {
            queue.lost += 1;
        }
    }

    /// Starts a thread that writes the records, until [`close`](Self::close) gets the result. A bridge needs
    /// no thread, so its writer has ended already.
    pub(crate) fn start_writer(self: &Arc<Self>) -> std::io::Result<Receiver<()>> {
        let (running, ended) = mpsc::channel();
        if let LogTarget::Bridge(_) = self.target {
            return Ok(ended);
        }
        let log = Arc::clone(self);
        self.queue().has_writer = true;
        let thread = thread::Builder::new().name("hokuchi-log".into());
        let result = thread.spawn(move || {
            log.write_all();
            // An output can write its rest when it is dropped. After the end of `running`, the server
            // can end the program, so this thread must not keep the output until then.
            drop(log);
            drop(running);
        });
        if result.is_err() {
            self.queue().has_writer = false;
        }
        result.map(|_| ended)
    }

    fn write_all(&self) {
        let mut written = 0_usize;
        loop {
            let queue = self.queue();
            let is_idle = |queue: &mut Queue| queue.records.is_empty() && !queue.is_closed;
            let queue = self.changed.wait_while(queue, is_idle);
            let mut queue = queue.unwrap_or_else(PoisonError::into_inner);
            let Some(record) = queue.records.pop_front() else {
                // With the same lock, so that no record comes in between and stays.
                queue.has_writer = false;
                return;
            };
            written += 1;
            // Records are lost after the ones that wait, so the count comes after them. While more and
            // more arrive, the queue never gets empty, so it also comes once for each full queue.
            let mut lost = 0;
            if queue.records.is_empty() || written.is_multiple_of(MAX_WAITING) {
                lost = mem::take(&mut queue.lost);
            }
            drop(queue);
            self.write(&record);
            if lost > 0 {
                self.write(&LogRecord {
                    time: SystemTime::now(),
                    level: LogLevel::Warn,
                    target: TARGET,
                    message: "log records lost".into(),
                    fields: vec![("count", lost.into())],
                });
            }
        }
    }

    /// Writes a record. An output or a library that panics loses only this one.
    fn write(&self, record: &LogRecord) {
        let write = AssertUnwindSafe(|| match &self.target {
            LogTarget::Output(output) => output.write(record),
            LogTarget::Bridge(bridge) => bridge.write(record),
        });
        let _ = panic::catch_unwind(write);
    }

    /// Waits until the thread has written the records, but not longer than the limit.
    pub(crate) fn close(&self, writer: &Receiver<()>, limit: Duration) {
        self.queue().is_closed = true;
        self.changed.notify_all();
        let _ = writer.recv_timeout(limit);
    }
}
