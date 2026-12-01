//! The OS threads that run Relay's network work: the async runtime's workers. The app raises them to audio priority
//! while a share runs. They ran at the default priority, and on a busy phone they were kept off the CPU for up to
//! 190 ms while the capture thread, at audio priority, waited on them (2026-11-15 replays).

use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Runs `f` on up to `n` different worker threads of `rt` and returns what each gave. Each task holds its worker
/// until all `n` have started or `wait` has passed, so no worker takes two of them. Call it from outside the runtime:
/// a task spawned there goes to the shared queue, which every worker takes from. Busy workers give fewer results.
pub(crate) fn on_each_worker<T: Send + 'static>(
    rt: &tokio::runtime::Handle,
    n: usize,
    wait: Duration,
    f: fn() -> T,
) -> Vec<T> {
    let started = Arc::new((Mutex::new(0usize), Condvar::new()));
    let (tx, rx) = mpsc::channel();
    for _ in 0..n {
        let started = started.clone();
        let tx = tx.clone();
        rt.spawn(async move {
            let v = f();
            let (count, cv) = &*started;
            let mut k = count.lock().unwrap_or_else(|p| p.into_inner());
            *k += 1;
            cv.notify_all();
            let until = Instant::now() + wait;
            while *k < n {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                k = cv
                    .wait_timeout(k, left)
                    .unwrap_or_else(|p| p.into_inner())
                    .0;
            }
            drop(k);
            let _ = tx.send(v);
        });
    }
    drop(tx);
    let until = Instant::now() + wait * 2;
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(v) => out.push(v),
            Err(_) => break,
        }
    }
    out
}

/// This thread's id in the operating system, from `/proc/thread-self` (`<pid>/task/<tid>`); `None` elsewhere.
pub(crate) fn this_thread_id() -> Option<i32> {
    std::fs::read_link("/proc/thread-self")
        .ok()?
        .file_name()?
        .to_str()?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::time::{Duration, Instant};

    fn runtime(workers: usize) -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(workers)
            .build()
            .unwrap()
    }

    #[test]
    fn each_worker_is_visited_once() {
        let rt = runtime(2);
        let ids = on_each_worker(rt.handle(), 2, Duration::from_millis(500), || {
            std::thread::current().id()
        });
        let distinct: HashSet<_> = ids.iter().collect();
        assert_eq!(ids.len(), 2);
        assert_eq!(distinct.len(), 2, "two tasks, two different workers");
    }

    #[test]
    fn asking_for_more_workers_than_exist_ends_after_the_wait() {
        let rt = runtime(2);
        let began = Instant::now();
        let ids = on_each_worker(rt.handle(), 3, Duration::from_millis(200), || {
            std::thread::current().id()
        });
        let distinct: HashSet<_> = ids.iter().collect();
        assert!(distinct.len() <= 2, "{} threads", distinct.len());
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "{:?}",
            began.elapsed()
        );
    }

    #[test]
    fn a_thread_knows_its_os_id_where_the_system_tells_it() {
        assert_eq!(
            this_thread_id().is_some(),
            cfg!(any(target_os = "linux", target_os = "android"))
        );
    }
}
