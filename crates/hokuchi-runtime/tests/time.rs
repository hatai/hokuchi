//! Tests `sleep` and `timeout`.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

use hokuchi_runtime::{Sleep, TimedOut, block_on, sleep, spawn, timeout};
use std::{
    cell::{Cell, RefCell},
    future::{pending, poll_fn},
    io,
    pin::{Pin, pin},
    rc::Rc,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};

/// Longer than a busy machine stops a thread between two lines.
const SHORT: Duration = Duration::from_millis(200);
/// Long enough for a slow machine.
const LONG: Duration = Duration::from_secs(3);

#[test]
fn timers_end_in_the_order_of_their_times() -> io::Result<()> {
    let ends = Rc::new(RefCell::new(Vec::new()));
    block_on(async {
        let start = |number: u64| {
            let ends = Rc::clone(&ends);
            spawn(async move {
                let duration = Duration::from_millis(number * 100);
                let start = Instant::now();
                sleep(duration).await;
                assert!(start.elapsed() >= duration);
                ends.borrow_mut().push(number);
            })
        };
        for task in [3, 1, 4, 0, 2].map(start) {
            task.await;
        }
    })?;
    assert_eq!(*ends.borrow(), [0, 1, 2, 3, 4]);
    Ok(())
}

#[test]
fn thousands_of_timers_run_at_once() -> io::Result<()> {
    let start = Instant::now();
    let count = Rc::new(Cell::new(0));
    block_on(async {
        let start = |number: u64| {
            let count = Rc::clone(&count);
            spawn(async move {
                sleep(Duration::from_micros(number * 7919 % 50_000)).await;
                count.set(count.get() + 1);
            })
        };
        let tasks: Vec<_> = (0..10_000).map(start).collect();
        for task in tasks {
            task.await;
        }
    })?;
    assert_eq!(count.get(), 10_000);
    assert!(start.elapsed() < LONG);
    Ok(())
}

#[test]
fn a_timer_wakes_its_task_once() -> io::Result<()> {
    let mut polls = 0;
    let mut timer = sleep(SHORT);
    block_on(poll_fn(|context| {
        polls += 1;
        Pin::new(&mut timer).poll(context)
    }))?;
    assert_eq!(polls, 2);
    Ok(())
}

#[test]
fn a_task_that_is_always_ready_does_not_stop_the_timers() -> io::Result<()> {
    block_on(async {
        let _busy = spawn(poll_fn(|context| {
            context.waker().wake_by_ref();
            Poll::<()>::Pending
        }));
        sleep(SHORT).await;
    })
}

#[test]
fn a_timeout_drops_the_future() -> io::Result<()> {
    let data = Rc::new(());
    let copy = Rc::clone(&data);
    block_on(async {
        let slow = async move {
            pending::<()>().await;
            drop(copy);
        };
        let mut limited = pin!(timeout(SHORT, slow));
        assert_eq!(limited.as_mut().await, Err(TimedOut));
        assert_eq!(Rc::strong_count(&data), 1);
    })
}

#[test]
fn nested_timeouts_stay_small() {
    let size = |future: &dyn Future<Output = _>| size_of_val(future);
    let data = [0_u8; 1024];
    let future = async move {
        pending::<()>().await;
        assert_eq!(data[0], 0);
    };
    let nested = timeout(LONG, timeout(LONG, timeout(LONG, future)));
    assert!(size(&nested) < 1024 + 256);
}

#[test]
#[should_panic(expected = "the timeout is over")]
fn a_timeout_ends_once() {
    let mut limited = Box::pin(timeout(LONG, async {}));
    let _ = block_on(async {
        assert_eq!(limited.as_mut().await, Ok(()));
        limited.as_mut().await
    });
}

#[test]
fn a_fast_future_beats_the_timeout() -> io::Result<()> {
    block_on(async {
        assert_eq!(timeout(Duration::ZERO, async { 1 }).await, Ok(1));
        let slow = async {
            sleep(SHORT).await;
            2
        };
        // The clock cannot count that far, so there is no limit.
        assert_eq!(timeout(Duration::MAX, slow).await, Ok(2));
    })
}

#[test]
fn a_timer_can_move_to_another_block_on() -> io::Result<()> {
    let mut timer = sleep(SHORT);
    let first = block_on(poll_fn(|context| {
        Poll::Ready(Pin::new(&mut timer).poll(context).is_ready())
    }))?;
    assert!(!first);
    block_on(timer)
}

thread_local! {
    static OTHER_TIMER: RefCell<Option<Pin<Box<Sleep>>>> = const { RefCell::new(None) };
}

/// A waker that drops another timer when it is dropped itself.
struct DropsTimer;

impl Wake for DropsTimer {
    fn wake(self: Arc<Self>) {
        unreachable!("no timer ends in the test");
    }
}

impl Drop for DropsTimer {
    fn drop(&mut self) {
        OTHER_TIMER.take();
    }
}

#[test]
fn a_waker_can_drop_a_timer() -> io::Result<()> {
    block_on(async {
        for is_replaced in [true, false] {
            OTHER_TIMER.set(Some(Box::pin(sleep(LONG))));
            let mut timer = sleep(LONG);
            let waker = Waker::from(Arc::new(DropsTimer));
            let poll = Pin::new(&mut timer).poll(&mut Context::from_waker(&waker));
            assert!(poll.is_pending());
            drop(waker);
            if is_replaced {
                let mut context = Context::from_waker(Waker::noop());
                assert!(Pin::new(&mut timer).poll(&mut context).is_pending());
            } else {
                drop(timer);
            }
            assert!(OTHER_TIMER.take().is_none());
        }
    })
}

#[test]
#[should_panic(expected = "sleep needs a block_on on this thread")]
fn sleep_needs_an_executor() {
    let mut context = Context::from_waker(Waker::noop());
    let _ = Pin::new(&mut sleep(SHORT)).poll(&mut context);
}

#[test]
fn the_error_has_a_text() {
    assert_eq!(TimedOut.to_string(), "the time is over");
}
