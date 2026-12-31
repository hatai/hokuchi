//! Tests `TcpListener` and `TcpStream`.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

use hokuchi_runtime::{TcpListener, TcpStream, block_on, sleep, spawn, timeout};
use std::{
    cell::Cell,
    future::{pending, poll_fn},
    io::{self, ErrorKind, Read, Write},
    net::{self, Shutdown},
    pin::pin,
    rc::Rc,
    task::Poll,
    thread,
    time::{Duration, Instant},
};

const SHORT: Duration = Duration::from_millis(50);

fn listen() -> io::Result<TcpListener> {
    TcpListener::bind(([127, 0, 0, 1], 0).into())
}

/// Returns the two sides of a connection.
async fn connect() -> io::Result<(TcpStream, net::TcpStream)> {
    let listener = listen()?;
    let client = net::TcpStream::connect(listener.local_addr()?)?;
    let (server, address) = listener.accept().await?;
    assert_eq!(address, client.local_addr()?);
    Ok((server, client))
}

/// Repeats an attempt until it succeeds or fails. A client or its data can take a moment to arrive even on one
/// machine, for example on macOS.
fn retry<T>(mut attempt: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let start = Instant::now();
    loop {
        match attempt() {
            Err(error)
                if error.kind() == ErrorKind::WouldBlock
                    && start.elapsed() < Duration::from_secs(5) =>
            {
                thread::sleep(Duration::from_millis(1));
            }
            result => return result,
        }
    }
}

/// Reads until the other side ends its data.
async fn read_all(stream: &TcpStream) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        match stream.read(&mut buffer).await? {
            0 => return Ok(data),
            count => data.extend_from_slice(&buffer[..count]),
        }
    }
}

/// A task that is ready at all times.
async fn stay_busy() {
    poll_fn(|context| {
        context.waker().wake_by_ref();
        Poll::Pending
    })
    .await
}

#[test]
fn an_attempt_does_not_wait() -> io::Result<()> {
    block_on(async {
        let listener = listen()?;
        let error = listener.try_accept_std().expect_err("no client");
        assert_eq!(error.kind(), ErrorKind::WouldBlock);
        let mut client = net::TcpStream::connect(listener.local_addr()?)?;
        let (stream, address) = retry(|| listener.try_accept_std())?;
        assert_eq!(address, client.local_addr()?);
        assert!(stream.nodelay()?);

        let stream = TcpStream::from_std(stream)?;
        let mut buffer = [0; 8];
        let read = timeout(Duration::ZERO, stream.read(&mut buffer)).await;
        assert!(read.is_err());
        let error = stream.try_read(&mut buffer).expect_err("no data");
        assert_eq!(error.kind(), ErrorKind::WouldBlock);
        // The thread does not look for events, so only an attempt finds the data.
        client.write_all(b"hello")?;
        assert_eq!(retry(|| stream.try_read(&mut buffer))?, 5);
        assert_eq!(&buffer[..5], b"hello");
        Ok(())
    })?
}

#[test]
fn an_attempt_to_write_does_not_wait() -> io::Result<()> {
    block_on(async {
        let listener = listen()?;
        let mut client = net::TcpStream::connect(listener.local_addr()?)?;
        let (stream, _) = listener.accept().await?;
        let mut sent = 0;
        let pause = Duration::from_millis(20);
        let error = loop {
            while let Ok(count) = timeout(pause, stream.write(&[b'x'; 100_000])).await {
                sent += count?;
            }
            // The system can have room that it does not report, because it is only a small part of its buffer.
            match stream.try_write(&[b'x'; 100_000]) {
                Ok(count) => sent += count,
                Err(error) => break error,
            }
        };
        assert_eq!(error.kind(), ErrorKind::WouldBlock);
        // The thread does not look for events, so only an attempt finds the room.
        client.read_exact(&mut vec![0; sent / 2])?;
        assert_eq!(retry(|| stream.try_write(b"y"))?, 1);
        // Now the next write does not wait for an event.
        let write = timeout(Duration::ZERO, stream.write(b"z")).await;
        assert_eq!(write.expect("no wait")?, 1);
        drop(stream);
        assert!(io::read_to_string(client)?.ends_with("xyz"));
        Ok(())
    })?
}

