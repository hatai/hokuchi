use crate::{
    net::Sources,
    poller::{Events, Poller},
    time::{Key, Timers},
};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    fmt, io, mem,
    pin::{Pin, pin},
    rc::{Rc, Weak},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};

thread_local! {
    /// The executor of the [`block_on`] that runs on this thread.
    static CURRENT: RefCell<Option<Rc<Executor>>> = const { RefCell::new(None) };
}

pub fn current() -> Option<Rc<Executor>> {
    let current = CURRENT.try_with(|current| current.borrow().clone());
    // The thread is ending if this is an error.
    current.ok().flatten()
}

/// Runs a future to its end on this thread, together with the tasks that it spawns.
///
/// When the future ends, the remaining tasks are cancelled. The thread sleeps while there is nothing
/// to do. A panic of a task ends the call with that panic.
///
/// The error comes from the operating system, for example when no file descriptor is free.
///
/// ```
/// use hokuchi_runtime::{block_on, spawn};
///
/// let sum = block_on(async {
///     let first = spawn(async { 1 });
///     let second = spawn(async { 2 });
///     first.await + second.await
/// })?;
/// assert_eq!(sum, 3);
/// # Ok::<(), std::io::Error>(())
/// ```
///
/// # Panics
///
/// It panics inside another `block_on`, because it would stop the tasks of the outer one.
pub fn block_on<F: Future>(future: F) -> io::Result<F::Output> {
    let executor = Rc::new(Executor::new()?);
    let _running = Running::start(Rc::clone(&executor));
    executor.run(pin!(future))
}

/// Starts a future as a task on this thread. It runs whenever the other tasks wait.
///
/// The task is cancelled when the returned [`Task`] is dropped. The future does not need to be
/// [`Send`], because it never leaves the thread. For the same reason, no other thread can hold the
/// [`Task`]:
///
/// ```compile_fail,E0277
/// hokuchi_runtime::block_on(async {
///     let task = hokuchi_runtime::spawn(async {});
///     std::thread::spawn(move || drop(task));
/// });
/// ```
///
/// # Panics
///
/// It panics outside [`block_on`].
#[track_caller]
pub fn spawn<F>(future: F) -> Task<F::Output>
where
    F: Future + 'static,
{
    let executor = current().expect("spawn needs a block_on on this thread");
    let join = Rc::new(Join {
        output: Cell::new(None),
        waiter: Cell::new(None),
    });
    let finished = Rc::clone(&join);
    let id = executor.add(Box::pin(async move {
        finished.output.set(Some(future.await));
        if let Some(waiter) = finished.waiter.take() {
            waiter.wake();
        }
    }));
    let owner = Some((Rc::downgrade(&executor), id));
    Task { join, owner }
}

/// A task that [`spawn`] started. It is also the future of the task's result.
///
/// Dropping it cancels the task: the task does not run again, and everything that it owns is dropped. A
/// task that cancels itself first runs to its next `await`.
///
/// # Panics
///
/// Awaiting it panics when the end of [`block_on`] has cancelled the task, or when an earlier `await`
/// took the result.
#[must_use = "dropping the task cancels it, so await it or call `detach`"]
pub struct Task<T> {
    join: Rc<Join<T>>,
    /// It is `None` for a detached task.
    owner: Option<(Weak<Executor>, TaskId)>,
}

/// What a task and its handle share.
struct Join<T> {
    output: Cell<Option<T>>,
    waiter: Cell<Option<Waker>>,
}

impl<T> Task<T> {
    /// Lets the task run on its own, until it ends or [`block_on`] returns.
    pub fn detach(mut self) {
        self.owner = None;
    }
}

impl<T> Future for Task<T> {
    type Output = T;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<T> {
        match self.join.output.take() {
            Some(output) => Poll::Ready(output),
            // The task holds the other reference, so it is gone.
            None if Rc::strong_count(&self.join) == 1 => {
                panic!("the task was cancelled, or its result is already taken")
            }
            None => {
                self.join.waiter.set(Some(context.waker().clone()));
                Poll::Pending
            }
        }
    }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        if let Some((executor, id)) = self.owner.take()
            && let Some(executor) = executor.upgrade()
        {
            // The future is dropped here, when nothing of the executor is borrowed.
            drop(executor.remove(id));
        }
    }
}

impl<T> fmt::Debug for Task<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Task").finish_non_exhaustive()
    }
}

type BoxFuture = Pin<Box<dyn Future<Output = ()>>>;

