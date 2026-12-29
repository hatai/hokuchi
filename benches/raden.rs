//! The benchmarks of the Rust edition. `blood/bench_tests.blood` has the same ones for Blood.
//!
//! `scripts/bench.mjs` runs both and compares them. This program prints one line for each
//! benchmark: its name, a tab, and the median time of one iteration in nanoseconds.

use raden::{Headers, Method, Request, Response};
use std::{
    hint::black_box,
    time::{Duration, Instant},
};

const SAMPLES: usize = 5;
const MIN_SAMPLE: Duration = Duration::from_millis(20);

fn main() {
    bench("method_parse", |iterations| {
        let names = ["GET", "POST", "DELETE", "BREW"];
        let mut known = 0u64;
        for i in 0..iterations {
            if names[black_box((i % 4) as usize)].parse::<Method>().is_ok() {
                known = known.wrapping_add(1);
            }
        }
        known
    });

    // Builds the headers of a typical browser request.
    bench("headers_append", |iterations| {
        let mut total = 0u64;
        for _ in 0..iterations {
            total = total.wrapping_add(black_box(&request_headers()).len() as u64);
        }
        total
    });

    // Looks up the last header, then one that is missing.
    bench("headers_get", |iterations| {
        let headers = request_headers();
        let names = ["Cookie", "Authorization"];
        let mut found = 0u64;
        for i in 0..iterations {
            if headers.get(names[black_box((i % 2) as usize)]).is_some() {
                found = found.wrapping_add(1);
            }
        }
        found
    });

    // Creates a request with a query.
    bench("request_new", |iterations| {
        let mut total = 0u64;
        for i in 0..iterations {
            let target = TARGETS[black_box((i % 2) as usize)];
            if let Ok(request) = Request::new(Method::Get, target) {
                total = total.wrapping_add(black_box(&request).path().len() as u64);
            }
        }
        total
    });

    // Looks up a plain parameter, an encoded one, and one that is missing.
    bench("request_query", |iterations| {
        let request = Request::new(Method::Get, TARGETS[0]).expect("a valid target");
        let names = ["page", "q", "missing"];
        let mut total = 0u64;
        for i in 0..iterations {
            if let Some(value) = request.query(names[black_box((i % 3) as usize)]) {
                total = total.wrapping_add(value.len() as u64);
            }
        }
        total
    });

    // Creates a short text response.
    bench("response_text", |iterations| {
        let bodies = ["Hello, World!", "Not Found"];
        let mut total = 0u64;
        for i in 0..iterations {
            let response = Response::text(bodies[black_box((i % 2) as usize)]);
            total = total.wrapping_add(black_box(&response).body.len() as u64);
        }
        total
    });
}

const TARGETS: [&str; 2] = [
    "/api/v1/articles/2026/12/search?q=mother+of%20pearl&page=3&sort=newest&lang=en",
    "/api/v1/articles/2026/12/29/how-to-write-a-web-framework?utm_source=feed",
];

fn request_headers() -> Headers {
    let mut headers = Headers::new();
    for (name, value) in [
        ("Host", "example.com"),
        (
            "User-Agent",
            "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0",
        ),
        (
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        ),
        ("Accept-Language", "en-US,en;q=0.5"),
        ("Accept-Encoding", "gzip, deflate, br, zstd"),
        ("Connection", "keep-alive"),
        ("Cache-Control", "no-cache"),
        ("Cookie", "session=0123456789abcdef0123456789abcdef"),
    ] {
        headers.append(name, value).expect("a valid header");
    }
    headers
}

fn bench(name: &str, run: impl Fn(u64) -> u64) {
    let time = |iterations| {
        let start = Instant::now();
        black_box(run(black_box(iterations)));
        start.elapsed()
    };

    let mut iterations = 1;
    while time(iterations) < MIN_SAMPLE {
        iterations *= 2;
    }

    let mut samples: Vec<f64> = (0..SAMPLES)
        .map(|_| time(iterations).as_nanos() as f64 / iterations as f64)
        .collect();
    samples.sort_by(f64::total_cmp);
    println!("{name}\t{}", samples[SAMPLES / 2]);
}
