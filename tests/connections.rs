//! Tests the limit on open connections.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

use hokuchi::{App, Server, ServerHandle, ServerOptions};
use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    thread::{self, JoinHandle},
    time::Duration,
};

const LONG: Duration = Duration::from_secs(5);

fn start(
    max_connections: usize,
) -> io::Result<(SocketAddr, ServerHandle, JoinHandle<io::Result<()>>)> {
    let mut app = App::new();
    app.get("/", async |c| c.text("Hello"));
    let server = Server::bind(app, "127.0.0.1:0")?.with_options(ServerOptions {
        max_connections,
        ..ServerOptions::default()
    });
    let (address, handle) = (server.local_addr()?, server.handle());
    Ok((address, handle, thread::spawn(|| server.run())))
}

/// Sends a request, and returns whether an answer comes within the time.
fn is_answered(client: &mut TcpStream, time: Duration) -> io::Result<bool> {
    client.write_all(b"GET / HTTP/1.1\r\nHost: a\r\n\r\n")?;
    client.set_read_timeout(Some(time))?;
    let count = client.peek(&mut [0]);
    client.set_read_timeout(Some(LONG))?;
    Ok(count.is_ok_and(|count| count > 0))
}

#[test]
fn new_clients_wait_at_the_limit_until_a_connection_ends() -> io::Result<()> {
    // The server also needs to count over all of its threads.
    let short = Duration::from_millis(300);
    let (address, handle, running) = start(2)?;
    let mut first = TcpStream::connect(address)?;
    let mut second = TcpStream::connect(address)?;
    assert!(is_answered(&mut first, LONG)? && is_answered(&mut second, LONG)?);
    let mut third = TcpStream::connect(address)?;
    assert!(!is_answered(&mut third, short)?);
    drop(first);
    third.read_exact(&mut [0; 20])?;

    // When the server stops, the clients that still wait get no answer.
    let mut fourth = TcpStream::connect(address)?;
    assert!(!is_answered(&mut fourth, short)?);
    handle.stop();
    assert!(!fourth.read(&mut [0]).is_ok_and(|count| count > 0));
    drop((second, third));
    running.join().expect("no panic")
}

#[test]
fn a_server_answers_at_least_one_client() -> io::Result<()> {
    let mut client = TcpStream::connect(start(0)?.0)?;
    assert!(is_answered(&mut client, LONG)?);
    Ok(())
}
