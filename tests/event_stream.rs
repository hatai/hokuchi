//! Tests how a server sends the events of `Context::stream_events`.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

use hokuchi::{App, Context, Result, Server, ServerOptions, SseEvent};
use hokuchi_runtime::{Receiver, channel, sleep};
use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    sync::{
        Mutex,
        mpsc::{self, Sender},
    },
    thread,
    time::Duration,
};

/// How long the server waits before a comment.
const COMMENT_TIME: Duration = Duration::from_millis(30);
/// A producer that waits so long would get a comment. On a busy machine it can miss one, so a test that expects a comment has to read it before the producer goes on.
const LONG: Duration = Duration::from_millis(300);

/// Starts a server with only this handler.
fn start<F>(handler: impl Fn(Context) -> F + Send + Sync + 'static) -> io::Result<SocketAddr>
where
    F: Future<Output = Result> + Send + 'static,
{
    let mut app = App::new();
    app.get("/", handler);
    let server = Server::bind(app, "127.0.0.1:0")?.with_options(ServerOptions {
        comment_time: COMMENT_TIME,
        ..ServerOptions::default()
    });
    let address = server.local_addr()?;
    thread::spawn(|| server.run());
    Ok(address)
}

/// Sends a request, and reads until the end of the headers.
fn ask(address: SocketAddr, version: &str) -> io::Result<TcpStream> {
    let mut client = TcpStream::connect(address)?;
    client.set_read_timeout(Some(Duration::from_secs(5)))?;
    write!(
        client,
        "GET / HTTP/{version}\r\nHost: a\r\nConnection: close\r\n\r\n"
    )?;
    read_until(&mut client, "\r\n\r\n")?;
    Ok(client)
}

/// Reads until the answer has this text.
fn read_until(client: &mut TcpStream, text: &str) -> io::Result<String> {
    let mut answer = Vec::new();
    while !answer.ends_with(text.as_bytes()) {
        let mut byte = [0];
        client.read_exact(&mut byte)?;
        answer.push(byte[0]);
    }
    Ok(String::from_utf8_lossy(&answer).into_owned())
}

/// Lets the handler of the only request take the receiver.
fn once(receiver: Receiver<()>) -> impl Fn() -> Receiver<()> + Send + Sync + 'static {
    let receiver = Mutex::new(Some(receiver));
    move || {
        let mut receiver = receiver.lock().expect("no panic");
        receiver.take().expect("one request")
    }
}

/// Returns the whole body that a server sends.
fn body_of<F>(
    version: &str,
    handler: impl Fn(Context) -> F + Send + Sync + 'static,
) -> io::Result<String>
where
    F: Future<Output = Result> + Send + 'static,
{
    io::read_to_string(ask(start(handler)?, version)?)
}

#[test]
fn a_silent_producer_gets_comments_until_its_next_event() -> io::Result<()> {
    let (go_on, may_go_on) = channel(1);
    let may_go_on = once(may_go_on);
    let address = start(move |c| {
        let mut may_go_on = may_go_on();
        let response = c.stream_events(async move |mut out| {
            may_go_on.recv().await;
            out.write_event(&SseEvent::new("one")).await?;
            may_go_on.recv().await;
            out.write_event(&SseEvent::new("two")).await
        });
        async { response }
    })?;
    let mut client = ask(address, "1.1")?;
    for (event, end) in [("one", ""), ("two", "0\r\n\r\n")] {
        assert_eq!(
            read_until(&mut client, ":\n\r\n2\r\n:\n\r\n")?,
            "2\r\n:\n\r\n2\r\n:\n\r\n"
        );
        go_on.try_send(()).expect("room");
        let expected = format!("b\r\ndata: {event}\n\n\r\n{end}");
        let rest = read_until(&mut client, &expected)?;
        // More comments can be on their way.
        assert_eq!(rest.replace("2\r\n:\n\r\n", ""), expected);
    }
    Ok(())
}

#[test]
fn a_comment_comes_only_between_two_lines() -> io::Result<()> {
    let (go_on, may_go_on) = channel(1);
    let may_go_on = once(may_go_on);
    let address = start(move |c| {
        let mut may_go_on = may_go_on();
        let response = c.stream_events(async move |mut out| {
            out.write("data: one").await?;
            sleep(LONG).await;
            out.write("\n").await?;
            may_go_on.recv().await;
            out.write("data: two\r").await?;
            sleep(LONG).await;
            out.write("\n\n").await
        });
        async { response }
    })?;
    let mut client = ask(address, "1.0")?;
    assert_eq!(read_until(&mut client, ":\n")?, "data: one\n:\n");
    go_on.try_send(()).expect("room");
    let rest = io::read_to_string(client)?;
    // More comments can be on their way.
    assert_eq!(rest.trim_start_matches(":\n"), "data: two\r\n\n");
    Ok(())
}

#[test]
fn a_comment_waits_for_the_end_of_the_line_that_starts_the_body() -> io::Result<()> {
    let body = body_of("1.0", async |c| {
        let mut response = c.stream_events(async |mut out| {
            sleep(LONG).await;
            out.write("\n").await
        })?;
        response.body = "data: one".into();
        Ok(response)
    })?;
    assert_eq!(body, "data: one\n");

    let address = start(async |c| {
        let mut response = c.stream_events(async |_out| std::future::pending().await)?;
        response.body = "retry: 1\n".into();
        Ok(response)
    })?;
    let mut client = ask(address, "1.0")?;
    assert_eq!(read_until(&mut client, ":\n")?, "retry: 1\n:\n");
    Ok(())
}

#[test]
fn other_bodies_get_no_comments() -> io::Result<()> {
    let body = body_of("1.0", async |c| {
        c.stream(async |mut out| {
            sleep(LONG).await;
            out.write("one").await
        })
    })?;
    assert_eq!(body, "one");
    let body = body_of("1.1", async |c| {
        let mut response = c.stream_events(async |mut out| {
            sleep(LONG).await;
            out.write_event(&SseEvent::new("one")).await
        })?;
        response.headers.set("content-length", "11")?;
        Ok(response)
    })?;
    assert_eq!(body, "data: one\n\n");
    Ok(())
}

/// Reports the end of a producer.
struct Guard(Sender<()>);

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

#[test]
fn a_client_that_leaves_ends_the_producer() -> io::Result<()> {
    let (sender, receiver) = mpsc::channel();
    let address = start(move |c| {
        let guard = Guard(sender.clone());
        let response = c.stream_events(async move |_out| {
            let _guard = guard;
            std::future::pending().await
        });
        async { response }
    })?;
    let mut client = ask(address, "1.1")?;
    read_until(&mut client, ":\n\r\n")?;
    assert!(receiver.try_recv().is_err());
    drop(client);
    receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("the end");
    Ok(())
}
