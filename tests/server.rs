//! Tests the server through real connections.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

mod common;

use common::{columns, escape, unescape};
use hokuchi::{
    App, AppOptions, Context, Error, HttpDate, ProxyHeaders, Remote, Server, Status,
    TrustedProxies, serve,
};
use std::{
    collections::HashMap,
    io::{self, ErrorKind, Read, Write},
    net::{Shutdown, SocketAddr, TcpStream},
    process::Command,
    sync::{Mutex, mpsc},
    thread,
    time::{Duration, SystemTime},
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
    // The producers write no chunk that is empty, and end in different ways.
    app.get("/stream", async |c| {
        let mut response = c.stream(async |mut out| {
            out.write("one,").await?;
            out.write("").await?;
            out.write("sixteen letters.").await
        })?;
        response.body = b"zero,".to_vec();
        Ok(response)
    });
    app.get("/length/:length", async |c| {
        let mut response = c.stream(async |mut out| {
            out.write("one").await?;
            out.write(",two").await
        })?;
        let length = c.param("length").unwrap_or_default();
        response.headers.set("content-length", length.as_bytes())?;
        Ok(response)
    });
    app.get("/stream/fail", async |c| {
        c.stream(async |mut out| {
            out.write("one").await?;
            Err(Error::new("no reason"))
        })
    });
    app.get("/stream/304", async |mut c| {
        c.status(Status::NOT_MODIFIED);
        c.stream(async |mut out| out.write("one").await)
    });
    app.stream_requests("/read/*");
    app.all("/read", async |mut c| {
        let mut count = 0;
        while let Some(piece) = c.read().await? {
            count += piece.len();
        }
        let headers = &c.request().headers;
        let is_chunked = headers.get("transfer-encoding").is_some();
        c.text(format!("{is_chunked},{count}"))
    });
    app.post("/read/refused", async |c| c.text("No"));
    app.post("/read/collected", async |mut c| {
        c.collect(5).await?;
        let body = String::from_utf8(c.take_body())?;
        c.text(body)
    });
    app.get("/panic", async |_| panic!("a handler panics on purpose"));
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

/// Escapes an answer, and replaces each date that is about now by `{date}`.
fn hide_dates(answer: &[u8]) -> String {
    let answer = escape(answer);
    let mut parts = answer.split("\\r\\ndate: ");
    let mut hidden = parts.next().unwrap_or("").to_owned();
    for part in parts {
        let (date, rest) = part.split_at(29);
        let seconds = HttpDate::parse(date).expect("a date").unix_seconds();
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds.unsigned_abs());
        let age = time.elapsed().expect("a time before now");
        assert!(age < Duration::from_secs(10), "{answer}");
        hidden += "\\r\\ndate: {date}";
        hidden += rest;
    }
    hidden
}

#[test]
fn shared_server_exchange_cases() -> io::Result<()> {
    let address = start()?;
    for line in include_str!("../cases/server_exchanges.tsv").lines() {
        let [request, response] = columns(line);
        let request = unescape(request);
        assert_eq!(
            hide_dates(&exchange(address, [&request[..]])?),
            response,
            "{line}"
        );
        assert_eq!(
            hide_dates(&exchange(address, request.chunks(1))?),
            response,
            "{line}"
        );
    }
    Ok(())
}

