//! Tests `block_on` and `spawn`.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

use hokuchi_runtime::{Task, block_on, spawn};
use std::{
    cell::{Cell, RefCell},
    future::{pending, poll_fn},
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Poll, Waker},
    thread,
    time::Duration,
};

/// Lets every other task run once.
async fn yield_now() {
    let mut has_waited = false;
    poll_fn(|context| {
        if has_waited {
            return Poll::Ready(());
        }
        has_waited = true;
        context.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

/// Counts when it is dropped.
struct Guard(Rc<Cell<usize>>);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

#[test]
fn tasks_take_turns() -> io::Result<()> {
    // The list is not `Send`.
    let steps = Rc::new(RefCell::new(Vec::new()));
    block_on(async {
        let start = |name: &'static str| {
            let steps = Rc::clone(&steps);
            spawn(async move {
                for step in 0..2 {
                    steps.borrow_mut().push((name, step));
                    yield_now().await;
                }
                name
            })
        };
        let (first, second) = (start("a"), start("b"));
        assert_eq!((second.await, first.await), ("b", "a"));
    })?;
    assert_eq!(*steps.borrow(), [("a", 0), ("b", 0), ("a", 1), ("b", 1)]);
    Ok(())
}

#[test]
fn another_thread_can_wake_a_task() -> io::Result<()> {
    let polls = Rc::new(Cell::new(0));
    let counter = Rc::clone(&polls);
    block_on(spawn_wait(move || counter.set(counter.get() + 1)))?;
    assert_eq!(polls.get(), 2);
    Ok(())
}

/// Waits in a task for another thread, and calls `on_poll` at each poll.
async fn spawn_wait(on_poll: impl Fn() + 'static) {
    let mut has_started = false;
    let task = spawn(poll_fn(move |context| {
        on_poll();
        if has_started {
            return Poll::Ready(());
        }
        has_started = true;
        let waker = context.waker().clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            waker.wake();
        });
        Poll::Pending
    }));
    task.await;
}

#[test]
#[cfg(target_os = "linux")]
fn a_waiting_thread_uses_no_cpu_time() -> io::Result<()> {
    // The 14th and the 15th value of `man 5 proc_pid_stat`, in hundredths of a second.
    let used = || -> io::Result<u64> {
        let stat = std::fs::read_to_string("/proc/thread-self/stat")?;
        let (_, values) = stat.rsplit_once(')').expect("the name of the thread");
        let times = values.split_whitespace().skip(11).take(2);
        Ok(times
            .map(|time| time.parse::<u64>().expect("a number"))
            .sum())
    };
    let before = used()?;
    block_on(spawn_wait(|| {}))?;
    assert!(used()? - before < 10);
    Ok(())
}

#[test]
fn several_wakes_before_a_poll_count_as_one() -> io::Result<()> {
    block_on(async {
        let polls = Rc::new(Cell::new(0));
        let waker = Rc::new(RefCell::new(Waker::noop().clone()));
        let (counter, slot) = (Rc::clone(&polls), Rc::clone(&waker));
        let _task = spawn(poll_fn(move |context| {
            counter.set(counter.get() + 1);
            *slot.borrow_mut() = context.waker().clone();
            Poll::<()>::Pending
        }));
        yield_now().await;
        assert_eq!(polls.get(), 1);
        for expected in [2, 3] {
            for _ in 0..5 {
                waker.borrow().wake_by_ref();
            }
            yield_now().await;
            yield_now().await;
            assert_eq!(polls.get(), expected);
        }
    })
}

#[test]
fn many_threads_wake_many_tasks() -> io::Result<()> {
    const TASKS: usize = 100;
    const WAKES: usize = 20;
    let count = Arc::new(AtomicUsize::new(0));
    block_on(async {
        let start = |_| {
            let count = Arc::clone(&count);
            let mut wakes = 0;
            let mut woken = Arc::new(AtomicUsize::new(1));
            spawn(poll_fn(move |context| {
                if woken.load(Ordering::Acquire) == 0 {
                    return Poll::Pending;
                }
                if wakes == WAKES {
                    count.fetch_add(1, Ordering::Relaxed);
                    return Poll::Ready(());
                }
                wakes += 1;
                woken = Arc::new(AtomicUsize::new(0));
                let (waker, woken) = (context.waker().clone(), Arc::clone(&woken));
                thread::spawn(move || {
                    woken.store(1, Ordering::Release);
                    waker.wake();
                });
                Poll::Pending
            }))
        };
        let tasks: Vec<_> = (0..TASKS).map(start).collect();
        for task in tasks {
            task.await;
        }
    })?;
    assert_eq!(count.load(Ordering::Relaxed), TASKS);
    Ok(())
}

#[test]
fn a_detached_task_runs_on() -> io::Result<()> {
    let ends = Rc::new(Cell::new(0));
    block_on(async {
        let guard = Guard(Rc::clone(&ends));
        spawn(async move {
            yield_now().await;
            drop(guard);
        })
        .detach();
        assert_eq!(ends.get(), 0);
        yield_now().await;
        yield_now().await;
        assert_eq!(ends.get(), 1);
    })
}

