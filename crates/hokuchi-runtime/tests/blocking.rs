//! Tests functions that block, on other threads.

use hokuchi_runtime::{block_on, spawn, unblock};
use std::{panic, sync::mpsc, thread, time::Duration};

#[test]
fn the_tasks_of_the_thread_go_on() {
    let (sender, receiver) = mpsc::channel();
    let result = block_on(async {
        let caller = thread::current().id();
        let blocked = unblock(move || {
            // Only the other task ends this wait.
            let value = receiver.recv_timeout(Duration::from_secs(3));
            (value, thread::current().id() != caller)
        });
        assert_eq!(format!("{blocked:?}"), "Unblock { .. }");
        spawn(async move { sender.send(7) }).detach();
        blocked.await
    });
    assert_eq!(result.expect("a free file descriptor"), (Ok(7), true));
}

#[test]
fn a_panic_comes_back() {
    let result = panic::catch_unwind(|| {
        block_on(async { unblock(|| panic!("the function panics on purpose")).await })
    });
    let message = result.expect_err("a panic");
    assert_eq!(
        message.downcast_ref::<&str>(),
        Some(&"the function panics on purpose")
    );
    // The pool still works.
    let value = block_on(async { unblock(|| 1).await });
    assert_eq!(value.expect("a free file descriptor"), 1);
}
