//! Runs `cases/channels.tsv`, which the Blood tests also run with `std.sync.Channel`.

mod common;

use common::columns;
use hokuchi_runtime::{SendError, channel};
use std::{
    pin::pin,
    task::{Context, Poll, Waker},
};

/// Each line has a capacity, steps with a `|` between them, and what each step gives. The step `end` drops a
/// sender, and `close` drops the receiver.
#[test]
fn shared_channel_cases() {
    for line in include_str!("../cases/channels.tsv").lines() {
        let [capacity, steps, expected] = columns(line);
        let (sender, receiver) = channel(capacity.parse().expect("a number"));
        let mut senders = vec![sender];
        let mut receiver = Some(receiver);
        let results = steps.split('|').map(|step| match step.split_once(':') {
            Some(("send", value)) => match senders[0].try_send(value) {
                Ok(()) => "ok".to_owned(),
                Err(SendError::Full(value)) => format!("full:{value}"),
                Err(SendError::Closed(value)) => format!("closed:{value}"),
            },
            _ if step == "recv" => {
                let receiver = receiver.as_mut().expect("the receiver is there");
                let mut context = Context::from_waker(Waker::noop());
                match pin!(receiver.recv()).poll(&mut context) {
                    Poll::Ready(Some(value)) => value.to_owned(),
                    Poll::Ready(None) => "closed".to_owned(),
                    Poll::Pending => "empty".to_owned(),
                }
            }
            _ => {
                match step {
                    "share" => senders.push(senders[0].clone()),
                    "end" => drop(senders.pop()),
                    "close" => receiver = None,
                    _ => panic!("unknown step {step:?}"),
                }
                "-".to_owned()
            }
        });
        assert_eq!(results.collect::<Vec<_>>().join("|"), expected, "{line}");
    }
}
