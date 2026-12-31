//! Tests bodies that a handler reads or produces over time.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

mod common;

use common::KeptLog;
use hokuchi::{
    App, AppOptions, BodyStream, Conditions, Context, Error, LogLevel, Method, ProxyHeaders,
    Request, Response, Result, Server, ServerOptions, Status, TrustedProxies, etag, pretty_json,
    request_id,
};
use hokuchi_runtime::block_on;
use std::{
    future::{pending, poll_fn},
    io::{self, ErrorKind, Read, Write},
    net::{Shutdown, SocketAddr, TcpStream},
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
    let count = write_until_blocked(client, data)?;
    assert!(count < data.len(), "the server reads all");
    Ok(())
}

/// Returns how much the client could send until nothing moved for a while. The buffers of the system take a part.
///
/// Windows takes a single write of any size at once, and a socket is of no use there after a write timeout.
fn write_until_blocked(client: &mut TcpStream, data: &[u8]) -> io::Result<usize> {
    client.set_nonblocking(true)?;
    let mut count = 0;
    let mut last = Instant::now();
    while count < data.len() && last.elapsed() < Duration::from_millis(500) {
        let end = data.len().min(count + 65_536);
        match client.write(&data[count..end]) {
            Ok(size) => {
                count += size;
                last = Instant::now();
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(1));
            }
            Err(error) => return Err(error),
        }
    }
    client.set_nonblocking(false)?;
    Ok(count)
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
    app.get("/own", async |_c| {
        let mut response = Response::new(Status::OK);
        response.stream = Some(BodyStream::new(async |_out| Err(Error::new("no luck"))));
        Ok(response)
    });
    let server = Server::bind(app, "127.0.0.1:0")?;
    let (address, handle) = (server.local_addr()?, server.handle());
    let server = thread::spawn(|| server.run());
    for path in ["/", "/own"] {
        let mut client = TcpStream::connect(address)?;
        write!(
            client,
            "GET {path} HTTP/1.1\r\nHost: a\r\nX-Request-ID: a-1\r\n\r\n"
        )?;
        let _ = io::read_to_string(client)?;
    }
    handle.stop();
    server.join().expect("no panic")?;
    let expected = [
        "info steps step request_id=a-1",
        "error hokuchi response body ended early cause=\"Gone\\n: secret\" request_id=a-1",
        "error hokuchi response body ended early cause=\"no luck\"",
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

fn post(address: SocketAddr, headers: &str) -> io::Result<TcpStream> {
    let mut client = TcpStream::connect(address)?;
    client.set_write_timeout(Some(Duration::from_millis(500)))?;
    client.set_read_timeout(Some(Duration::from_secs(5)))?;
    let head = format!("POST / HTTP/1.1\r\nHost: a\r\n{headers}\r\n");
    client.write_all(head.as_bytes())?;
    Ok(client)
}

/// Starts a server whose handler for `/` reads the body itself.
fn start_reader<F>(handler: impl Fn(Context) -> F + Send + Sync + 'static) -> io::Result<SocketAddr>
where
    F: Future<Output = Result> + Send + 'static,
{
    let mut app = App::new();
    app.stream_requests("/").post("/", handler);
    app.get("/", async |c| c.text("next"));
    start(app)
}

async fn count_bytes(mut c: Context) -> Result {
    let mut count = 0;
    while let Some(piece) = c.read().await? {
        count += piece.len();
    }
    c.text(format!("{count} bytes"))
}

#[test]
fn a_streamed_request_has_no_limit() -> io::Result<()> {
    let mut client = post(start_reader(count_bytes)?, "Content-Length: 9000000\r\n")?;
    client.set_write_timeout(Some(Duration::from_secs(5)))?;
    client.write_all(&vec![b'x'; 9_000_000])?;
    read_until(&mut client, "\r\n\r\n9000000 bytes")?;
    client.write_all(b"GET / HTTP/1.1\r\nHost: a\r\n\r\n")?;
    read_until(&mut client, "\r\n\r\nnext")?;
    Ok(())
}

#[test]
fn the_end_of_the_chunks_can_come_alone() -> io::Result<()> {
    let address = start_reader(async |mut c| {
        // The answer to the first piece tells the client that the handler has read it.
        let first = c.read().await?.unwrap_or_default().len();
        let mut body = c.take_stream().expect("a stream");
        c.stream(async move |mut out| {
            out.write(format!("{first} bytes")).await?;
            while let Some(piece) = body.next().await {
                out.write(piece?).await?;
            }
            out.write("end").await
        })
    })?;
    let mut client = post(address, "Transfer-Encoding: chunked\r\n")?;
    client.write_all(b"3\r\none\r\n")?;
    read_until(&mut client, "3 bytes\r\n")?;
    client.write_all(b"0\r\n\r\n")?;
    read_until(&mut client, "\r\nend\r\n0\r\n\r\n")?;
    Ok(())
}

#[test]
fn a_client_waits_until_the_handler_reads() -> io::Result<()> {
    let may_read = Arc::new(AtomicBool::new(false));
    let may_read_too = Arc::clone(&may_read);
    let address = start_reader(move |mut c| {
        let may_read = Arc::clone(&may_read_too);
        async move {
            assert!(!c.read().await?.unwrap_or_default().is_empty());
            while !may_read.load(Ordering::Relaxed) {
                pause(PAUSE).await;
            }
            count_bytes(c).await
        }
    })?;
    let mut client = post(address, "Content-Length: 100000000\r\n")?;
    let data = vec![b'x'; 100_000_000];
    let sent = write_until_blocked(&mut client, &data)?;
    assert!(sent < data.len());
    may_read.store(true, Ordering::Relaxed);
    client.write_all(&data[sent..])?;
    read_until(&mut client, " bytes")?;
    Ok(())
}

#[test]
fn a_client_gets_the_status_100_when_the_handler_reads() -> io::Result<()> {
    let address = start_reader(async |c| {
        if c.request().headers.get("authorization").is_none() {
            return c.text("refused");
        }
        count_bytes(c).await
    })?;
    let expect = "Expect: 100-continue\r\nContent-Length: 3\r\n";
    let answer = io::read_to_string(post(address, expect)?)?;
    assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");
    assert!(answer.contains("\r\nconnection: close\r\n"), "{answer}");

    let mut client = post(address, &format!("{expect}Authorization: a\r\n"))?;
    let answer = read_until(&mut client, "\r\n\r\n")?;
    assert_eq!(answer, "HTTP/1.1 100 Continue\r\n\r\n");
    client.write_all(b"one")?;
    let answer = read_until(&mut client, "\r\n\r\n3 bytes")?;
    assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");

    // A body that is here already needs no permission.
    let mut client = TcpStream::connect(address)?;
    client.write_all(
        format!("POST / HTTP/1.1\r\nHost: a\r\nAuthorization: a\r\n{expect}\r\none").as_bytes(),
    )?;
    let answer = read_until(&mut client, "\r\n\r\n3 bytes")?;
    assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");
    Ok(())
}

#[test]
fn a_refused_body_that_is_here_does_not_end_the_connection() -> io::Result<()> {
    let mut client = TcpStream::connect(start_reader(async |c| c.text("refused"))?)?;
    client.write_all(
        b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 3\r\n\r\noneGET / HTTP/1.1\r\nHost: a\r\n\r\n",
    )?;
    read_until(&mut client, "\r\n\r\nrefused")?;
    read_until(&mut client, "\r\n\r\nnext")?;

    let address = start_reader(async |c| c.stream(async |mut out| out.write("refused").await))?;
    let mut client = TcpStream::connect(address)?;
    client.write_all(
        b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 3\r\n\r\noneGET / HTTP/1.1\r\nHost: a\r\n\r\n",
    )?;
    read_until(&mut client, "\r\n\r\n7\r\nrefused\r\n0\r\n\r\n")?;
    read_until(&mut client, "\r\n\r\nnext")?;
    Ok(())
}

#[test]
fn a_slow_client_gets_an_error_and_a_slow_handler_does_not() -> io::Result<()> {
    let mut app = App::new();
    app.stream_requests("/").post("/", async |mut c| {
        c.read().await?;
        pause(14 * PAUSE).await;
        count_bytes(c).await
    });
    let server = Server::bind(app, "127.0.0.1:0")?;
    let options = ServerOptions {
        body_time: 10 * PAUSE,
        ..ServerOptions::default()
    };
    let server = server.with_options(options);
    let address = server.local_addr()?;
    thread::spawn(|| server.run());
    let mut client = post(address, "Content-Length: 6\r\n")?;
    client.write_all(b"one")?;
    let answer = io::read_to_string(client)?;
    assert!(answer.starts_with("HTTP/1.1 408 "), "{answer}");
    assert!(answer.ends_with("\r\n\r\n408 Request Timeout"), "{answer}");

    let mut client = post(address, "Content-Length: 6\r\n")?;
    client.write_all(b"one")?;
    // The time only counts while the handler reads, which it does 14 pauses after the first part.
    thread::sleep(15 * PAUSE);
    client.write_all(b"two")?;
    read_until(&mut client, "\r\n\r\n3 bytes")?;
    Ok(())
}

#[test]
fn a_producer_can_read_the_request() -> io::Result<()> {
    let address = start_reader(async |mut c| {
        let Some(mut body) = c.take_stream() else {
            return c.text("no stream");
        };
        c.stream(async move |mut out| {
            while let Some(piece) = body.next().await {
                out.write(piece?.to_ascii_uppercase()).await?;
            }
            out.write("!").await
        })
    })?;
    let mut client = post(address, "Expect: 100-continue\r\nContent-Length: 6\r\n")?;
    let head = read_until(&mut client, "\r\n\r\n")?;
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
    client.write_all(b"one")?;
    read_until(&mut client, "ONE\r\n")?;
    client.write_all(b"two")?;
    assert_eq!(
        io::read_to_string(client)?,
        "3\r\nTWO\r\n1\r\n!\r\n0\r\n\r\n"
    );
    // The producer ends with the body.
    let mut client = post(address, "Content-Length: 6\r\n")?;
    client.write_all(b"one")?;
    read_until(&mut client, "ONE\r\n")?;
    client.shutdown(Shutdown::Write)?;
    assert_eq!(io::read_to_string(client)?, "");
    Ok(())
}

#[test]
fn a_slow_producer_takes_no_time_from_the_client() -> io::Result<()> {
    let mut app = App::new();
    app.stream_requests("/").post("/", async |mut c| {
        let Some(mut body) = c.take_stream() else {
            return c.text("no stream");
        };
        c.stream(async move |mut out| {
            while let Some(piece) = body.next().await {
                let piece = piece?;
                pause(12 * PAUSE).await;
                out.write("working").await?;
                pause(12 * PAUSE).await;
                out.write(piece).await?;
            }
            Ok(())
        })
    });
    let options = ServerOptions {
        body_time: 18 * PAUSE,
        ..ServerOptions::default()
    };
    let server = Server::bind(app, "127.0.0.1:0")?.with_options(options);
    let address = server.local_addr()?;
    thread::spawn(|| server.run());
    let mut client = post(address, "Content-Length: 6\r\n")?;
    // The time starts when the server waits for the body. Most of it is for a busy computer.
    thread::sleep(PAUSE);
    client.write_all(b"one")?;
    read_until(&mut client, "one\r\n")?;
    thread::sleep(2 * PAUSE);
    client.write_all(b"two")?;
    let answer = io::read_to_string(client)?;
    assert!(answer.ends_with("two\r\n0\r\n\r\n"), "{answer}");
    Ok(())
}

#[test]
fn a_reader_gets_an_error_after_the_answer() -> io::Result<()> {
    let (sender, receiver) = mpsc::channel();
    let address = start_reader(move |mut c| {
        let sender = sender.clone();
        let body = c.take_stream();
        thread::spawn(move || {
            thread::sleep(PAUSE);
            let next = block_on(body.expect("a stream").next()).expect("a runtime");
            let _ = sender.send(next.expect("no end").map_err(|error| error.to_string()));
        });
        async move { c.text("done") }
    })?;
    read_until(&mut post(address, "Content-Length: 6\r\n")?, "done")?;
    let result = receiver.recv_timeout(Duration::from_secs(5));
    let error = result.expect("a result").unwrap_err();
    assert_eq!(error, "the server has stopped to read the request body");
    Ok(())
}

#[test]
fn a_request_in_memory_can_have_a_stream() -> io::Result<()> {
    let mut app = App::new();
    app.post("/count", count_bytes);
    app.post("/:limit", async |mut c| {
        let limit = c.param("limit").unwrap_or_default().parse()?;
        c.collect(limit).await?;
        c.text(String::from_utf8_lossy(&c.request().body))
    });
    let ask = |path, is_stream| {
        let mut request = Request::new(Method::Post, path).expect("valid");
        request.body = b"one,two".to_vec();
        if is_stream {
            request.body.clear();
            request.stream = Some(BodyStream::new(async |mut out| {
                out.write("one,").await?;
                out.write("two").await
            }));
        }
        let response = block_on(app.request(request)).expect("a runtime");
        (
            response.status.code(),
            String::from_utf8_lossy(&response.body).into_owned(),
        )
    };
    for is_stream in [false, true] {
        assert_eq!(ask("/count", is_stream), (200, "7 bytes".into()));
        assert_eq!(ask("/7", is_stream), (200, "one,two".into()));
        assert_eq!(ask("/6", is_stream), (413, "413 Content Too Large".into()));
    }
    Ok(())
}

#[test]
fn mounted_apps_keep_their_streamed_paths() -> io::Result<()> {
    let mut files = App::new();
    files.stream_requests("/files/:name");
    let mut tenant = App::new();
    tenant.stream_requests("/");
    let mut app = App::with_options(AppOptions {
        strict: false,
        base_path: "/api".into(),
        ..AppOptions::default()
    });
    app.route("/v1", files).host("files.example.com", tenant);
    app.all("/*", async |c| {
        let is_streamed = c.request().stream.is_some();
        c.text(format!("{is_streamed};"))
    });
    let address = start(app)?;
    for (path, host, is_streamed) in [
        ("/api/v1/files/a", "a", true),
        ("/api/v1/files/a/", "a", true),
        ("/api/v1/files", "a", false),
        ("/api", "files.example.com", true),
        ("/api", "a", false),
    ] {
        let mut client = TcpStream::connect(address)?;
        let head = format!("POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Length: 1\r\n\r\nx");
        client.write_all(head.as_bytes())?;
        read_until(&mut client, &format!("\r\n\r\n{is_streamed};"))?;
    }
    Ok(())
}

#[test]
fn the_host_from_a_proxy_decides_whether_a_path_is_streamed() -> io::Result<()> {
    let mut files = App::new();
    files.stream_requests("/");
    let mut app = App::with_options(AppOptions {
        trusted_proxies: Some(TrustedProxies {
            ranges: vec!["127.0.0.1".parse().expect("a valid range")],
            unix: false,
            headers: ProxyHeaders::Forwarded,
        }),
        ..AppOptions::default()
    });
    app.host("files.example.com", files);
    app.post("/", async |c| {
        let is_streamed = c.request().stream.is_some();
        c.text(format!("{is_streamed};"))
    });
    let address = start(app)?;
    for (host, forwarded, is_streamed) in [
        ("a", "files.example.com", true),
        ("files.example.com", "a", false),
    ] {
        let mut client = TcpStream::connect(address)?;
        let head = format!(
            "POST / HTTP/1.1\r\nHost: {host}\r\nForwarded: host={forwarded}\r\nContent-Length: 1\r\n\r\nx"
        );
        client.write_all(head.as_bytes())?;
        read_until(&mut client, &format!("\r\n\r\n{is_streamed};"))?;
    }
    Ok(())
}