#[test]
fn shared_curl_cases() -> io::Result<()> {
    let url = format!("http://{}", start()?);
    let nowhere = if cfg!(windows) { "NUL" } else { "/dev/null" };
    for line in include_str!("../cases/curl.tsv").lines() {
        let [arguments, expected] = columns(line);
        let output = Command::new("curl")
            .args(["--silent", "--show-error", "--max-time", "5"])
            .args(
                arguments
                    .replace("{url}", &url)
                    .replace("/dev/null", nowhere)
                    .split(' '),
            )
            .output()?;
        assert!(output.status.success(), "{line}: {output:?}");
        assert_eq!(hide_dates(&output.stdout), expected, "{line}: {output:?}");
    }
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
    let is_closed = (0..2000).any(|_| {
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
fn a_large_answer_does_not_wait_for_the_next_one() -> io::Result<()> {
    let (sender, receiver) = mpsc::channel();
    let receiver = Mutex::new(receiver);
    let mut app = App::new();
    app.get("/large", async |c| c.text("x".repeat(100_000)));
    app.get("/wait", move |c: Context| {
        let received = receiver
            .lock()
            .is_ok_and(|receiver| receiver.recv_timeout(Duration::from_secs(5)).is_ok());
        async move { c.text(format!("{received}")) }
    });
    let server = Server::bind(app, "127.0.0.1:0")?;
    let mut client = TcpStream::connect(server.local_addr()?)?;
    thread::spawn(|| server.run());
    client.write_all(
        b"GET /large HTTP/1.1\r\nHost: a\r\n\r\nGET /wait HTTP/1.1\r\nHost: a\r\n\r\n",
    )?;
    client.shutdown(Shutdown::Write)?;
    client.read_exact(&mut [0; 100_000])?;
    let _ = sender.send(());
    let answer = io::read_to_string(client)?;
    assert!(answer.ends_with("\r\n\r\ntrue"), "{answer}");
    Ok(())
}

#[test]
fn the_threads_share_the_connections() -> io::Result<()> {
    let address = start()?;
    let threads = thread::available_parallelism()?.get();
    let mut counts = HashMap::new();
    for _ in 0..threads * 2 {
        let request = b"GET /thread HTTP/1.1\r\nHost: a\r\n\r\n";
        // The second can change between two answers of one thread.
        let answer = hide_dates(&exchange(address, [&request[..]])?);
        *counts.entry(answer).or_insert(0) += 1;
    }
    assert_eq!(counts.into_values().collect::<Vec<_>>(), vec![2; threads]);
    Ok(())
}

#[test]
fn a_handler_that_panics_ends_only_its_request() -> io::Result<()> {
    let address = start()?;
    let request = b"GET / HTTP/1.1\r\nHost: a\r\n\r\nGET /panic HTTP/1.1\r\nHost: a\r\n\r\nGET / HTTP/1.1\r\nHost: a\r\n\r\n";
    let answer = hide_dates(&exchange(address, [&request[..]])?);
    let bodies: Vec<_> = answer
        .split("HTTP/1.1 ")
        .skip(1)
        .map(|part| part.rsplit(r"\r\n").next().unwrap_or(""))
        .collect();
    assert_eq!(bodies, ["Hello", "500 Internal Server Error", "Hello"]);
    Ok(())
}

#[test]
fn a_used_address_is_an_error() -> io::Result<()> {
    let address = start()?;
    let error = serve(App::new(), address).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AddrInUse);
    Ok(())
}

#[cfg(unix)]
mod unix_sockets {
    use super::*;
    use std::os::unix::{
        fs::symlink,
        net::{UnixListener, UnixStream},
    };
    use std::{
        env, fs,
        path::{Path, PathBuf},
        process,
    };

    /// A new directory for sockets. Its end removes it.
    struct Directory(PathBuf);

    impl Directory {
        fn new(name: &str) -> io::Result<Self> {
            let path = env::temp_dir().join(format!("hokuchi-{name}-{}", process::id()));
            fs::create_dir(&path)?;
            Ok(Self(path))
        }
    }

    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn hello_at(path: &Path) -> io::Result<Server> {
        let mut app = App::new();
        app.get("/", async |c| c.text("Hello"));
        Server::bind_unix(app, path)
    }

    fn get_at(path: &Path) -> io::Result<String> {
        let mut client = UnixStream::connect(path)?;
        client.write_all(b"GET / HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n")?;
        io::read_to_string(client)
    }

    #[test]
    fn a_server_answers_at_a_unix_socket_and_replaces_only_an_unused_one() -> io::Result<()> {
        let directory = Directory::new("socket")?;
        let path = directory.0.join("app.sock");
        // The first round finds no file, and the second one the socket of the first server.
        for _ in 0..2 {
            let server = hello_at(&path)?;
            let error = server.local_addr().expect_err("no address");
            assert_eq!(error.kind(), ErrorKind::Unsupported);
            let handle = server.handle();
            let running = thread::spawn(|| server.run());
            assert!(get_at(&path)?.ends_with("\r\n\r\nHello"));

            let error = hello_at(&path).err().expect("the first server is there");
            assert_eq!(error.kind(), ErrorKind::AddrInUse);
            assert!(get_at(&path)?.ends_with("\r\n\r\nHello"));
            handle.stop();
            running.join().expect("no panic")?;
            assert!(path.exists());
        }
        Ok(())
    }

    #[test]
    fn a_handler_knows_that_its_client_uses_a_unix_socket() -> io::Result<()> {
        let directory = Directory::new("remote")?;
        let path = directory.0.join("app.sock");
        let server = Server::bind_unix(remote_app(), &path)?;
        let handle = server.handle();
        let running = thread::spawn(|| server.run());
        let answer = get_at(&path)?;
        assert!(answer.ends_with("\r\n\r\nSome(Unix)"), "{answer}");
        handle.stop();
        running.join().expect("no panic")
    }

    #[test]
    fn a_unix_socket_replaces_no_other_file() -> io::Result<()> {
        let directory = Directory::new("file")?;
        let file = directory.0.join("file");
        fs::write(&file, "text")?;
        let socket = directory.0.join("socket");
        drop(UnixListener::bind(&socket)?);
        let link = directory.0.join("link");
        symlink(&socket, &link)?;
        for path in [&file, &link, &directory.0] {
            let error = hello_at(path).err().expect("another file is there");
            assert_eq!(error.kind(), ErrorKind::AddrInUse, "{path:?}");
        }
        assert_eq!(fs::read_to_string(&file)?, "text");
        assert!(link.is_symlink());

        let error = hello_at(&directory.0.join("missing/socket")).err();
        assert_eq!(error.map(|error| error.kind()), Some(ErrorKind::NotFound));
        let error = hello_at(Path::new("")).err();
        assert_eq!(
            error.map(|error| error.kind()),
            Some(ErrorKind::InvalidInput)
        );
        Ok(())
    }
}

/// Windows has no limit for open files, and no program that sends a signal. A test of the runtime sends one there.
#[cfg(unix)]
mod processes {
    use super::*;
    use std::{
        env,
        fs::File,
        io::{BufRead, BufReader, Seek},
        iter,
        process::Stdio,
        time::Instant,
    };

    /// Runs this test alone in a new process that can open few files, and returns whether this is that process.
    fn is_alone_with_few_files(test: &str) -> io::Result<bool> {
        const ALONE: &str = "HOKUCHI_TEST_WITH_FEW_FILES";
        if env::var_os(ALONE).is_some() {
            return Ok(true);
        }
        let output = Command::new("sh")
            .args([
                "-c",
                r#"ulimit -n 512 && exec "$0" --exact "$1" --nocapture"#,
            ])
            .arg(env::current_exe()?)
            .arg(test)
            .env(ALONE, "1")
            .output()?;
        // Without a test of this name, the process would succeed too.
        let has_run = String::from_utf8_lossy(&output.stdout).contains("1 passed");
        assert!(output.status.success() && has_run, "{output:?}");
        Ok(false)
    }

    /// Tells how much time of the processors this process has used. Only Linux tells it without a new file, so
    /// it is always 0 on macOS.
    struct ProcessorTime(Option<File>);

    impl ProcessorTime {
        fn new() -> io::Result<Self> {
            let file = cfg!(target_os = "linux").then(|| File::open("/proc/self/stat"));
            file.transpose().map(Self)
        }

        /// Returns the time in ticks of 10 milliseconds.
        fn read(&mut self) -> io::Result<u64> {
            let Some(file) = &mut self.0 else {
                return Ok(0);
            };
            file.rewind()?;
            let stat = io::read_to_string(file)?;
            // The name of the program is in parentheses, and can hold spaces.
            let fields = stat.rsplit(')').next().unwrap_or("").split_whitespace();
            Ok(fields.skip(11).take(2).flat_map(str::parse::<u64>).sum())
        }
    }

    #[test]
    fn a_server_goes_on_after_a_time_without_free_file_descriptors() -> io::Result<()> {
        if !is_alone_with_few_files(
            "processes::a_server_goes_on_after_a_time_without_free_file_descriptors",
        )? {
            return Ok(());
        }
        let address = start()?;
        let request = b"GET / HTTP/1.1\r\nHost: a\r\n\r\n";
        assert!(exchange(address, [&request[..]])?.ends_with(b"Hello"));
        let mut processor_time = ProcessorTime::new()?;
        let mut files: Vec<_> = iter::from_fn(|| File::open("/dev/null").ok()).collect();
        // The client takes the only free descriptor, so the server gets none.
        files.pop();
        let mut client = TcpStream::connect(address)?;
        let before = processor_time.read()?;
        thread::sleep(Duration::from_millis(500));
        let used = processor_time.read()? - before;
        // A server that tries again without a pause needs all of the 50 ticks.
        assert!(used < 25, "{used}");
        drop(files);
        // On Linux, the client has waited for the server. macOS has closed its connection.
        if cfg!(target_os = "linux") {
            client.write_all(request)?;
            client.shutdown(Shutdown::Write)?;
            assert!(io::read_to_string(client)?.ends_with("Hello"));
        }
        assert!(exchange(address, [&request[..]])?.ends_with(b"Hello"));
        Ok(())
    }

    /// Prints its port, and runs until a signal stops it.
    #[test]
    #[ignore = "only the next test runs it, in a process of its own"]
    fn server_until_signal() -> io::Result<()> {
        let mut app = App::new();
        app.get("/", async |c| c.text("Hello"));
        let server = Server::bind(app, "127.0.0.1:0")?;
        println!("\nport {}", server.local_addr()?.port());
        server.run_until_signal()
    }

    #[test]
    fn a_signal_lets_the_server_finish_its_requests() -> io::Result<()> {
        let mut server = Command::new(env::current_exe()?)
            .args([
                "--exact",
                "processes::server_until_signal",
                "--ignored",
                "--nocapture",
            ])
            .stdout(Stdio::piped())
            .spawn()?;
        let output = BufReader::new(server.stdout.take().expect("a pipe"));
        let mut lines = output.lines().map_while(Result::ok);
        let port = lines.find_map(|line| line.strip_prefix("port ")?.parse::<u16>().ok());
        let address = ("127.0.0.1", port.expect("a port"));
        let mut client = TcpStream::connect(address)?;
        client.write_all(b"GET / HTTP/1.1\r\nHost: a\r\n\r\nGET / HT")?;
        // The first answer shows that the server runs.
        client.read_exact(&mut [0; 1])?;
        Command::new("kill").arg(server.id().to_string()).status()?;
        let start = Instant::now();
        // The server stops to listen at the signal.
        while TcpStream::connect(address).is_ok() {
            assert!(start.elapsed() < Duration::from_secs(5), "no stop");
            thread::sleep(Duration::from_millis(1));
        }
        // Its other threads notice the stop at about the same time.
        thread::sleep(Duration::from_millis(100));
        client.write_all(b"TP/1.1\r\nHost: a\r\n\r\n")?;
        let answer = io::read_to_string(client)?;
        assert!(answer.contains("\r\nconnection: close\r\n"), "{answer}");
        assert!(answer.ends_with("\r\n\r\nHello"), "{answer}");
        assert!(server.wait()?.success());
        Ok(())
    }
}

/// Creates an app that answers with the other side of the connection, in a handler and after an error.
fn remote_app() -> App {
    fn answer(c: &Context) -> hokuchi::Result {
        c.text(format!("{:?}", c.request().remote))
    }
    let mut app = App::new();
    app.get("/", async |c| answer(&c));
    app.get("/error", async |_| Err(Error::new("no reason")));
    app.on_error(async |_, c| answer(&c));
    app
}

#[test]
fn a_handler_gets_the_address_of_its_client() -> io::Result<()> {
    let server = Server::bind(remote_app(), "127.0.0.1:0")?;
    let address = server.local_addr()?;
    let handle = server.handle();
    let running = thread::spawn(|| server.run());
    // The clients are open at the same time, so each one has a port of its own.
    let clients = [TcpStream::connect(address)?, TcpStream::connect(address)?];
    for mut client in clients {
        let expected = format!("{:?}", Some(Remote::Tcp(client.local_addr()?)));
        client.write_all(
            b"GET / HTTP/1.1\r\nHost: a\r\n\r\nGET /error HTTP/1.1\r\nHost: a\r\n\r\n",
        )?;
        client.shutdown(Shutdown::Write)?;
        let answers = io::read_to_string(client)?;
        assert_eq!(answers.matches(&expected).count(), 2, "{answers}");
    }
    handle.stop();
    running.join().expect("no panic")
}

fn client_behind_proxy(trust: bool) -> App {
    let mut app = App::with_options(AppOptions {
        trusted_proxies: trust.then_some(TrustedProxies {
            ranges: vec!["127.0.0.1".parse().expect("a valid range")],
            unix: false,
            headers: ProxyHeaders::XForwarded {
                proto: false,
                host: false,
            },
        }),
        ..AppOptions::default()
    });
    app.get("/", async |c| {
        let client = c.request().client_ip();
        c.text(client.map_or("-".into(), |client| client.to_string()))
    });
    app
}

fn ask_client(address: SocketAddr, extra: &str) -> io::Result<String> {
    let mut client = TcpStream::connect(address)?;
    client.set_read_timeout(Some(Duration::from_secs(5)))?;
    let request = format!("GET / HTTP/1.1\r\nHost: a\r\n{extra}Connection: close\r\n\r\n");
    client.write_all(request.as_bytes())?;
    io::read_to_string(client)
}

#[test]
fn a_handler_gets_the_client_that_a_trusted_proxy_names() -> io::Result<()> {
    let server = Server::bind(client_behind_proxy(true), "127.0.0.1:0")?;
    let address = server.local_addr()?;
    let handle = server.handle();
    let running = thread::spawn(|| server.run());
    let from_proxy = ask_client(address, "X-Forwarded-For: 192.0.2.7\r\n")?;
    let spoofed = ask_client(address, "X-Forwarded-For: unknown\r\n")?;
    handle.stop();
    running.join().expect("no panic")?;
    assert!(from_proxy.ends_with("192.0.2.7"), "{from_proxy}");
    assert!(spoofed.ends_with('-'), "{spoofed}");
    Ok(())
}

#[test]
fn a_client_cannot_choose_its_address_without_a_trusted_proxy() -> io::Result<()> {
    let server = Server::bind(client_behind_proxy(false), "127.0.0.1:0")?;
    let address = server.local_addr()?;
    let handle = server.handle();
    let running = thread::spawn(|| server.run());
    let answer = ask_client(address, "X-Forwarded-For: 192.0.2.7\r\n")?;
    handle.stop();
    running.join().expect("no panic")?;
    assert!(answer.ends_with("127.0.0.1"), "{answer}");
    Ok(())
}
