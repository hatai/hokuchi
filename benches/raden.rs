//! The benchmarks of the Rust edition. `blood/bench_tests.blood` has the same ones for Blood.
//!
//! `scripts/bench.mjs` runs both and compares them. This program prints one line for each
//! benchmark: its name, a tab, and the median time of one iteration in nanoseconds.

use raden::Method;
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
