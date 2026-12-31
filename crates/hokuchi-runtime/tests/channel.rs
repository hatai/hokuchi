//! Tests how the sides of a channel wait for each other. `tests/channel.rs` of hokuchi tests the rest.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

use hokuchi_runtime::{Receiver, SendError, Sender, block_on, channel, sleep, spawn, timeout};
use std::{
    cell::Cell,
    panic,
    pin::pin,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
    thread,
    time::Duration,
};

/// Long enough that the other side waits, and that a test which never ends fails soon.
const PAUSE: Duration = Duration::from_millis(20);
const LIMIT: Duration = Duration::from_secs(5);

/// Returns the value if one is there now.
fn poll_recv<T>(receiver: &mut Receiver<T>) -> Poll<Option<T>> {
    pin!(receiver.recv()).poll(&mut Context::from_waker(Waker::noop()))
}

#[test]
fn threads_pass_values_in_order() {
    let (sender, mut receiver) = channel(2);
    let workers: Vec<_> = (0..4)
        .map(|worker| {
            let sender = sender.clone();
            thread::spawn(move || {
                block_on(async {
                    for number in 0..1000 {
                        sender.send((worker, number)).await.expect("a receiver");
                    }
                })
            })
        })
        .collect();
    drop(sender);
    let mut next = [0; 4];
    block_on(async {
        while let Some((worker, number)) = receiver.recv().await {
            assert_eq!(number, next[worker]);
            next[worker] += 1;
        }
    })
    .expect("a runtime");
    assert_eq!(next, [1000; 4]);
    for worker in workers {
        worker.join().expect("no panic").expect("a runtime");
    }
}

#[test]
fn a_waiting_receiver_gets_a_value_and_the_end() {
    let result = block_on(timeout(LIMIT, async {
        let (sender, mut receiver) = channel(1);
        let other = sender.clone();
        let task = spawn(async move { (receiver.recv().await, receiver.recv().await) });
        sleep(PAUSE).await;
        sender.try_send(1).expect("room");
        sleep(PAUSE).await;
        drop(sender);
        sleep(PAUSE).await;
        drop(other);
        task.await
    }));
    assert_eq!(result.expect("a runtime"), Ok((Some(1), None)));
}

#[test]
fn senders_get_their_turns_in_order() {
    block_on(async {
        let (sender, mut receiver) = channel(1);
        sender.try_send(0).expect("room");
        let tasks = [1, 2, 3].map(|number| {
            let sender = sender.clone();
            spawn(async move { sender.send(number).await })
        });
        sleep(PAUSE).await;
        for number in 0..=3 {
            assert_eq!(receiver.recv().await, Some(number));
            // The sender that waits has the room already.
            let is_full = sender.try_send(9) == Err(SendError::Full(9));
            assert_eq!(is_full, number < 3);
        }
        for task in tasks {
            assert_eq!(timeout(LIMIT, task).await, Ok(Ok(())));
        }
    })
    .expect("a runtime");
}

#[test]
fn a_dropped_send_leaves_the_queue() {
    block_on(async {
        let (sender, mut receiver) = channel(1);
        let value = Arc::new(());
        sender.try_send(Arc::clone(&value)).expect("room");
        assert!(
            timeout(PAUSE, sender.send(Arc::clone(&value)))
                .await
                .is_err()
        );
        assert_eq!(Arc::strong_count(&value), 2);
        assert!(receiver.recv().await.is_some());
        assert!(poll_recv(&mut receiver).is_pending());
    })
    .expect("a runtime");
}

#[test]
fn a_dropped_receiver_ends_the_senders() {
    block_on(async {
        let (sender, receiver) = channel(1);
        let value = Arc::new(());
        sender.try_send(Arc::clone(&value)).expect("room");
        let other = sender.clone();
        let sent = Arc::clone(&value);
        let task = spawn(async move { other.send(sent).await });
        sleep(PAUSE).await;
        assert!(!sender.is_closed());
        drop(receiver);
        assert!(sender.is_closed());
        let result = timeout(LIMIT, task).await.expect("an end");
        assert_eq!(result, Err(SendError::Closed(Arc::clone(&value))));
        drop(result);
        assert_eq!(Arc::strong_count(&value), 1);
    })
    .expect("a runtime");
}

#[test]
fn a_moved_send_wakes_its_new_task() {
    block_on(async {
        let (sender, mut receiver) = channel(1);
        sender.try_send(1).expect("room");
        let mut send = Box::pin(async move { sender.send(2).await });
        let mut context = Context::from_waker(Waker::noop());
        assert!(send.as_mut().poll(&mut context).is_pending());
        let task = spawn(send);
        sleep(PAUSE).await;
        assert_eq!(receiver.recv().await, Some(1));
        assert_eq!(timeout(LIMIT, task).await, Ok(Ok(())));
    })
    .expect("a runtime");
}

