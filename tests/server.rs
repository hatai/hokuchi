//! Tests the server through real connections.
#![cfg(any(target_os = "linux", target_os = "macos"))]

mod common;

use common::{columns, escape, unescape};
use raden::{App, Error, Server, serve};
use std::{
    collections::HashMap,
    io::{self, ErrorKind, Read, Write},
    net::{Shutdown, SocketAddr, TcpStream},
    process::Command,
    thread,
    time::Duration,
};

/// Starts a server that runs until the end of the test.
fn start() -> io::Result<SocketAddr> {
    let mut app = App::new();
    app.get("/", async |c| c.text("Hello"));
    app.post("/echo", async |mut c| {
        let body = String::from_utf8_lossy(&c.take_body()).into_owned();
        c.text(body)
    });
    app.get("/fail", async |_| Err(Error::new("no reason")));
    app.get("/last", async |c| {
        let mut response = c.text("Bye")?;
        response.headers.set("connection", "close")?;
        Ok(response)
    });
    app.get("/large", async |c| c.text("x".repeat(3_000_000)));
    app.get("/thread", async |c| {
        c.text(format!("{:?}", thread::current().id()))
    });
    let server = Server::bind(app, "127.0.0.1:0")?;
    let address = server.local_addr()?;
    thread::spawn(|| server.run());
    Ok(address)
}

/// Sends the parts one after the other, and returns everything that the server answers.
fn exchange<'a>(
    address: SocketAddr,
    parts: impl IntoIterator<Item = &'a [u8]>,
) -> io::Result<Vec<u8>> {
    let mut client = TcpStream::connect(address)?;
    client.set_nodelay(true)?;
    for part in parts {
        // The server can close the connection before the end of the request.
        if client.write_all(part).is_err() {
            break;
        }
    }
    let _ = client.shutdown(Shutdown::Write);
    let mut answer = Vec::new();
    client.read_to_end(&mut answer)?;
    Ok(answer)
}

#[test]
fn shared_server_exchange_cases() -> io::Result<()> {
    let address = start()?;
    for line in include_str!("../cases/server_exchanges.tsv").lines() {
        let [request, response] = columns(line);
        let request = unescape(request);
        assert_eq!(
            escape(&exchange(address, [&request[..]])?),
            response,
            "{line}"
        );
        assert_eq!(
            escape(&exchange(address, request.chunks(1))?),
            response,
            "{line}"
        );
    }
    Ok(())
}

#[test]
fn curl_gets_the_answers() -> io::Result<()> {
    let address = start()?;
    let curl = |arguments: &[&str], path: &str| {
        let mut command = Command::new("curl");
        command.args(["--silent", "--show-error", "--max-time", "5"]);
        let output = command
            .args(arguments)
            .arg(format!("http://{address}{path}"))
            .output()?;
        assert!(output.status.success(), "{output:?}");
        io::Result::Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    };
    assert_eq!(curl(&[], "/")?, "Hello");
    assert_eq!(curl(&["--http1.0"], "/")?, "Hello");
    assert_eq!(curl(&["--data", "a=1"], "/echo")?, "a=1");
    assert_eq!(
        curl(
            &["--data", "a=1", "--header", "transfer-encoding: chunked"],
            "/echo"
        )?,
        "a=1"
    );
    assert_eq!(
        curl(
            &["--data", "a=1", "--header", "expect: 100-continue"],
            "/echo"
        )?,
        "a=1"
    );
    assert_eq!(curl(&[], "/large")?.len(), 3_000_000);
    let head = curl(&["--head"], "/")?;
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
    assert!(head.contains("\r\ncontent-length: 5\r\n"), "{head}");
    let status = [
        "--output",
        "/dev/null",
        "--write-out",
        "%{http_code} %{num_connects}\n",
    ];
    assert_eq!(curl(&status, "/missing")?, "404 1\n");
    // The second request uses the connection of the first one.
    let both = curl(
        &[
            &status[..],
            &[&format!("http://{address}/"), "--output", "/dev/null"],
        ]
        .concat(),
        "/fail",
    )?;
    assert_eq!(both, "200 1\n500 0\n");
    Ok(())
}

