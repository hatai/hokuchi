//! Runs `cases/broadcasts.tsv`, which the Blood tests also run.

mod common;

use common::columns;
use hokuchi_runtime::{Broadcast, Missed};
use std::{
    pin::pin,
    task::{Context, Poll, Waker},
};

/// Each line has a capacity, steps with a `|` between them, and what each step gives. The step `recv:0` asks
/// the first receiver.
#[test]
fn shared_broadcast_cases() {
    for line in include_str!("../cases/broadcasts.tsv").lines() {
        let [capacity, steps, expected] = columns(line);
        let broadcast = Broadcast::new(capacity.parse().expect("a number"));
        let mut receivers = Vec::new();
        let results = steps.split('|').map(|step| {
            match step.split_once(':').unwrap_or((step, "")) {
                ("send", message) => broadcast.send(message.to_owned()),
                ("receiver", _) => receivers.push(broadcast.receiver()),
                ("recv", index) => {
                    let index: usize = index.parse().expect("a number");
                    let recv = pin!(receivers[index].recv());
                    return match recv.poll(&mut Context::from_waker(Waker::noop())) {
                        Poll::Ready(Some(Ok(message))) => message.to_string(),
                        Poll::Ready(Some(Err(Missed { count }))) => format!("missed:{count}"),
                        Poll::Ready(None) => panic!("the broadcast is still there"),
                        Poll::Pending => "empty".to_owned(),
                    };
                }
                _ => panic!("unknown step {step:?}"),
            }
            "-".to_owned()
        });
        assert_eq!(results.collect::<Vec<_>>().join("|"), expected, "{line}");
    }
}