/// The last owner of a sender, as the waker of another runtime can be. The end of a sender locks the channel.
struct Owner(#[allow(dead_code)] Sender<u8>);

impl Wake for Owner {
    fn wake(self: Arc<Self>) {
        drop(self);
    }
}

#[test]
fn a_waker_can_own_a_sender() {
    let (sender, mut receiver) = channel(1);
    let owner = || Waker::from(Arc::new(Owner(sender.clone())));
    let mut noop = Context::from_waker(Waker::noop());
    let poll = pin!(receiver.recv()).poll(&mut Context::from_waker(&owner()));
    assert!(poll.is_pending());
    assert!(poll_recv(&mut receiver).is_pending());

    sender.try_send(1).expect("room");
    let mut sends = [2, 3].map(|number| Box::pin(sender.send(number)));
    for send in &mut sends {
        let poll = send.as_mut().poll(&mut Context::from_waker(&owner()));
        assert!(poll.is_pending());
    }
    assert!(sends[0].as_mut().poll(&mut noop).is_pending());
    drop(receiver);
    for (send, number) in sends.iter_mut().zip([2, 3]) {
        let error = Poll::Ready(Err(SendError::Closed(number)));
        assert_eq!(send.as_mut().poll(&mut noop), error);
    }
}

#[test]
fn a_dropped_receiver_drops_its_waker() {
    let (sender, mut receiver) = channel(1);
    let owner = Arc::new(Owner(sender));
    let end = Arc::downgrade(&owner);
    let poll = pin!(receiver.recv()).poll(&mut Context::from_waker(&owner.into()));
    assert!(poll.is_pending());
    assert!(end.upgrade().is_some());
    drop(receiver);
    assert!(end.upgrade().is_none());
}

#[test]
fn a_value_that_panics_does_not_stop_the_senders() {
    struct Bomb(bool);
    impl Drop for Bomb {
        fn drop(&mut self) {
            assert!(!self.0, "the value panics on purpose");
        }
    }
    #[derive(Default)]
    struct Flag(AtomicBool);
    impl Wake for Flag {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
    let (sender, receiver) = channel(1);
    sender.try_send(Bomb(true)).expect("room");
    let flag = Arc::new(Flag::default());
    let waker = Waker::from(Arc::clone(&flag));
    let mut send = pin!(sender.send(Bomb(false)));
    let poll = send.as_mut().poll(&mut Context::from_waker(&waker));
    assert!(poll.is_pending());
    let end = panic::catch_unwind(panic::AssertUnwindSafe(|| drop(receiver)));
    assert!(end.is_err());
    assert!(flag.0.load(Ordering::Relaxed));
    let poll = send.as_mut().poll(&mut Context::from_waker(Waker::noop()));
    assert!(matches!(poll, Poll::Ready(Err(SendError::Closed(_)))));
}

#[test]
fn a_sent_value_goes_with_the_receiver() {
    let (sender, receiver) = channel(1);
    let value = Arc::new(());
    sender.try_send(Arc::clone(&value)).expect("room");
    drop(receiver);
    assert_eq!(Arc::strong_count(&value), 1);
}

/// Such an executor can be the one of Tokio. It does not renew the budget of the outer `block_on`.
#[test]
fn another_executor_can_run_in_block_on() {
    fn run<F: Future>(future: F) -> F::Output {
        let mut future = pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        for _ in 0..10_000 {
            if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
                return output;
            }
        }
        panic!("the future does not end");
    }
    block_on(async {
        run(async {
            let (sender, mut receiver) = channel(1);
            for number in 0..1000 {
                assert_eq!(sender.send(number).await, Ok(()));
                assert_eq!(receiver.recv().await, Some(number));
            }
        });
    })
    .expect("a runtime");
}

/// Returns how many values a task passes before another one runs.
fn count_before_others(pass: impl AsyncFn(&Cell<u32>) + 'static) -> u32 {
    let count = Rc::new(Cell::new(0));
    let task_count = Rc::clone(&count);
    let result = block_on(async {
        let task = spawn(async move { pass(&task_count).await });
        let other = spawn(async move { count.get() });
        let found = other.await;
        task.await;
        found
    });
    result.expect("a runtime")
}

#[test]
fn a_busy_side_lets_other_tasks_run() {
    let received = count_before_others(async |count| {
        let (sender, mut receiver) = channel(1000);
        for number in 0..1000 {
            sender.try_send(number).expect("room");
        }
        drop(sender);
        while receiver.recv().await.is_some() {
            count.set(count.get() + 1);
        }
        assert_eq!(count.get(), 1000);
    });
    assert!((1..1000).contains(&received), "{received}");
    let sent = count_before_others(async |count| {
        let (sender, _receiver) = channel(1000);
        for number in 0..1000 {
            sender.send(number).await.expect("room");
            count.set(count.get() + 1);
        }
    });
    assert!((1..1000).contains(&sent), "{sent}");
}

#[test]
fn a_channel_needs_room() {
    assert!(panic::catch_unwind(|| channel::<()>(0)).is_err());
}

#[test]
fn the_texts_do_not_show_the_value() {
    let (sender, receiver) = channel::<()>(1);
    assert_eq!(format!("{sender:?}"), "Sender { .. }");
    assert_eq!(format!("{receiver:?}"), "Receiver { .. }");
    let errors = [SendError::Full(7), SendError::Closed(7)];
    let texts = errors.map(|error| format!("{error:?}: {error}"));
    assert_eq!(
        texts,
        [
            "Full(..): the channel is full",
            "Closed(..): the receiver is gone"
        ]
    );
}
