use std::{
    collections::VecDeque,
    fmt,
    panic::{self, AssertUnwindSafe},
    pin::Pin,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    task::{Context, Poll, Waker},
    thread,
    time::Duration,
};

/// The functions of all threads run here. A function mostly waits for a disk, so there can be more threads
/// than cores.
static POOL: Pool = Pool::new(64, Duration::from_secs(10));

type Job = Box<dyn FnOnce() + Send>;

/// Threads that start when there is work, and end after some time without any.
struct Pool {
    max_threads: usize,
    idle_time: Duration,
    state: Mutex<State>,
    has_job: Condvar,
}

struct State {
    jobs: VecDeque<Job>,
    threads: usize,
    /// The threads that wait for a job.
    idle: usize,
}

/// Runs a function that blocks, such as one that reads a file, on another thread.
///
/// The tasks of this thread go on in the meantime. At most 64 of these functions run at the same time, and the
/// others wait for their turn. If the system has no room for a new thread, this thread runs them itself. A
/// function runs to its end, also when nobody waits for the result any more.
///
/// ```
/// use hokuchi_runtime::{block_on, unblock};
///
/// let text = block_on(async { unblock(|| std::fs::read_to_string("Cargo.toml")).await })?;
/// assert!(text?.contains("[package]"));
/// # Ok::<(), std::io::Error>(())
/// ```
///
/// # Panics
///
/// The future panics if the function does.
pub fn unblock<T: Send + 'static>(function: impl FnOnce() -> T + Send + 'static) -> Unblock<T> {
    let answer = Arc::new(Mutex::new(Answer {
        result: None,
        waker: None,
    }));
    let sender = Arc::clone(&answer);
    POOL.run(Box::new(move || {
        let result = panic::catch_unwind(AssertUnwindSafe(function));
        let mut answer = lock(&sender);
        answer.result = Some(result);
        let waker = answer.waker.take();
        drop(answer);
        if let Some(waker) = waker {
            waker.wake();
        }
    }));
    Unblock(answer)
}

/// The future of [`unblock`].
#[must_use = "the function runs, but nobody gets its result"]
pub struct Unblock<T>(Arc<Mutex<Answer<T>>>);

struct Answer<T> {
    /// The error is what the function has panicked with.
    result: Option<thread::Result<T>>,
    waker: Option<Waker>,
}

impl<T> Future for Unblock<T> {
    type Output = T;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<T> {
        let mut answer = lock(&self.0);
        match answer.result.take() {
            Some(Ok(value)) => Poll::Ready(value),
            Some(Err(panic)) => {
                drop(answer);
                panic::resume_unwind(panic)
            }
            None => {
                answer.waker = Some(context.waker().clone());
                Poll::Pending
            }
        }
    }
}

impl<T> fmt::Debug for Unblock<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Unblock").finish_non_exhaustive()
    }
}

impl Pool {
    const fn new(max_threads: usize, idle_time: Duration) -> Self {
        let state = State {
            jobs: VecDeque::new(),
            threads: 0,
            idle: 0,
        };
        Self {
            max_threads,
            idle_time,
            state: Mutex::new(state),
            has_job: Condvar::new(),
        }
    }

    fn run(&'static self, job: Job) {
        let mut state = lock(&self.state);
        state.jobs.push_back(job);
        if state.jobs.len() <= state.idle || state.threads == self.max_threads {
            self.has_job.notify_one();
            return;
        }
        state.threads += 1;
        drop(state);
        let name = "hokuchi-blocking".to_owned();
        let thread = thread::Builder::new()
            .name(name)
            .spawn(|| self.work(self.idle_time));
        if thread.is_err() {
            // The system has no room for a thread. The jobs must not wait forever, so this one does them.
            self.work(Duration::ZERO);
        }
    }

    /// Does jobs until none comes for this time.
    fn work(&self, idle_time: Duration) {
        let mut state = lock(&self.state);
        loop {
            while let Some(job) = state.jobs.pop_front() {
                drop(state);
                job();
                state = lock(&self.state);
            }
            state.idle += 1;
            let waited = self
                .has_job
                .wait_timeout_while(state, idle_time, |state| state.jobs.is_empty());
            state = waited.unwrap_or_else(PoisonError::into_inner).0;
            state.idle -= 1;
            if state.jobs.is_empty() {
                state.threads -= 1;
                return;
            }
        }
    }
}

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Instant};

    fn threads(pool: &Pool) -> usize {
        lock(&pool.state).threads
    }

    #[track_caller]
    fn wait_until(is_done: impl Fn() -> bool) {
        let start = Instant::now();
        while !is_done() {
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_pool_has_a_limit() {
        static SMALL: Pool = Pool::new(2, Duration::from_secs(60));
        let (sender, receiver) = mpsc::channel();
        let gates: Vec<_> = (0..4)
            .map(|number| {
                let sender = sender.clone();
                let (open, gate) = mpsc::channel::<()>();
                SMALL.run(Box::new(move || {
                    sender.send(number).expect("the test waits");
                    gate.recv().expect("the test opens it");
                }));
                open
            })
            .collect();
        let mut started = [receiver.recv(), receiver.recv()].map(|number| number.expect("a job"));
        started.sort_unstable();
        assert_eq!(started, [0, 1]);
        assert_eq!(threads(&SMALL), 2);
        // The other jobs wait for a thread.
        assert!(receiver.recv_timeout(Duration::from_millis(20)).is_err());
        for (number, gate) in gates.iter().enumerate() {
            gate.send(()).expect("the job waits");
            if number < 2 {
                assert_eq!(receiver.recv(), Ok(number + 2));
            }
        }
    }

    #[test]
    fn an_idle_thread_takes_the_next_job() {
        static PATIENT: Pool = Pool::new(2, Duration::from_secs(60));
        let (sender, receiver) = mpsc::channel();
        for number in 0..2 {
            let sender = sender.clone();
            PATIENT.run(Box::new(move || {
                sender.send(number).expect("the test waits");
            }));
            assert_eq!(receiver.recv(), Ok(number));
            wait_until(|| lock(&PATIENT.state).idle == 1);
            assert_eq!(threads(&PATIENT), 1);
        }
    }

    #[test]
    fn an_idle_thread_ends_after_some_time() {
        static HASTY: Pool = Pool::new(2, Duration::from_millis(50));
        let (sender, receiver) = mpsc::channel();
        HASTY.run(Box::new(move || sender.send(()).expect("the test waits")));
        assert_eq!(receiver.recv(), Ok(()));
        wait_until(|| threads(&HASTY) == 0);
        assert_eq!(lock(&HASTY.state).idle, 0);
    }
}