#[test]
fn a_client_can_wait_for_the_status_100() -> io::Result<()> {
    let mut client = TcpStream::connect(start()?)?;
    client.write_all(
        b"POST /echo HTTP/1.1\r\nHost: a\r\nExpect: 100-continue\r\nContent-Length: 2\r\n\r\n",
    )?;
    let expected = b"HTTP/1.1 100 Continue\r\n\r\n";
    let mut answer = [0; 25];
    client.read_exact(&mut answer)?;
    assert_eq!(&answer, expected);
    client.write_all(b"hi")?;
    client.shutdown(Shutdown::Write)?;
    let answer = io::read_to_string(client)?;
    assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");
    assert!(answer.ends_with("\r\n\r\nhi"), "{answer}");
    Ok(())
}

#[test]
fn a_refused_request_gets_its_answer_while_it_still_sends() -> io::Result<()> {
    let mut client = TcpStream::connect(start()?)?;
    client.write_all(b"POST /echo HTTP/1.1\r\nHost: a\r\nContent-Length: 9000000\r\n\r\n")?;
    for _ in 0..100 {
        client.write_all(&[b'x'; 10_000])?;
        thread::sleep(Duration::from_millis(1));
    }
    // The server waits for the end of the client, so it does not close first.
    client.shutdown(Shutdown::Write)?;
    let answer = io::read_to_string(client)?;
    assert!(
        answer.starts_with("HTTP/1.1 413 Content Too Large\r\n"),
        "{answer}"
    );
    assert!(
        answer.ends_with("\r\n\r\n413 Content Too Large"),
        "{answer}"
    );
    Ok(())
}

#[test]
fn a_client_that_never_closes_does_not_keep_the_connection() -> io::Result<()> {
    let mut client = TcpStream::connect(start()?)?;
    client.write_all(b"GET /last HTTP/1.1\r\nHost: a\r\n\r\n")?;
    let mut answer = String::new();
    client.read_to_string(&mut answer)?;
    assert!(
        answer.ends_with("\r\nconnection: close\r\n\r\nBye"),
        "{answer}"
    );
    // The end of reading comes at once, but the server closes both directions only later.
    thread::sleep(Duration::from_millis(2500));
    let is_closed = (0..100).any(|_| {
        thread::sleep(Duration::from_millis(1));
        client.write_all(b"x").is_err()
    });
    assert!(is_closed);
    Ok(())
}

#[test]
fn many_large_answers_to_one_client_arrive_in_order() -> io::Result<()> {
    let request =
        b"GET /large HTTP/1.1\r\nHost: a\r\n\r\nGET / HTTP/1.1\r\nHost: a\r\n\r\n".repeat(3);
    let answer = String::from_utf8_lossy(&exchange(start()?, [&request[..]])?).into_owned();
    let bodies = answer.split("HTTP/1.1 200 OK\r\n").skip(1);
    let sizes: Vec<_> = bodies
        .map(|part| part.split("\r\n\r\n").nth(1).unwrap_or("").len())
        .collect();
    assert_eq!(sizes, [3_000_000, 5, 3_000_000, 5, 3_000_000, 5]);
    Ok(())
}

#[test]
fn the_threads_share_the_connections() -> io::Result<()> {
    let address = start()?;
    let threads = thread::available_parallelism()?.get();
    let mut counts = HashMap::new();
    for _ in 0..threads * 2 {
        let request = b"GET /thread HTTP/1.1\r\nHost: a\r\n\r\n";
        *counts
            .entry(exchange(address, [&request[..]])?)
            .or_insert(0) += 1;
    }
    assert_eq!(counts.into_values().collect::<Vec<_>>(), vec![2; threads]);
    Ok(())
}

#[test]
fn a_used_address_is_an_error() -> io::Result<()> {
    let address = start()?;
    let error = serve(App::new(), address).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AddrInUse);
    Ok(())
}
