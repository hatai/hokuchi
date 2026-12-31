//! Compares `WSAPoll` with the notifications of the poller. It runs once in CI, and is not for `main`.
#![cfg(windows)]

use hokuchi_runtime::{Events, Poller};
use std::{
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    os::windows::io::{AsRawSocket, RawSocket},
    time::Instant,
};

#[repr(C)]
struct PollFd {
    socket: RawSocket,
    events: i16,
    found: i16,
}

#[link(name = "ws2_32", kind = "raw-dylib")]
unsafe extern "system" {
    fn WSAPoll(sockets: *mut PollFd, count: u32, timeout: i32) -> i32;
}

const ROUNDS: u32 = 5_000;

#[test]
#[ignore = "takes too long for each run"]
fn compare() -> io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let mut clients = Vec::new();
    let mut servers = Vec::new();
    for count in [1, 100, 1_000, 4_000] {
        while servers.len() < count {
            clients.push(TcpStream::connect(listener.local_addr()?)?);
            let (server, _) = listener.accept()?;
            server.set_nodelay(true)?;
            server.set_nonblocking(true)?;
            servers.push(server);
        }
        let client = &mut clients[count / 2];
        client.set_nodelay(true)?;
        let mut byte = [0; 1];

        let mut list: Vec<PollFd> = servers
            .iter()
            .map(|server| PollFd {
                socket: server.as_raw_socket(),
                events: 0x100,
                found: 0,
            })
            .collect();
        let start = Instant::now();
        for _ in 0..ROUNDS {
            client.write_all(b"a")?;
            // SAFETY: The list is valid for the call.
            let found = unsafe { WSAPoll(list.as_mut_ptr(), list.len() as u32, -1) };
            assert_eq!(found, 1);
            let index = list.iter().position(|entry| entry.found != 0).expect("one");
            (&servers[index]).read_exact(&mut byte)?;
        }
        let poll = start.elapsed() / ROUNDS;

        let poller = Poller::new()?;
        for (token, server) in servers.iter().enumerate() {
            poller.add(server, token)?;
        }
        let mut events = Events::with_capacity(1024);
        // The first events say that each socket is writable.
        for server in &servers {
            let error = (&*server).read(&mut byte).expect_err("no data");
            assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        }
        while {
            poller.wait(&mut events, Some(std::time::Duration::from_millis(50)))?;
            events.iter().next().is_some()
        } {}
        let start = Instant::now();
        for _ in 0..ROUNDS {
            client.write_all(b"a")?;
            let mut is_read = false;
            while !is_read {
                poller.wait(&mut events, None)?;
                for event in events.iter().filter(|event| event.is_readable) {
                    let mut server = &servers[event.token];
                    server.read_exact(&mut byte)?;
                    is_read = true;
                    let error = server.read(&mut byte).expect_err("no more data");
                    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
                }
            }
        }
        let notifications = start.elapsed() / ROUNDS;
        for server in &servers {
            poller.remove(server)?;
        }
        println!("COMPARE {count} connections: WSAPoll {poll:?}, notifications {notifications:?}");
    }
    Ok(())
}
