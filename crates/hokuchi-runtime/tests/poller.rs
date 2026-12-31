//! Tests the poller with real sockets.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

use hokuchi_runtime::{Event, Events, Poller};
use std::{
    io::{self, ErrorKind, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

const SHORT: Duration = Duration::from_millis(20);
/// How much earlier the system can end a wait. The clock of Windows ticks every 15.6 milliseconds.
const TICK: Duration = Duration::from_millis(if cfg!(windows) { 16 } else { 0 });
/// Long enough for a slow machine. A test that waits this long has failed.
const LONG: Duration = Duration::from_secs(5);

/// Returns both ends of a connection. The first one is non-blocking.
fn connect() -> io::Result<(TcpStream, TcpStream)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let client = TcpStream::connect(listener.local_addr()?)?;
    let (server, _) = listener.accept()?;
    server.set_nonblocking(true)?;
    Ok((server, client))
}

/// Waits until an event fits, and returns whether that happened in time.
fn wait_for(poller: &Poller, fits: impl Fn(Event) -> bool) -> io::Result<bool> {
    let start = Instant::now();
    let mut events = Events::with_capacity(8);
    while start.elapsed() < LONG {
        poller.wait(&mut events, Some(LONG))?;
        if events.iter().any(&fits) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Returns the events of a short wait.
fn short_wait(poller: &Poller) -> io::Result<Vec<Event>> {
    let mut events = Events::with_capacity(8);
    poller.wait(&mut events, Some(SHORT))?;
    Ok(events.iter().collect())
}

#[test]
fn reports_when_a_source_becomes_readable() -> io::Result<()> {
    let poller = Poller::new()?;
    let (mut server, mut client) = connect()?;
    poller.add(&server, 3)?;
    assert!(wait_for(&poller, |event| event.token == 3 && event.is_writable)?);
    assert_eq!(short_wait(&poller)?, []);

    client.write_all(b"hi")?;
    assert!(wait_for(&poller, |event| event.token == 3 && event.is_readable)?);
    // It is still readable, but it did not become so again.
    assert_eq!(short_wait(&poller)?, []);

    let mut data = [0; 8];
    assert_eq!(server.read(&mut data)?, 2);
    let error = server.read(&mut data).expect_err("no more data");
    assert_eq!(error.kind(), ErrorKind::WouldBlock);
    client.write_all(b"!")?;
    assert!(wait_for(&poller, |event| event.token == 3 && event.is_readable)?);
    Ok(())
}

#[test]
fn a_new_source_is_writable_but_not_readable() -> io::Result<()> {
    let poller = Poller::new()?;
    let (server, _client) = connect()?;
    poller.add(&server, 0)?;
    let events = short_wait(&poller)?;
    assert!(events.iter().any(|event| event.is_writable));
    assert!(!events.iter().any(|event| event.is_readable));
    Ok(())
}

#[test]
fn reports_when_a_full_source_becomes_writable() -> io::Result<()> {
    let poller = Poller::new()?;
    let (mut server, mut client) = connect()?;
    poller.add(&server, 1)?;
    assert!(wait_for(&poller, |event| event.is_writable)?);
    let mut sent = 0;
    let error = loop {
        match server.write(&[0; 65536]) {
            Ok(count) => sent += count,
            Err(error) => break error,
        }
    };
    assert_eq!(error.kind(), ErrorKind::WouldBlock);

    let reader = thread::spawn(move || client.read_exact(&mut vec![0; sent]).map(|()| client));
    assert!(wait_for(&poller, |event| event.is_writable)?);
    reader.join().expect("no panic")?;
    Ok(())
}

#[test]
fn the_end_of_the_data_is_readable() -> io::Result<()> {
    let poller = Poller::new()?;
    let (server, client) = connect()?;
    poller.add(&server, 1)?;
    assert!(wait_for(&poller, |event| event.is_writable)?);
    client.shutdown(Shutdown::Write)?;
    assert!(wait_for(&poller, |event| event.is_readable)?);
    Ok(())
}

#[test]
fn tokens_tell_sources_apart() -> io::Result<()> {
    let poller = Poller::new()?;
    let (first, _first_client) = connect()?;
    let (second, mut second_client) = connect()?;
    poller.add(&first, 0)?;
    poller.add(&second, usize::MAX - 1)?;
    second_client.write_all(b"x")?;
    let is_second = |event: Event| event.token == usize::MAX - 1 && event.is_readable;
    assert!(wait_for(&poller, is_second)?);
    Ok(())
}

#[test]
fn a_removed_source_is_silent() -> io::Result<()> {
    let poller = Poller::new()?;
    let (server, mut client) = connect()?;
    poller.add(&server, 1)?;
    assert!(wait_for(&poller, |event| event.is_writable)?);
    poller.remove(&server)?;
    client.write_all(b"x")?;
    assert_eq!(short_wait(&poller)?, []);
    // Windows accepts it, but then needs another wait before the source can come back.
    #[cfg(not(windows))]
    assert!(poller.remove(&server).is_err());

    poller.add(&server, 2)?;
    assert!(wait_for(&poller, |event| event.token == 2 && event.is_readable)?);
    Ok(())
}

#[test]
fn a_listener_without_a_client_is_silent() -> io::Result<()> {
    let poller = Poller::new()?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    poller.add(&listener, 1)?;
    assert_eq!(short_wait(&poller)?, []);
    Ok(())
}

#[test]
fn a_listener_with_a_client_is_readable_but_not_writable() -> io::Result<()> {
    let poller = Poller::new()?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let _client = TcpStream::connect(listener.local_addr()?)?;
    poller.add(&listener, 1)?;
    assert!(wait_for(&poller, |event| event.is_readable && !event.is_writable)?);
    Ok(())
}

#[test]
fn two_pollers_can_wait_for_one_listener_except_on_windows() -> io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let copy = listener.try_clone()?;
    let pollers = [Poller::new()?, Poller::new()?];
    pollers[0].add(&listener, 1)?;
    let second = pollers[1].add(&copy, 2);
    if cfg!(windows) {
        assert_eq!(second.expect_err("a copy").kind(), ErrorKind::InvalidInput);
        return Ok(());
    }
    second?;
    let _client = TcpStream::connect(listener.local_addr()?)?;
    assert!(wait_for(&pollers[0], |event| event.token == 1 && event.is_readable)?);
    assert!(wait_for(&pollers[1], |event| event.token == 2 && event.is_readable)?);
    Ok(())
}

#[test]
fn the_reserved_token_is_refused() -> io::Result<()> {
    let poller = Poller::new()?;
    let (server, _client) = connect()?;
    let error = poller.add(&server, usize::MAX).expect_err("reserved");
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
    Ok(())
}

#[test]
fn a_wait_ends_when_the_time_is_over() -> io::Result<()> {
    let mut events = Events::with_capacity(1);
    for timeout in [Duration::ZERO, Duration::from_micros(1500), SHORT] {
        let poller = Poller::new()?;
        let start = Instant::now();
        poller.wait(&mut events, Some(timeout))?;
        assert!(start.elapsed() + TICK >= timeout);
        assert!(start.elapsed() < LONG);
        assert_eq!(events.iter().count(), 0);
    }
    Ok(())
}

#[test]
fn another_thread_can_end_a_wait() -> io::Result<()> {
    for timeout in [None, Some(Duration::MAX)] {
        let poller = Arc::new(Poller::new()?);
        let (sender, receiver) = mpsc::channel();
        let waiting = Arc::clone(&poller);
        // Nothing joins this thread, so a wait without an end fails the test instead of blocking it.
        thread::spawn(move || {
            let mut events = Events::with_capacity(8);
            let result = waiting.wait(&mut events, timeout);
            sender.send(result.map(|()| events.iter().count()))
        });
        assert!(receiver.recv_timeout(SHORT).is_err(), "it waits");
        poller.notify()?;
        let count = receiver.recv_timeout(LONG).expect("the wait ends")?;
        assert_eq!(count, 0);
    }
    Ok(())
}

#[test]
fn a_notification_ends_the_next_wait_once() -> io::Result<()> {
    let poller = Poller::new()?;
    let mut events = Events::with_capacity(8);
    for _ in 0..3 {
        poller.notify()?;
        poller.notify()?;
        let start = Instant::now();
        poller.wait(&mut events, Some(LONG))?;
        assert!(start.elapsed() < LONG);

        let start = Instant::now();
        poller.wait(&mut events, Some(SHORT))?;
        assert!(start.elapsed() + TICK >= SHORT);
    }
    Ok(())
}

#[test]
fn a_small_list_leaves_events_for_the_next_wait() -> io::Result<()> {
    let poller = Poller::new()?;
    let connections = [connect()?, connect()?, connect()?];
    for (token, (server, _)) in connections.iter().enumerate() {
        poller.add(server, token)?;
    }
    let mut events = Events::with_capacity(1);
    let mut tokens = Vec::new();
    for _ in 0..3 {
        poller.wait(&mut events, Some(LONG))?;
        assert_eq!(events.iter().count(), 1);
        tokens.extend(events.iter().map(|event| event.token));
    }
    tokens.sort_unstable();
    assert_eq!(tokens, [0, 1, 2]);
    Ok(())
}

#[test]
fn events_print_their_tokens() -> io::Result<()> {
    let poller = Poller::new()?;
    let (server, _client) = connect()?;
    poller.add(&server, 42)?;
    let mut events = Events::with_capacity(8);
    assert_eq!(format!("{events:?}"), "[]");
    poller.wait(&mut events, Some(LONG))?;
    assert!(format!("{events:?}").contains("token: 42"));
    Ok(())
}

#[test]
#[should_panic(expected = "the capacity must be greater than 0")]
fn a_list_needs_room() {
    Events::with_capacity(0);
}