pub struct Executor {
    slots: RefCell<Slots>,
    pub timers: RefCell<Timers>,
    pub sources: RefCell<Sources>,
    /// How many socket operations and ended timers the running task can still have before the others run.
    budget: Cell<u32>,
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Slots {
    list: Vec<Slot>,
    /// The indexes of the slots without a task.
    free: Vec<usize>,
}

/// A place for a task. Another task uses it again later.
#[derive(Default)]
struct Slot {
    /// How many tasks have left this slot. A waker of an old task does not wake the new one.
    generation: u64,
    /// It is `None` when there is no task, and while the task runs.
    task: Option<(BoxFuture, Arc<TaskWaker>)>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TaskId {
    index: usize,
    generation: u64,
}

/// Few enough that the other tasks do not wait long, and enough that a task is not stopped often.
const BUDGET: u32 = 128;

/// The future of `block_on` is in no slot.
const MAIN: TaskId = TaskId {
    index: usize::MAX,
    generation: 0,
};

/// The part of an executor that other threads use, to wake tasks.
struct Shared {
    poller: Poller,
    queue: Mutex<Queue>,
}

#[derive(Default)]
struct Queue {
    ready: VecDeque<Arc<TaskWaker>>,
    /// Whether the executor waits for the poller, so that a new task in the queue must end the wait.
    is_waiting: bool,
    /// Whether `block_on` has ended. A waker can live longer. In the queue, it would keep itself alive.
    is_closed: bool,
}

struct TaskWaker {
    id: TaskId,
    shared: Arc<Shared>,
    is_queued: AtomicBool,
}

impl Executor {
    fn new() -> io::Result<Self> {
        let shared = Shared {
            poller: Poller::new()?,
            queue: Mutex::default(),
        };
        Ok(Self {
            slots: RefCell::default(),
            timers: RefCell::default(),
            sources: RefCell::default(),
            budget: Cell::new(0),
            shared: Arc::new(shared),
        })
    }

    fn run<F: Future>(&self, mut future: Pin<&mut F>) -> io::Result<F::Output> {
        let main = self.waker(MAIN);
        main.wake_by_ref();
        let mut events = Events::with_capacity(1024);
        loop {
            // It runs only the tasks that are ready now. A task that is always ready must not stop the
            // timers and the sockets.
            for _ in 0..self.shared.start_round() {
                let Some(waker) = self.shared.next() else {
                    break;
                };
                // This comes before the poll, so that a wake during the poll is not lost.
                waker.is_queued.swap(false, Ordering::AcqRel);
                self.budget.set(BUDGET);
                if waker.id != MAIN {
                    self.run_task(waker.id);
                } else if let Poll::Ready(output) = poll(future.as_mut(), &main) {
                    return Ok(output);
                }
            }
            let mut timeout = self.fire_timers();
            if !self.shared.start_wait() {
                timeout = Some(Duration::ZERO);
            }
            self.shared.poller.wait(&mut events, timeout)?;
            self.shared.queue().is_waiting = false;
            self.wake_sockets(&events);
        }
    }

    pub fn poller(&self) -> &Poller {
        &self.shared.poller
    }

    /// Returns whether the running task can have one more socket operation or ended timer.
    pub fn spend(&self) -> bool {
        let left = self.budget.get().checked_sub(1);
        self.budget.set(left.unwrap_or(0));
        left.is_some()
    }

    /// Wakes the tasks that wait for the sockets of these events.
    fn wake_sockets(&self, events: &Events) {
        for event in events.iter() {
            // Nothing is borrowed during the wake, because it can call the code of a user.
            let source = self.sources.borrow().get(event.token);
            if let Some(source) = source {
                if event.has_more_after_short_read {
                    source.has_more_after_short_read.set(true);
                }
                if event.is_readable {
                    source.read.set_ready();
                }
                if event.is_writable {
                    source.write.set_ready();
                }
            }
        }
    }

    /// Wakes the tasks whose time is over, and returns the time until the next timer.
    fn fire_timers(&self) -> Option<Duration> {
        loop {
            let deadline = self.timers.borrow().next()?;
            if let Some(left) = deadline.checked_duration_since(Instant::now()) {
                return Some(left);
            }
            // Nothing is borrowed during the wake, because it can call the code of a user.
            let waker = self.timers.borrow_mut().pop()?;
            waker.wake();
        }
    }

    pub fn cancel_timer(&self, key: &Key) {
        let waker = self.timers.borrow_mut().remove(key);
        // The borrow has ended, because the drop can call the code of a user.
        drop(waker);
    }

    fn run_task(&self, id: TaskId) {
        // The future is out of its slot while it runs, so that it can spawn and cancel tasks.
        let task = self.slots.borrow_mut().get(id).and_then(Option::take);
        let Some((mut future, waker)) = task else {
            return;
        };
        let is_done = poll(future.as_mut(), &waker).is_ready();
        if is_done {
            self.remove(id);
        } else if let Some(slot) = self.slots.borrow_mut().get(id) {
            *slot = Some((future, waker));
            return;
        }
        // The task is done, or it was cancelled while it ran.
        drop(future);
    }

