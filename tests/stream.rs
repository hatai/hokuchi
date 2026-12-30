//! Tests response bodies that a handler produces over time.
#![cfg(any(target_os = "linux", target_os = "macos"))]

mod common;

use common::KeptLog;
use hokuchi::{
    App, Conditions, Context, Error, LogLevel, Method, Request, Response, Result, Server, Status,
    etag, pretty_json, request_id,
};
use hokuchi_runtime::block_on;
use std::{
    future::{pending, poll_fn},
    io::{self, ErrorKind, Read, Write},
    net::{SocketAddr, TcpStream},
    pin::pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    task::Poll,
    thread,
    time::{Duration, Instant},
};

const PAUSE: Duration = Duration::from_millis(50);

/// Waits on a thread of its own, because a handler cannot use the timers of the runtime.
async fn pause(time: Duration) {
    let end = Instant::now() + time;
    poll_fn(|context| {
        let time = end.saturating_duration_since(Instant::now());
        if time.is_zero() {
            return Poll::Ready(());
        }
        let waker = context.waker().clone();
        thread::spawn(move || {
            thread::sleep(time);
            waker.wake();
        });
        Poll::Pending
    })
    .await;
}

/// Reports the end of a producer.
struct Guard(Sender<()>);

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

/// Returns the response of an app with only this handler.
fn respond<F>(handler: impl Fn(Context) -> F + Send + Sync + 'static) -> Response
where
    F: Future<Output = Result> + Send + 'static,
{
    let mut app = App::new();
    app.get("/", handler);
    let request = Request::new(Method::Get, "/").expect("valid");
    block_on(app.request(request)).expect("a runtime")
}

fn start(app: App) -> io::Result<SocketAddr> {
    let server = Server::bind(app, "127.0.0.1:0")?;
    let address = server.local_addr()?;
    thread::spawn(|| server.run());
    Ok(address)
}

fn ask(address: SocketAddr) -> io::Result<TcpStream> {
    let mut client = TcpStream::connect(address)?;
    client.set_read_timeout(Some(Duration::from_secs(5)))?;
    client.write_all(b"GET / HTTP/1.1\r\nHost: a\r\n\r\n")?;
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

#[test]
fn a_stream_gives_one_piece_after_the_other() -> io::Result<()> {
    let response = respond(async |c| {
        c.stream(async |mut out| {
            out.write("one").await?;
            pause(PAUSE).await;
            out.write("two").await
        })
    });
    assert_eq!(response.body, b"");
    let mut stream = response.stream.expect("a stream");
    block_on(async {
        for piece in ["one", "two"] {
            let found = stream.next().await.expect("a piece").expect("no error");
            assert_eq!(found, piece.as_bytes());
        }
        assert!(stream.next().await.is_none());
        assert!(stream.next().await.is_none());
    })
}

#[test]
fn an_error_comes_after_the_pieces() -> io::Result<()> {
    let fail = async |c: Context| {
        c.stream(async |mut out| {
            out.write("one").await?;
            Err(Error::new("no reason"))
        })
    };
    let mut stream = respond(fail).stream.expect("a stream");
    block_on(async {
        assert_eq!(
            stream.next().await.expect("a piece").expect("no error"),
            b"one"
        );
        let error = stream
            .next()
            .await
            .expect("an error")
            .expect_err("an error");
        assert_eq!(error.to_string(), "no reason");
        assert!(stream.next().await.is_none());
    })?;
    let error = block_on(respond(fail).collect(3))?.expect_err("an error");
    assert_eq!(error.to_string(), "no reason");
    Ok(())
}

#[test]
fn a_piece_comes_before_the_end_also_if_the_producer_does_not_wait_for_it() -> io::Result<()> {
    for reason in [None, Some("no reason")] {
        let response = respond(move |c| {
            let response = c.stream(async move |mut out| {
                let mut write = pin!(out.write("one"));
                poll_fn(|context| Poll::Ready(write.as_mut().poll(context).is_ready())).await;
                reason.map_or(Ok(()), |reason| Err(Error::new(reason)))
            });
            async { response }
        });
        let mut stream = response.stream.expect("a stream");
        block_on(async {
            let piece = stream.next().await.expect("a piece").expect("no error");
            assert_eq!(piece, b"one");
            let end = stream.next().await.map(|end| end.expect_err("an error"));
            assert_eq!(end.map(|error| error.to_string()).as_deref(), reason);
            assert!(stream.next().await.is_none());
        })?;
    }
    Ok(())
}

#[test]
fn collect_has_a_limit() -> io::Result<()> {
    let hello = || {
        respond(async |c| {
            let mut response = c.stream(async |mut out| {
                out.write("lo").await?;
                out.write("!!!").await
            })?;
            response.body = b"Hel".to_vec();
            Ok(response)
        })
    };
    assert_eq!(block_on(hello().collect(8))?.expect("short"), b"Hello!!!");
    assert!(block_on(hello().collect(7))?.is_err());
    let endless = respond(async |c| {
        c.stream(async |mut out| {
            loop {
                out.write("x").await?;
            }
        })
    });
    assert!(block_on(endless.collect(7))?.is_err());
    assert_eq!(
        block_on(Response::text("Hello").collect(5))?.expect("short"),
        b"Hello"
    );
    assert!(block_on(Response::text("Hello").collect(4))?.is_err());
    Ok(())
}

#[test]
fn a_clone_reads_from_the_same_stream() -> io::Result<()> {
    let hello = || respond(async |c| c.stream(async |mut out| out.write("Hello").await));
    let response = hello();
    let clone = response.clone();
    assert!(clone == response && response != hello());
    assert_eq!(block_on(clone.collect(5))?.expect("short"), b"Hello");
    assert_eq!(block_on(response.collect(5))?.expect("short"), b"");
    Ok(())
}

#[test]
fn another_thread_can_write_until_nobody_reads() -> io::Result<()> {
    let (sender, receiver) = mpsc::channel();
    let mut app = App::new();
    app.get("/", move |c| {
        let sender = sender.clone();
        let response = c.stream(async move |mut out| {
            thread::spawn(move || {
                block_on(async {
                    pause(PAUSE).await;
                    let mut count = 0;
                    while out.write("x").await.is_ok() {
                        count += 1;
                    }
                    sender.send(count).expect("a receiver");
                })
            });
            pending().await
        });
        async { response }
    });
    let request = Request::new(Method::Get, "/").expect("valid");
    let mut stream = block_on(app.request(request))?.stream.expect("a stream");
    for _ in 0..3 {
        assert_eq!(
            block_on(stream.next())?
                .expect("a piece")
                .expect("no error"),
            b"x"
        );
    }
    drop(stream);
    // The writer may not have noticed yet that the third piece is gone.
    let count = receiver.recv().expect("a number");
    assert!((2..=3).contains(&count), "{count}");
    Ok(())
}

#[test]
fn etag_leaves_a_stream_alone() {
    let mut app = App::new();
    app.middleware("*", etag);
    app.get("/", async |c| {
        c.stream(async |mut out| out.write("Hello").await)
    });
    let request = Request::new(Method::Get, "/").expect("valid");
    let response = block_on(app.request(request)).expect("a runtime");
    assert!(response.headers.get("etag").is_none() && response.stream.is_some());
}

#[test]
fn pretty_json_leaves_a_stream_alone() {
    let mut app = App::new();
    app.middleware("*", pretty_json).get("/", async |c| {
        let mut response = c.stream(async |mut out| out.write("[2]").await)?;
        response.headers.set("content-type", "application/json")?;
        response.body = b"[1]".to_vec();
        Ok(response)
    });
    let request = Request::new(Method::Get, "/?pretty").expect("valid");
    let response = block_on(app.request(request)).expect("a runtime");
    assert_eq!(response.body, b"[1]");
}

#[test]
fn a_status_without_a_body_has_no_stream() {
    let response = respond(async |mut c| {
        c.status(Status::NO_CONTENT);
        c.stream(async |mut out| out.write("Hello").await)
    });
    assert!(response.stream.is_none());

    // A server without an `App` can still have such a response.
    let mut response = respond(async |c| c.stream(async |_| Ok(())));
    response.status = Status::NO_CONTENT;
    let mut out = Vec::new();
    assert!(response.encode(Method::Get, true, None, &mut out));
    assert_eq!(out, b"HTTP/1.1 204 No Content\r\n\r\n");
}

#[test]
fn the_types_have_a_debug_form() {
    let response = respond(async |c| {
        c.stream(async |mut out| {
            let form = format!("{out:?}");
            out.write(form).await
        })
    });
    assert!(format!("{response:?}").contains("BodyStream { .. }"));
    let body = block_on(response.collect(100)).expect("a runtime");
    assert_eq!(body.expect("short"), b"BodyWriter { .. }");
}

#[test]
fn a_piece_goes_out_while_the_producer_waits() -> io::Result<()> {
    let may_end = Arc::new(AtomicBool::new(false));
    let may_end_too = Arc::clone(&may_end);
    let mut app = App::new();
    app.get("/", move |c| {
        let may_end = Arc::clone(&may_end_too);
        let response = c.stream(async move |mut out| {
            out.write("one").await?;
            while !may_end.load(Ordering::Relaxed) {
                pause(PAUSE).await;
            }
            out.write("two").await
        });
        async { response }
    });
    let mut client = ask(start(app)?)?;
    read_until(&mut client, "one\r\n")?;
    // The next requests can already come. Their answers wait for the end of the body.
    client.write_all(b"GET /missing HTTP/1.1\r\nHost: a\r\n\r\nGET /missing HTTP/1.1\r\n")?;
    thread::sleep(PAUSE);
    client.write_all(b"Host: a\r\n\r\n")?;
    may_end.store(true, Ordering::Relaxed);
    assert_eq!(
        read_until(&mut client, "0\r\n\r\n")?,
        "3\r\ntwo\r\n0\r\n\r\n"
    );
    for _ in 0..2 {
        assert!(read_until(&mut client, "404 Not Found\r\n")?.starts_with("HTTP/1.1 "));
        read_until(&mut client, "\r\n\r\n404 Not Found")?;
    }
    Ok(())
}

#[test]
fn a_client_that_leaves_ends_the_producer() -> io::Result<()> {
    let (address, end) = start_endless()?;
    for next_request in ["", "GET /missing HTTP/1.1\r\nHost: a\r\n\r\n"] {
        let mut client = ask(address)?;
        read_until(&mut client, "one\r\n")?;
        client.write_all(next_request.as_bytes())?;
        assert!(end.recv_timeout(PAUSE).is_err());
        drop(client);
        end.recv_timeout(Duration::from_secs(5)).expect("the end");
    }
    Ok(())
}

#[test]
fn the_server_does_not_collect_requests_during_a_stream() -> io::Result<()> {
    let (address, _end) = start_endless()?;
    assert_blocks(&mut ask(address)?, &vec![b'x'; 100_000_000])
}

#[test]
fn the_server_does_not_collect_more_requests_with_each_stream() -> io::Result<()> {
    let mut app = App::new();
    app.get("/", |c| {
        let response = c.stream(async |mut out| {
            out.write("one").await?;
            pause(Duration::from_millis(1)).await;
            out.write("two").await
        });
        async { response }
    });
    let requests = b"GET / HTTP/1.1\r\nHost: a\r\n\r\n".repeat(1_000_000);
    assert_blocks(&mut ask(start(app)?)?, &requests)
}

/// Checks that the server stops to read from the client.
fn assert_blocks(client: &mut TcpStream, data: &[u8]) -> io::Result<()> {
    client.set_write_timeout(Some(Duration::from_millis(500)))?;
    // The buffers of the system take a part of it.
    let kind = client
        .write_all(data)
        .expect_err("the server does not read all")
        .kind();
    assert!(matches!(kind, ErrorKind::WouldBlock | ErrorKind::TimedOut));
    Ok(())
}

/// Starts a server whose only response never ends. The receiver gets the end of each producer.
fn start_endless() -> io::Result<(SocketAddr, Receiver<()>)> {
    let (sender, receiver) = mpsc::channel();
    let mut app = App::new();
    app.get("/", move |c| {
        let guard = Guard(sender.clone());
        let response = c.stream(async move |mut out| {
            let _guard = guard;
            out.write("one").await?;
            pending().await
        });
        async { response }
    });
    Ok((start(app)?, receiver))
}

/// The producer never waits for anything but the server.
#[test]
fn a_piece_goes_out_before_the_producer_computes_the_next_one() -> io::Result<()> {
    let (sender, receiver) = mpsc::channel::<()>();
    let receiver = Arc::new(Mutex::new(receiver));
    let mut app = App::new();
    app.get("/", move |c| {
        let receiver = Arc::clone(&receiver);
        let response = c.stream(async move |mut out| {
            for piece in ["one", "two", "three"] {
                out.write(piece).await?;
                let next = receiver.lock().expect("no panic");
                next.recv_timeout(Duration::from_secs(5))?;
            }
            Ok(())
        });
        async { response }
    });
    let mut client = ask(start(app)?)?;
    for piece in ["one", "two", "three"] {
        read_until(&mut client, piece)?;
        sender.send(()).expect("the producer");
    }
    read_until(&mut client, "0\r\n\r\n")?;
    Ok(())
}

#[test]
fn a_slow_client_slows_the_producer_down() -> io::Result<()> {
    let (sender, receiver) = mpsc::channel();
    let count = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&count);
    let mut app = App::new();
    app.get("/", move |c| {
        let guard = Guard(sender.clone());
        let counter = Arc::clone(&counter);
        let response = c.stream(async move |mut out| {
            let _guard = guard;
            loop {
                out.write(vec![b'x'; 100_000]).await?;
                counter.fetch_add(1, Ordering::Relaxed);
            }
        });
        async { response }
    });
    let mut client = ask(start(app)?)?;
    read_until(&mut client, "\r\n\r\n")?;
    // The buffers of the system fill up, and then nothing moves any more.
    let mut before = 0;
    loop {
        thread::sleep(2 * PAUSE);
        let now = count.load(Ordering::Relaxed);
        if now == before {
            break;
        }
        before = now;
    }
    assert!(before < 1_000, "{before} pieces are on their way");
    io::copy(&mut (&mut client).take(20_000_000), &mut io::sink())?;
    assert!(count.load(Ordering::Relaxed) > before);
    drop(client);
    receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("the end");
    Ok(())
}

#[test]
fn a_panic_of_the_producer_cuts_only_its_response() -> io::Result<()> {
    let mut app = App::new();
    app.get("/", async |c| {
        c.stream(async |mut out| {
            out.write("one").await?;
            pause(PAUSE).await;
            panic!("a producer panics on purpose")
        })
    });
    let address = start(app)?;
    for _ in 0..2 {
        let answer = io::read_to_string(ask(address)?)?;
        assert!(answer.ends_with("\r\n\r\n3\r\none\r\n"), "{answer}");
    }
    Ok(())
}

#[test]
fn the_log_gets_the_records_of_a_stream() -> io::Result<()> {
    let log = KeptLog::default();
    let mut app = App::new();
    app.log_to(log.clone());
    app.middleware("*", request_id);
    app.get("/", async |c| {
        let log = c.log_handle();
        c.stream(async move |mut out| {
            log.log(LogLevel::Info, "steps", "step", &[]);
            out.write("one").await?;
            Err(Error::http(Status::BAD_REQUEST, "Gone\n").with_cause(io::Error::other("secret")))
        })
    });
    let server = Server::bind(app, "127.0.0.1:0")?;
    let (address, handle) = (server.local_addr()?, server.handle());
    let server = thread::spawn(|| server.run());
    let mut client = TcpStream::connect(address)?;
    client.write_all(b"GET / HTTP/1.1\r\nHost: a\r\nX-Request-ID: a-1\r\n\r\n")?;
    let _ = io::read_to_string(client)?;
    handle.stop();
    server.join().expect("no panic")?;
    let expected = [
        "info steps step request_id=a-1",
        "error hokuchi response body ended early cause=\"Gone\\n: secret\" request_id=a-1",
    ];
    assert_eq!(log.take(), expected);
    Ok(())
}

#[test]
fn a_response_that_the_client_has_already_has_no_stream() {
    let mut request = Request::new(Method::Get, "/").expect("a valid target");
    request.headers.set("if-none-match", "*").expect("valid");
    let conditions = Conditions::of(&request);
    let mut app = App::new();
    app.get("/", async |c| {
        c.stream(async |mut out| out.write("one").await)
    });
    let response = block_on(app.request(Request::new(Method::Get, "/").expect("valid")));
    let response = conditions.apply(response.expect("a runtime"));
    assert_eq!(response.status, Status::NOT_MODIFIED);
    assert_eq!(response.stream, None);
}

#[test]
fn a_failed_stream_has_no_last_chunk() -> io::Result<()> {
    let mut app = App::new();
    app.get("/", async |c| {
        c.stream(async |mut out| {
            out.write("one").await?;
            Err(Error::http(Status::BAD_REQUEST, "Gone\n").with_cause(io::Error::other("secret")))
        })
    });
    let answer = io::read_to_string(ask(start(app)?)?)?;
    assert!(answer.ends_with("\r\n\r\n3\r\none\r\n"), "{answer}");
    let mut app = App::new();
    app.get("/", async |c| {
        c.stream(async |_out| Err(Error::new("no luck")))
    });
    let answer = io::read_to_string(ask(start(app)?)?)?;
    assert!(answer.ends_with("\r\n\r\n"), "{answer}");
    Ok(())
}