#[test]
fn one_thread_serves_many_connections_at_once() -> io::Result<()> {
    const COUNT: usize = 100;
    block_on(async {
        let listener = listen()?;
        let address = listener.local_addr()?;
        let clients = thread::spawn(move || {
            let connect = |_| net::TcpStream::connect(address);
            let mut clients = (0..COUNT).map(connect).collect::<io::Result<Vec<_>>>()?;
            // The last connection speaks first.
            for (number, client) in clients.iter_mut().enumerate().rev() {
                client.write_all(number.to_string().as_bytes())?;
                client.shutdown(Shutdown::Write)?;
                assert_eq!(io::read_to_string(client)?, number.to_string());
            }
            io::Result::Ok(())
        });
        let mut tasks = Vec::new();
        for _ in 0..COUNT {
            let (stream, _) = listener.accept().await?;
            tasks.push(spawn(async move {
                let data = read_all(&stream).await?;
                stream.write_all(&data).await
            }));
        }
        for task in tasks {
            task.await?;
        }
        clients.join().expect("no panic")
    })?
}

#[test]
fn a_write_waits_for_a_slow_reader() -> io::Result<()> {
    // More than the buffers of the system hold.
    let data: Vec<u8> = (0..16_000_000_u32).map(|index| index as u8).collect();
    let received = block_on(async {
        let (server, mut client) = connect().await?;
        let is_sent = Rc::new(Cell::new(false));
        let (copy, sent) = (data.clone(), Rc::clone(&is_sent));
        let writer = spawn(async move {
            // Windows takes a single write of any size at once.
            for piece in copy.chunks(100_000) {
                server.write_all(piece).await?;
            }
            sent.set(true);
            io::Result::Ok(())
        });
        // The thread is free while the write waits.
        sleep(SHORT).await;
        assert!(!is_sent.get());
        let reader = thread::spawn(move || {
            let mut received = Vec::new();
            client.read_to_end(&mut received)?;
            io::Result::Ok(received)
        });
        writer.await?;
        reader.join().expect("no panic")
    })??;
    assert!(received == data);
    Ok(())
}

#[test]
fn one_side_can_end_its_data_first() -> io::Result<()> {
    block_on(async {
        let (server, mut client) = connect().await?;
        client.write_all(b"question")?;
        client.shutdown(Shutdown::Write)?;
        assert_eq!(read_all(&server).await?, b"question");
        assert_eq!(server.read(&mut [0]).await?, 0);
        server.write_all(b"answer").await?;
        server.shutdown(Shutdown::Write)?;
        assert_eq!(io::read_to_string(client)?, "answer");
        Ok(())
    })?
}

#[test]
fn a_reset_ends_a_waiting_read() -> io::Result<()> {
    block_on(async {
        let (server, client) = connect().await?;
        server.write_all(b"unread").await?;
        client.peek(&mut [0])?;
        let reader = spawn(async move {
            let read = server.read(&mut [0]).await;
            let write = server.write_all(b"late").await;
            (read, write)
        });
        sleep(SHORT).await;
        // A side that closes with unread data resets the connection.
        drop(client);
        let (read, write) = reader.await;
        assert_eq!(read.unwrap_err().kind(), ErrorKind::ConnectionReset);
        let kind = write.unwrap_err().kind();
        assert!([ErrorKind::BrokenPipe, ErrorKind::ConnectionReset].contains(&kind));
        Ok(())
    })?
}

#[test]
fn a_drop_closes_the_connection() -> io::Result<()> {
    block_on(async {
        let (server, client) = connect().await?;
        let reader = spawn(async move { server.read(&mut [0]).await });
        sleep(SHORT).await;
        drop(reader);
        assert_eq!(io::read_to_string(client)?, "");
        Ok(())
    })?
}

#[test]
fn a_read_that_is_dropped_loses_no_data() -> io::Result<()> {
    block_on(async {
        let (server, mut client) = connect().await?;
        assert!(timeout(SHORT, server.read(&mut [0])).await.is_err());
        client.write_all(b"data")?;
        client.shutdown(Shutdown::Write)?;
        assert_eq!(read_all(&server).await?, b"data");
        Ok(())
    })?
}

#[test]
fn two_tasks_can_wait_for_one_listener() -> io::Result<()> {
    block_on(async {
        let listener = Rc::new(listen()?);
        let accept = || {
            let listener = Rc::clone(&listener);
            spawn(async move { listener.accept().await.map(drop) })
        };
        let tasks = [accept(), accept()];
        sleep(SHORT).await;
        for task in tasks {
            net::TcpStream::connect(listener.local_addr()?)?;
            task.await?;
        }
        Ok(())
    })?
}