    fn add(&self, future: BoxFuture) -> TaskId {
        let id = self.slots.borrow_mut().reserve();
        let waker = self.waker(id);
        waker.wake_by_ref();
        if let Some(slot) = self.slots.borrow_mut().get(id) {
            *slot = Some((future, waker));
        }
        id
    }

    /// Frees the slot of a task. The caller drops the future, which can call the executor again.
    fn remove(&self, id: TaskId) -> Option<BoxFuture> {
        let mut slots = self.slots.borrow_mut();
        let task = slots.get(id)?.take();
        slots.release(id);
        task.map(|(future, _)| future)
    }

    fn remove_all(&self) {
        loop {
            // Dropping a future can spawn another task.
            let slots = mem::take(&mut *self.slots.borrow_mut());
            if slots.list.is_empty() {
                return;
            }
        }
    }

    fn waker(&self, id: TaskId) -> Arc<TaskWaker> {
        Arc::new(TaskWaker {
            id,
            shared: Arc::clone(&self.shared),
            is_queued: AtomicBool::new(false),
        })
    }
}

fn poll<F: Future + ?Sized>(future: Pin<&mut F>, waker: &Arc<TaskWaker>) -> Poll<F::Output> {
    let waker = Waker::from(Arc::clone(waker));
    future.poll(&mut Context::from_waker(&waker))
}

impl Slots {
    fn reserve(&mut self) -> TaskId {
        let index = self.free.pop().unwrap_or_else(|| {
            self.list.push(Slot::default());
            self.list.len() - 1
        });
        let generation = self.list[index].generation;
        TaskId { index, generation }
    }

    fn get(&mut self, id: TaskId) -> Option<&mut Option<(BoxFuture, Arc<TaskWaker>)>> {
        let slot = self.list.get_mut(id.index)?;
        (slot.generation == id.generation).then_some(&mut slot.task)
    }

    fn release(&mut self, id: TaskId) {
        self.list[id.index].generation += 1;
        self.free.push(id.index);
    }
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns how many tasks are ready.
    fn start_round(&self) -> usize {
        self.queue().ready.len()
    }

    fn next(&self) -> Option<Arc<TaskWaker>> {
        self.queue().ready.pop_front()
    }

    /// Returns whether no task is ready, so that the executor must wait for the poller.
    fn start_wait(&self) -> bool {
        let mut queue = self.queue();
        queue.is_waiting = queue.ready.is_empty();
        queue.is_waiting
    }

    fn close(&self) {
        *self.queue() = Queue {
            is_closed: true,
            ..Queue::default()
        };
    }
}

impl Wake for TaskWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        if self.is_queued.swap(true, Ordering::AcqRel) {
            return;
        }
        let mut queue = self.shared.queue();
        if queue.is_closed {
            return;
        }
        queue.ready.push_back(Arc::clone(self));
        let must_notify = mem::take(&mut queue.is_waiting);
        drop(queue);
        if must_notify {
            // It fails only if the kernel has no memory. The executor would then sleep forever.
            self.shared.poller.notify().expect("the poller wakes up");
        }
    }
}

/// Marks an executor as the one of this thread, until it is dropped.
struct Running {
    executor: Rc<Executor>,
}

impl Running {
    fn start(executor: Rc<Executor>) -> Self {
        CURRENT.with_borrow_mut(|current| {
            assert!(current.is_none(), "block_on cannot run inside block_on");
            *current = Some(Rc::clone(&executor));
        });
        Self { executor }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        /// It also runs when dropping a task panics.
        struct Close<'a>(&'a Executor);

        impl Drop for Close<'_> {
            fn drop(&mut self) {
                CURRENT.take();
                self.0.shared.close();
            }
        }

        // The tasks can still use the executor while they are dropped.
        let _close = Close(&self.executor);
        self.executor.remove_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::poll_fn;

    #[test]
    fn a_waker_that_outlives_block_on_frees_the_poller() -> io::Result<()> {
        for is_in_queue in [true, false] {
            let (waker, shared) = block_on(poll_fn(|context| {
                let current = current().expect("an executor");
                let waker = context.waker().clone();
                if is_in_queue {
                    waker.wake_by_ref();
                }
                Poll::Ready((waker, Arc::downgrade(&current.shared)))
            }))?;
            waker.wake_by_ref();
            assert!(shared.upgrade().is_some());
            drop(waker);
            assert!(shared.upgrade().is_none());
        }
        Ok(())
    }

    #[test]
    fn a_slot_is_used_again() -> io::Result<()> {
        block_on(async {
            for number in 0..100 {
                assert_eq!(spawn(async move { number }).await, number);
            }
            let current = current().expect("an executor");
            assert_eq!(current.slots.borrow().list.len(), 1);
        })
    }
}
