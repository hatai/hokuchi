//! Tests the thread of the server that writes the log.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

mod common;

use common::KeptLog;
use hokuchi::{
    App, Error, LogBridge, LogLevel, LogOutput, LogRecord, LogValue, Server, ServerHandle,
};
use std::{
    cell::RefCell,
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// An output that waits in each record until the test lets it through.
#[derive(Clone, Default)]
struct Gate {
    log: KeptLog,
    /// How many records have arrived, and how many may pass.
    state: Arc<(Mutex<(u64, u64)>, Condvar)>,
}

impl Gate {
    fn change(&self, change: impl Fn(&mut (u64, u64))) {
        change(&mut self.state.0.lock().expect("no panic"));
        self.state.1.notify_all();
    }

    fn wait(&self, is_done: impl Fn(&(u64, u64)) -> bool) {
        let state = self.state.0.lock().expect("no panic");
        let limit = Duration::from_secs(60);
        let wait = self
            .state
            .1
            .wait_timeout_while(state, limit, |state| !is_done(state));
        assert!(!wait.expect("no panic").1.timed_out());
    }

    fn wait_for_record(&self, number: u64) {
        self.wait(|(arrived, _)| *arrived == number);
    }

    fn let_pass(&self, count: u64) {
        self.change(|(_, passing)| *passing = count);
    }
}

impl LogOutput for Gate {
    fn write(&self, record: &LogRecord) {
        self.change(|(arrived, _)| *arrived += 1);
        self.wait(|(arrived, passing)| arrived <= passing);
        self.log.write(record);
    }
}

struct Running {
    address: SocketAddr,
    handle: ServerHandle,
    server: JoinHandle<io::Result<()>>,
}

/// Starts a server that logs as many records as the path says, such as `/3`.
fn start(output: impl LogOutput + 'static) -> io::Result<Running> {
    let mut app = App::new();
    app.log_to(output);
    start_app(app)
}

fn start_app(mut app: App) -> io::Result<Running> {
    app.get("/:count", async |c| {
        let count: u32 = c.param("count").unwrap_or_default().parse()?;
        for index in 0..count {
            c.log(
                LogLevel::Info,
                "test",
                "a record",
                &[("index", index.into())],
            );
        }
        c.text("done")
    });
    let server = Server::bind(app, "127.0.0.1:0")?;
    Ok(Running {
        address: server.local_addr()?,
        handle: server.handle(),
        server: thread::spawn(|| server.run()),
    })
}

impl Running {
    fn get(&self, path: &str) -> io::Result<()> {
        let answer = self.read(path)?;
        assert!(answer.ends_with("done"), "{answer}");
        Ok(())
    }

    /// Returns all that the server sends.
    fn read(&self, path: &str) -> io::Result<String> {
        let mut client = TcpStream::connect(self.address)?;
        client.set_read_timeout(Some(Duration::from_secs(60)))?;
        write!(
            client,
            "GET {path} HTTP/1.1\r\nhost: a\r\nconnection: close\r\n\r\n"
        )?;
        let mut answer = String::new();
        client.read_to_string(&mut answer)?;
        Ok(answer)
    }

    /// Stops the server, and returns how long that took.
    fn stop(self) -> io::Result<Duration> {
        let start = Instant::now();
        self.handle.stop();
        self.server.join().expect("no panic")?;
        Ok(start.elapsed())
    }
}

/// How long the server waits for an output that is stuck.
const LIMIT: Duration = Duration::from_secs(2);

#[test]
fn a_slow_output_does_not_delay_a_request() -> io::Result<()> {
    let gate = Gate::default();
    let server = start(gate.clone())?;
    server.get("/1")?;
    gate.wait_for_record(1);
    // 10,000 records have a place.
    server.get("/10003")?;
    gate.let_pass(u64::MAX);
    assert!(server.stop()? < LIMIT);
    let lines = gate.log.take();
    assert_eq!(lines.len(), 10_002);
    assert_eq!(lines[1], "info test a record index=0");
    assert_eq!(lines[10_000], "warn hokuchi log records lost count=3");
    assert_eq!(lines[10_001], "info test a record index=9999");
    Ok(())
}

#[test]
fn a_record_waits_until_the_output_begins_with_it() -> io::Result<()> {
    let gate = Gate::default();
    let server = start(gate.clone())?;
    server.get("/1")?;
    gate.wait_for_record(1);
    server.get("/10003")?;
    gate.let_pass(5_000);
    gate.wait_for_record(5_001);
    // The 5,000 records that the output has got make place for 5,000 others.
    server.get("/5001")?;
    gate.let_pass(u64::MAX);
    server.stop()?;
    let lines = gate.log.take();
    assert_eq!(lines.len(), 15_002);
    // The queue is not empty yet, but the output has got as many records as can wait.
    assert_eq!(lines[10_000], "warn hokuchi log records lost count=4");
    assert_eq!(lines[15_001], "info test a record index=4999");
    Ok(())
}

/// An output that writes the rest when it is dropped.
struct Buffered(Arc<AtomicBool>);

impl LogOutput for Buffered {
    fn write(&self, _: &LogRecord) {}
}

impl Drop for Buffered {
    fn drop(&mut self) {
        thread::sleep(Duration::from_millis(20));
        self.0.store(true, Ordering::Relaxed);
    }
}

#[test]
fn the_server_ends_after_the_output_is_dropped() -> io::Result<()> {
    let is_dropped = Arc::new(AtomicBool::new(false));
    let server = start(Buffered(is_dropped.clone()))?;
    server.get("/1")?;
    server.stop()?;
    assert!(is_dropped.load(Ordering::Relaxed));
    Ok(())
}

struct SlowEnd;

impl Drop for SlowEnd {
    fn drop(&mut self) {
        thread::sleep(LIMIT * 5);
    }
}

/// An output that leaves something in its thread that takes a long time to end.
struct Slow;

impl LogOutput for Slow {
    fn write(&self, _: &LogRecord) {
        thread_local!(static END: RefCell<Option<SlowEnd>> = const { RefCell::new(None) });
        END.set(Some(SlowEnd));
    }
}

#[test]
fn a_thread_that_ends_slowly_does_not_keep_the_server() -> io::Result<()> {
    let server = start(Slow)?;
    server.get("/1")?;
    assert!(server.stop()? < LIMIT);
    Ok(())
}

#[test]
fn a_stuck_output_does_not_keep_the_server() -> io::Result<()> {
    let gate = Gate::default();
    let server = start(gate.clone())?;
    server.get("/1")?;
    gate.wait_for_record(1);
    let time = server.stop()?;
    assert!((LIMIT..LIMIT * 10).contains(&time), "{time:?}");
    gate.let_pass(u64::MAX);
    Ok(())
}

/// An output that panics for the first record of each request.
struct Fragile(KeptLog);

impl LogOutput for Fragile {
    fn write(&self, record: &LogRecord) {
        assert_ne!(record.fields[0].1, LogValue::Uint(0), "a panic on purpose");
        self.0.write(record);
    }
}

#[test]
fn an_output_that_panics_loses_only_that_record() -> io::Result<()> {
    let log = KeptLog::default();
    let server = start(Fragile(log.clone()))?;
    server.get("/2")?;
    server.get("/2")?;
    assert!(server.stop()? < LIMIT);
    assert_eq!(log.take(), ["info test a record index=1"; 2]);
    Ok(())
}

thread_local!(static SPAN: RefCell<&'static str> = const { RefCell::new("no span") });

/// Stands for a library such as `tracing`, which knows the span of the thread. It panics for the target
/// `broken`.
struct Library(KeptLog);

impl LogBridge for Library {
    fn allows(&self, _: LogLevel, _: &str) -> bool {
        true
    }

    fn write(&self, record: &LogRecord) {
        let mut record = record.clone();
        record.fields = vec![("span", SPAN.with_borrow(|span| *span).into())];
        self.0.write(&record);
        assert_eq!(record.target, "test", "a panic on purpose");
    }
}

#[test]
fn a_logging_library_gets_a_record_in_the_thread_of_the_request() -> io::Result<()> {
    let log = KeptLog::default();
    let mut app = App::new();
    app.log_with(Library(log.clone()));
    app.middleware("*", async |c, next| {
        SPAN.set("a request");
        let response = next.run(c).await;
        SPAN.set("no span");
        Ok(response)
    });
    app.get("/stream", async |c| {
        c.stream(async |_| Err(Error::new("failed")))
    });
    let server = start_app(app)?;
    server.get("/1")?;
    // The library has the record before the client has the answer.
    assert_eq!(log.take(), ["info test a record span=\"a request\""]);

    // The server itself logs this one, and goes on after the library panicked.
    for _ in 0..2 {
        server.read("/stream")?;
        let line = "error hokuchi response body ended early span=\"no span\"";
        assert_eq!(log.take(), [line]);
    }
    server.get("/1")?;
    assert!(server.stop()? < LIMIT);
    Ok(())
}