#[test]
fn a_task_that_is_always_ready_does_not_stop_the_sockets() -> io::Result<()> {
    block_on(async {
        let (server, mut client) = connect().await?;
        let _busy = spawn(stay_busy());
        let reader = spawn(async move { read_all(&server).await });
        sleep(SHORT).await;
        client.write_all(b"data")?;
        drop(client);
        assert_eq!(reader.await?, b"data");
        Ok(())
    })?
}

#[test]
fn a_socket_that_is_always_ready_does_not_stop_the_tasks() -> io::Result<()> {
    block_on(async {
        let (server, mut client) = connect().await?;
        client.write_all(&[0; 1000])?;
        client.shutdown(Shutdown::Write)?;
        let has_run = Rc::new(Cell::new(false));
        let other = Rc::clone(&has_run);
        let _other = spawn(async move { other.set(true) });
        // It never has to wait, because all the data is there.
        while server.read(&mut [0]).await? > 0 {}
        assert!(has_run.get());
        Ok(())
    })?
}

#[test]
fn a_socket_ends_with_its_block_on() -> io::Result<()> {
    let (server, _client) = block_on(connect())??;
    let error = block_on(server.read(&mut [0]))?.unwrap_err();
    assert_eq!(error.to_string(), "the block_on of the socket is over");
    Ok(())
}

#[test]
#[should_panic(expected = "a socket needs a block_on on this thread")]
fn a_socket_needs_an_executor() {
    let _ = listen();
}

#[test]
fn one_task_can_wait_for_one_listener_twice() -> io::Result<()> {
    block_on(async {
        let listener = listen()?;
        let address = listener.local_addr()?;
        let clients = spawn(async move {
            let mut clients = Vec::new();
            for _ in 0..2 {
                sleep(Duration::from_millis(30)).await;
                clients.push(net::TcpStream::connect(address)?);
            }
            io::Result::Ok(clients)
        });
        let mut both = pin!(async {
            listener.accept().await?;
            listener.accept().await
        });
        // It takes no connection, because the other future is polled first. Its end must not remove
        // the waker of the other one.
        let mut short = pin!(timeout(Duration::from_millis(45), listener.accept()));
        let mut is_over = false;
        let both = poll_fn(|context| {
            let both = both.as_mut().poll(context);
            if both.is_pending() && !is_over {
                is_over = short.as_mut().poll(context).is_ready();
            }
            both
        });
        // Without its waker, it would take the second connection only when this timer ends.
        let start = Instant::now();
        timeout(Duration::from_secs(3), both)
            .await
            .expect("the end")?;
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(clients.await?.len(), 2);
        Ok(())
    })?
}

#[test]
fn a_timeout_of_zero_still_reads_all_the_data_that_is_there() -> io::Result<()> {
    block_on(async {
        let (stream, mut client) = connect().await?;
        client.write_all(&[1; 1000])?;
        let mut buffer = [0];
        // Data can take a moment to arrive even on one machine, for example in WSL. The first read waits for it.
        let mut count = stream.read(&mut buffer).await?;
        while let Ok(result) = timeout(Duration::ZERO, stream.read(&mut buffer)).await {
            count += result?;
        }
        assert_eq!(count, 1000);
        Ok(())
    })?
}

#[test]
fn a_repeated_timeout_of_zero_lets_the_data_arrive() -> io::Result<()> {
    block_on(async {
        let (stream, mut client) = connect().await?;
        let writer = thread::spawn(move || {
            thread::sleep(SHORT);
            client.write_all(b"a").map(|()| client)
        });
        let mut buffer = [0];
        while timeout(Duration::ZERO, stream.read(&mut buffer))
            .await
            .is_err()
        {}
        assert_eq!(&buffer, b"a");
        writer.join().expect("no panic")?;
        Ok(())
    })?
}

#[test]
fn a_busy_socket_does_not_stop_the_timeouts_of_its_task() -> io::Result<()> {
    block_on(async {
        let (stream, mut client) = connect().await?;
        // It ends when the stream closes.
        thread::spawn(move || while client.write_all(&[0; 65536]).is_ok() {});
        let start = Instant::now();
        // One byte at a time, so that data is always there.
        let mut busy = pin!(async {
            let mut buffer = [0];
            while start.elapsed() < Duration::from_secs(3) {
                stream.read(&mut buffer).await?;
            }
            io::Result::Ok(())
        });
        let mut short = pin!(timeout(SHORT, pending::<()>()));
        let end = poll_fn(|context| {
            assert!(
                busy.as_mut().poll(context).is_pending(),
                "the timeout never ends"
            );
            short.as_mut().poll(context)
        });
        assert!(end.await.is_err());
        Ok(())
    })?
}