#[test]
fn a_dropped_task_is_cancelled() -> io::Result<()> {
    let drops = Rc::new(Cell::new(0));
    block_on(async {
        let guard = Guard(Rc::clone(&drops));
        let new = spawn(async move {
            let _guard = guard;
            unreachable!("it never runs");
        });
        drop::<Task<()>>(new);
        assert_eq!(drops.get(), 1);

        let guard = Guard(Rc::clone(&drops));
        let waiting = spawn(async move {
            let _guard = guard;
            pending::<()>().await;
        });
        yield_now().await;
        assert_eq!(drops.get(), 1);
        drop(waiting);
        assert_eq!(drops.get(), 2);
        yield_now().await;
    })
}

#[test]
fn a_task_can_cancel_itself() -> io::Result<()> {
    let drops = Rc::new(Cell::new(0));
    block_on(async {
        let guard = Guard(Rc::clone(&drops));
        let handle = Rc::new(Cell::new(None::<Task<()>>));
        let own = Rc::clone(&handle);
        handle.set(Some(spawn(async move {
            let _guard = guard;
            drop(own.take());
            yield_now().await;
            unreachable!("it does not run again");
        })));
        yield_now().await;
        assert_eq!(drops.get(), 1);
        yield_now().await;
    })
}

#[test]
fn an_old_waker_does_not_wake_the_next_task() -> io::Result<()> {
    block_on(async {
        let old = spawn(poll_fn(|context| Poll::Ready(context.waker().clone()))).await;
        let polls = Rc::new(Cell::new(0));
        let counter = Rc::clone(&polls);
        let _next = spawn(poll_fn(move |_| {
            counter.set(counter.get() + 1);
            Poll::<()>::Pending
        }));
        yield_now().await;
        old.wake();
        yield_now().await;
        yield_now().await;
        assert_eq!(polls.get(), 1);
    })
}

#[test]
fn the_end_cancels_the_other_tasks() -> io::Result<()> {
    /// Starts another task when it is dropped.
    struct Respawn(Rc<Cell<usize>>);

    impl Drop for Respawn {
        fn drop(&mut self) {
            let guard = Guard(Rc::clone(&self.0));
            spawn(async move {
                let _guard = guard;
                pending::<()>().await;
            })
            .detach();
        }
    }

    let drops = Rc::new(Cell::new(0));
    let handle = block_on(async {
        let (guard, respawn) = (Guard(Rc::clone(&drops)), Respawn(Rc::clone(&drops)));
        let task = spawn(async move {
            let _guards = (guard, respawn);
            pending::<()>().await;
        });
        yield_now().await;
        Some(task)
    })?;
    assert_eq!(drops.get(), 2);
    // The handle of a cancelled task has no executor to ask.
    drop(handle);
    Ok(())
}

#[test]
fn a_panic_of_a_task_ends_block_on() {
    let drops = Rc::new(Cell::new(0));
    let guard = Guard(Rc::clone(&drops));
    let result = catch_unwind(AssertUnwindSafe(|| {
        block_on(async {
            let _waiting = spawn(async move {
                let _guard = guard;
                pending::<()>().await;
            });
            spawn(async { panic!("oh no") }).await
        })
    }));
    let message = result.expect_err("a panic");
    assert_eq!(message.downcast_ref(), Some(&"oh no"));
    assert_eq!(drops.get(), 1);
    assert_eq!(block_on(async { 1 }).expect("a new start"), 1);
}

#[test]
fn a_panic_of_a_destructor_leaves_the_thread_usable() {
    struct Bomb;

    impl Drop for Bomb {
        fn drop(&mut self) {
            panic!("boom");
        }
    }

    let result = catch_unwind(|| {
        block_on(async {
            spawn(async {
                let _bomb = Bomb;
                pending::<()>().await;
            })
            .detach();
            yield_now().await;
        })
    });
    let message = result.expect_err("a panic");
    assert_eq!(message.downcast_ref(), Some(&"boom"));
    assert_eq!(block_on(async { 1 }).expect("a new start"), 1);
}

#[test]
#[should_panic(expected = "the task was cancelled")]
fn a_cancelled_task_has_no_result() {
    let task = block_on(async { Some(spawn(async {})) });
    let task = task.expect("no error").expect("a task");
    let _ = block_on(task);
}

#[test]
#[should_panic(expected = "its result is already taken")]
fn a_result_comes_once() {
    let _ = block_on(async {
        let mut task = spawn(async {});
        (&mut task).await;
        (&mut task).await;
    });
}

#[test]
#[should_panic(expected = "block_on cannot run inside block_on")]
fn block_on_does_not_nest() {
    let _ = block_on(async { block_on(async {}) });
}

#[test]
#[should_panic(expected = "spawn needs a block_on on this thread")]
fn spawn_needs_an_executor() {
    spawn(async {}).detach();
}

#[test]
fn a_task_prints_its_type() -> io::Result<()> {
    let text = block_on(async { format!("{:?}", spawn(async {})) })?;
    assert_eq!(text, "Task { .. }");
    Ok(())
}
