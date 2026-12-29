//! Sends requests to a server for a while, and measures how fast the answers come.
//!
//! `scripts/bench-load.mjs` runs this. The arguments are the address of the server, the number of
//! connections, and the seconds to measure. Each connection waits for its answer before it sends the
//! next request. The output has the number of answers in that time, then the 50th, the 99th and the
//! 99.9th percentile of the time for an answer, and the longest one, in nanoseconds.

use raden_runtime::{TcpStream, block_on, spawn};
use std::{
    env, io, net,
    num::NonZero,
    thread,
    time::{Duration, Instant},
};

const REQUEST: &[u8] =
    b"GET / HTTP/1.1\r\nHost: 127.0.0.1:3000\r\nUser-Agent: raden-load\r\nAccept: */*\r\n\r\n";

/// The time before the measurement, in which the server and the connections warm up.
const WARM_UP: Duration = Duration::from_millis(500);

fn main() -> io::Result<()> {
    // `cargo bench` adds `--bench` at the end.
    let arguments: Vec<_> = env::args().skip(1).collect();
    let [address, connections, seconds, ..] = &arguments[..] else {
        return Err(io::Error::other("usage: load ADDRESS CONNECTIONS SECONDS"));
    };
    let connections: usize = connections.parse().map_err(io::Error::other)?;
    let time = Duration::from_secs_f64(seconds.parse().map_err(io::Error::other)?);

    let threads = thread::available_parallelism().map_or(1, NonZero::get);
    let start = Instant::now() + WARM_UP;
    let end = start + time;
    let mut times = thread::scope(|scope| {
        let threads: Vec<_> = (0..threads)
            .map(|index| {
                // The first threads take one more if the connections do not divide evenly.
                let count = (connections + threads - 1 - index) / threads;
                scope.spawn(move || block_on(run(address, count, start, end))?)
            })
            .collect();
        let mut times = Vec::new();
        for thread in threads {
            times.extend(thread.join().expect("a thread without a panic")?);
        }
        io::Result::Ok(times)
    })?;
    if times.is_empty() {
        return Err(io::Error::other("no answer came in time"));
    }
    times.sort_unstable();
    let percentile = |per_mille: usize| times[(times.len() - 1) * per_mille / 1000];
    println!(
        "{} {} {} {} {}",
        times.len(),
        percentile(500),
        percentile(990),
        percentile(999),
        percentile(1000),
    );
    Ok(())
}

/// Returns the time of each answer that came between `start` and `end`.
async fn run(address: &str, count: usize, start: Instant, end: Instant) -> io::Result<Vec<u64>> {
    let mut tasks = Vec::new();
    for _ in 0..count {
        let stream = net::TcpStream::connect(address)?;
        stream.set_nodelay(true)?;
        let stream = TcpStream::from_std(stream)?;
        tasks.push(spawn(async move { load(&stream, start, end).await }));
    }
    let mut times = Vec::new();
    for task in tasks {
        times.extend(task.await?);
    }
    Ok(times)
}

async fn load(stream: &TcpStream, start: Instant, end: Instant) -> io::Result<Vec<u64>> {
    let mut buffer = [0; 4096];
    let mut times = Vec::new();
    let mut length = None;
    loop {
        let sent = Instant::now();
        stream.write_all(REQUEST).await?;
        let mut filled = 0;
        // All answers have the same length, so only the first one needs a look at its headers.
        while length.is_none_or(|length| filled < length) {
            let count = stream.read(&mut buffer[filled..]).await?;
            if count == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            filled += count;
            length = length.or_else(|| answer_length(&buffer[..filled]));
        }
        let received = Instant::now();
        if Some(filled) != length || !buffer.starts_with(b"HTTP/1.1 200 ") {
            return Err(io::Error::other("the server gave a wrong answer"));
        }
        if received >= end {
            return Ok(times);
        }
        if received >= start {
            let time = received - sent;
            times.push(time.as_nanos().try_into().unwrap_or(u64::MAX));
        }
    }
}

/// Returns the length of the whole answer when all headers are there.
fn answer_length(data: &[u8]) -> Option<usize> {
    let text = str::from_utf8(data).ok()?;
    let head = text.find("\r\n\r\n")? + 4;
    let body = text[..head]
        .lines()
        .filter_map(|line| line.split_once(": "))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))?;
    Some(head + body.1.parse::<usize>().ok()?)
}
