//! Tests how the receivers of a broadcast wait. `tests/broadcast.rs` of hokuchi tests which messages they get.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

use hokuchi_runtime::{Broadcast, Missed, block_on, sleep, spawn, timeout};
use std::{
    cell::Cell,
    panic,
    pin::pin,
    rc::Rc,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
    thread,
    time::Duration,
};

/// Long enough that the other side waits, and that a test which never ends fails soon.
const PAUSE: Duration = Duration::from_millis(20);
const LIMIT: Duration = Duration::from_secs(5);

#[test]
fn all_threads_get_all_messages() {
    let room = Broadcast::new(1000);
    let receivers: Vec<_> = (0..4)
        .map(|_| {
            let mut receiver = room.receiver();
            thread::spawn(move || {
                let numbers = block_on(async {
                    let mut numbers = Vec::new();
                    while let Some(number) = receiver.recv().await {
                        numbers.push(*number.expect("room for all messages"));
                    }
                    numbers
                });
                numbers.expect("a runtime")
            })
        })
        .collect();
    let other = room.clone();
    for number in 0..500 {
        room.send(number);
    }
    drop(room);
    for number in 500..1000 {
        other.send(number);
    }
    drop(other);
    for receiver in receivers {
        let numbers = receiver.join().expect("no panic");
        assert_eq!(numbers, Vec::from_iter(0..1000));
    }
}

#[test]
fn a_message_wakes_every_receiver_and_so_does_the_end() {
    let result = block_on(timeout(LIMIT, async {
        let room = Broadcast::new(1);
        let tasks = [room.receiver(), room.receiver()].map(|mut receiver| {
            spawn(async move { (receiver.recv().await, receiver.recv().await) })
        });
        sleep(PAUSE).await;
        room.send(7);
        sleep(PAUSE).await;
        drop(room);
        for task in tasks {
            assert_eq!(task.await, (Some(Ok(Arc::new(7))), None));
        }
    }));
    assert_eq!(result.expect("a runtime"), Ok(()));
}

#[test]
fn a_dropped_receiver_leaves_nothing_behind() {
    struct Count;
    impl Wake for Count {
        fn wake(self: Arc<Self>) {
            drop(self);
        }
    }
    let room = Broadcast::<u8>::new(1);
    let mut receiver = room.receiver();
    let count = Arc::new(Count);
    let waker = Waker::from(Arc::clone(&count));
    let mut context = Context::from_waker(&waker);
    // A receiver that is asked twice still waits only once.
    for _ in 0..2 {
        assert!(pin!(receiver.recv()).poll(&mut context).is_pending());
        assert_eq!(Arc::strong_count(&count), 3);
    }
    drop(receiver);
    assert_eq!(Arc::strong_count(&count), 2);
}

#[test]
fn an_old_message_is_dropped() {
    let room = Broadcast::new(2);
    let message = Arc::new(());
    for kept in [1, 2, 2] {
        room.send(Arc::clone(&message));
        assert_eq!(Arc::strong_count(&message), 1 + kept);
    }
}

#[test]
fn a_slow_receiver_goes_on_with_the_oldest_message_that_is_left() {
    let room = Broadcast::new(2);
    room.send(0);
    let mut receiver = room.receiver();
    for number in 1..=5 {
        room.send(number);
    }
    drop(room);
    let mut context = Context::from_waker(Waker::noop());
    let results = [(); 4].map(|()| pin!(receiver.recv()).poll(&mut context));
    let expected = [
        Some(Err(Missed { count: 3 })),
        Some(Ok(4.into())),
        Some(Ok(5.into())),
        None,
    ];
    assert_eq!(results, expected.map(Poll::Ready));
}

/// The last owner of the other side, as the waker of another runtime can be. Its end locks the broadcast.
struct Owner(#[allow(dead_code)] Broadcast<u8>);

impl Wake for Owner {
    fn wake(self: Arc<Self>) {
        drop(self);
    }
}

#[test]
fn a_waker_can_own_a_sender() {
    let room = Broadcast::new(1);
    let mut receiver = room.receiver();
    let owner = Waker::from(Arc::new(Owner(room)));
    let poll = pin!(receiver.recv()).poll(&mut Context::from_waker(&owner));
    assert!(poll.is_pending());
    drop(owner);
    let mut noop = Context::from_waker(Waker::noop());
    // This drops the last sender.
    assert!(pin!(receiver.recv()).poll(&mut noop).is_pending());
    assert!(pin!(receiver.recv()).poll(&mut noop).is_ready());
}

#[test]
fn a_busy_receiver_lets_other_tasks_run() {
    let count = Rc::new(Cell::new(0));
    let task_count = Rc::clone(&count);
    let found = block_on(async {
        let task = spawn(async move {
            let room = Broadcast::new(1000);
            let mut receiver = room.receiver();
            for number in 0..1000 {
                room.send(number);
            }
            drop(room);
            while receiver.recv().await.is_some() {
                task_count.set(task_count.get() + 1);
            }
        });
        let other = spawn(async move { count.get() });
        let found = other.await;
        task.await;
        found
    });
    let found = found.expect("a runtime");
    assert!((1..1000).contains(&found), "{found}");
}

/// Such an executor can be the one of Tokio. It does not renew the budget of the outer `block_on`.
#[test]
fn another_executor_can_run_in_block_on() {
    block_on(async {
        let room = Broadcast::new(1000);
        let mut receiver = room.receiver();
        (0..1000).for_each(|number| room.send(number));
        let mut receive = pin!(async { while receiver.recv().await != Some(Ok(999.into())) {} });
        let mut context = Context::from_waker(Waker::noop());
        assert!((0..10_000).any(|_| receive.as_mut().poll(&mut context).is_ready()));
    })
    .expect("a runtime");
}

#[test]
fn a_broadcast_needs_room() {
    assert!(panic::catch_unwind(|| Broadcast::<()>::new(0)).is_err());
}

#[test]
fn the_texts_do_not_show_the_messages() {
    let room = Broadcast::<()>::new(1);
    assert_eq!(format!("{room:?}"), "Broadcast { .. }");
    let receiver = format!("{:?}", room.receiver());
    assert_eq!(receiver, "BroadcastReceiver { .. }");
    let missed = Missed { count: 3 }.to_string();
    assert_eq!(missed, "the receiver was too slow for 3 messages");
}
