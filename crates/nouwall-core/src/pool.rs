//! Slow work for a caller that must not wait, such as reading files for a page.
//! There are only threads while there is work.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

type Job<R> = Box<dyn FnOnce() -> R + Send>;

/// Every job comes with a ticket, which never leaves the pool: the caller gets it
/// back with the result, on its own thread.
pub struct Pool<T, R> {
    threads: usize,
    /// Called on any thread when `finished` has something new.
    wake: Box<dyn Fn() + Send + Sync>,
    state: Mutex<State<T, R>>,
}

struct State<T, R> {
    next: u64,
    waiting: VecDeque<(u64, Job<R>)>,
    tickets: HashMap<u64, T>,
    done: Vec<(u64, R)>,
    running: usize,
}

impl<T: Send + 'static, R: Send + 'static> Pool<T, R> {
    /// At most `threads` jobs run at the same time.
    pub fn new(threads: usize, wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        let state = State { next: 0, waiting: VecDeque::new(), tickets: HashMap::new(), done: Vec::new(), running: 0 };
        Arc::new(Self { threads, wake: Box::new(wake), state: Mutex::new(state) })
    }

    fn state(&self) -> MutexGuard<'_, State<T, R>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn add(self: &Arc<Self>, ticket: T, job: impl FnOnce() -> R + Send + 'static) {
        let mut s = self.state();
        let id = s.next;
        s.next += 1;
        s.tickets.insert(id, ticket);
        s.waiting.push_back((id, Box::new(job)));
        if s.running >= self.threads {
            return;
        }
        s.running += 1;
        drop(s);
        let pool = self.clone();
        if std::thread::Builder::new().name("pool".into()).spawn(move || pool.work()).is_err() {
            // Better late than never.
            self.work();
        }
    }

    fn work(&self) {
        loop {
            let mut s = self.state();
            let Some((id, job)) = s.waiting.pop_front() else {
                s.running -= 1;
                return;
            };
            drop(s);
            let result = job();
            let mut s = self.state();
            if s.tickets.contains_key(&id) {
                s.done.push((id, result));
                drop(s);
                (self.wake)();
            }
        }
    }

    /// The jobs done since the last call.
    pub fn finished(&self) -> Vec<(T, R)> {
        let mut s = self.state();
        let done = std::mem::take(&mut s.done);
        done.into_iter().filter_map(|(id, result)| Some((s.tickets.remove(&id)?, result))).collect()
    }

    /// Forget all jobs. One that runs already goes on, but its result is not kept.
    pub fn clear(&self) {
        let mut s = self.state();
        s.waiting.clear();
        s.done.clear();
        let tickets = std::mem::take(&mut s.tickets);
        drop(s);
        drop(tickets);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{channel, Receiver};
    use std::time::Duration;

    use super::*;

    fn pool(threads: usize) -> (Arc<Pool<u32, u32>>, Receiver<()>) {
        let (wake, woken) = channel();
        let wake = move || {
            let _ = wake.send(());
        };
        (Pool::new(threads, wake), woken)
    }

    const LONG: Duration = Duration::from_secs(10);

    #[test]
    fn every_ticket_comes_back_with_its_result() {
        let (p, woken) = pool(3);
        (0..50).for_each(|i| p.add(i, move || i * 2));
        let mut all = Vec::new();
        while all.len() < 50 {
            woken.recv_timeout(LONG).unwrap();
            all.extend(p.finished());
        }
        all.sort_unstable();
        assert_eq!(all, (0..50).map(|i| (i, i * 2)).collect::<Vec<_>>());
        while Arc::strong_count(&p) > 1 {
            std::thread::yield_now();
        }
        assert_eq!(p.state().running, 0, "no thread stays without work");
    }

    #[test]
    fn a_slow_job_holds_up_neither_the_caller_nor_the_others() {
        let (p, woken) = pool(2);
        let (go, wait) = channel();
        p.add(1, move || wait.recv_timeout(LONG).map_or(0, |()| 1));
        p.add(2, || 2);
        p.add(3, || 3);
        woken.recv_timeout(LONG).unwrap();
        woken.recv_timeout(LONG).unwrap();
        assert_eq!(p.finished(), [(2, 2), (3, 3)]);
        go.send(()).unwrap();
        woken.recv_timeout(LONG).unwrap();
        assert_eq!(p.finished(), [(1, 1)]);
    }

    #[test]
    fn nothing_comes_after_clear() {
        let (p, woken) = pool(1);
        let ((go, wait), (began, running)) = (channel(), channel());
        p.add(1, move || {
            began.send(()).unwrap();
            wait.recv_timeout(LONG).map_or(0, |()| 1)
        });
        p.add(2, || 2);
        running.recv_timeout(LONG).unwrap();
        p.clear();
        go.send(()).unwrap();
        while Arc::strong_count(&p) > 1 {
            std::thread::yield_now();
        }
        assert!(p.state().done.is_empty(), "a large file must not stay in memory");
        assert_eq!(p.finished(), []);
        p.add(3, || 3);
        while p.finished().is_empty() {
            woken.recv_timeout(LONG).unwrap();
        }
    }
}
