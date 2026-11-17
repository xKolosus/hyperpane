//! A small persistent thread pool for rasterising tiles ([`crate::skia::render_rects`]).
//!
//! Started lazily on the first job that has more than one tile, so an app whose damage is
//! always small (a keystroke, a caret) never pays for a thread. Workers sleep on a condition
//! variable between frames; the calling thread works too, so no core idles while it waits.
//! Jobs are indices `0..n` claimed from an atomic counter: a slow tile does not hold up the
//! others (work stealing in its simplest form).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

/// Threads the pool uses in all, the caller included: the machine's cores, at most eight
/// (more tiles than that cost more in replays than they gain).
pub fn threads() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| {
        if let Some(n) = std::env::var("HYPERPANE_THREADS").ok().and_then(|s| s.parse().ok()) {
            return usize::max(n, 1);
        }
        std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 8)
    })
}

type Job = Arc<dyn Fn(usize) + Send + Sync>;

struct Posted {
    /// The job's number, so a worker waking late never re-runs an old one.
    generation: u64,
    job: Option<(Job, Arc<Shared>)>,
}

struct Shared {
    n: usize,
    next: AtomicUsize,
    done: AtomicUsize,
    finished: Mutex<bool>,
    finished_cv: Condvar,
}

struct Pool {
    posted: Mutex<Posted>,
    cv: Condvar,
}

static POOL: OnceLock<Arc<Pool>> = OnceLock::new();

fn pool() -> &'static Arc<Pool> {
    POOL.get_or_init(|| {
        let pool = Arc::new(Pool { posted: Mutex::new(Posted { generation: 0, job: None }), cv: Condvar::new() });
        for i in 1..threads() {
            let p = pool.clone();
            std::thread::Builder::new().name(format!("hyperpane-raster-{i}")).spawn(move || worker(p)).ok();
        }
        pool
    })
}

fn worker(pool: Arc<Pool>) {
    let mut seen = 0u64;
    loop {
        let job = {
            let mut g = pool.posted.lock().unwrap();
            while g.generation == seen {
                g = pool.cv.wait(g).unwrap();
            }
            seen = g.generation;
            g.job.clone()
        };
        if let Some((f, shared)) = job {
            run_jobs(&f, &shared);
        }
    }
}

/// Claims and runs indices until none are left; the one that finishes the last job wakes
/// the caller.
fn run_jobs(f: &Job, shared: &Shared) {
    loop {
        let i = shared.next.fetch_add(1, Ordering::AcqRel);
        if i >= shared.n {
            return;
        }
        f(i);
        if shared.done.fetch_add(1, Ordering::AcqRel) + 1 == shared.n {
            *shared.finished.lock().unwrap() = true;
            shared.finished_cv.notify_all();
        }
    }
}

/// Runs `f(0..n)` on the pool and the calling thread, returning when every call is done.
/// `f` must not borrow anything that outlives the call: it is boxed and shared, so give it
/// `Arc`s or copies. With one thread (or one job) it just runs them in order.
pub fn run(n: usize, f: impl Fn(usize) + Send + Sync + 'static) {
    if n == 0 {
        return;
    }
    if n == 1 || threads() == 1 {
        for i in 0..n {
            f(i);
        }
        return;
    }
    let f: Job = Arc::new(f);
    let shared = Arc::new(Shared { n, next: AtomicUsize::new(0), done: AtomicUsize::new(0), finished: Mutex::new(false), finished_cv: Condvar::new() });
    let pool = pool();
    {
        let mut g = pool.posted.lock().unwrap();
        g.generation += 1;
        g.job = Some((f.clone(), shared.clone()));
        pool.cv.notify_all();
    }
    run_jobs(&f, &shared);
    let mut done = shared.finished.lock().unwrap();
    while !*done {
        done = shared.finished_cv.wait(done).unwrap();
    }
    // Nothing holds the job past this frame.
    let mut g = pool.posted.lock().unwrap();
    if g.job.as_ref().is_some_and(|(_, s)| Arc::ptr_eq(s, &shared)) {
        g.job = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    #[test]
    fn every_index_runs_once_and_the_call_waits_for_all_of_them() {
        for _ in 0..20 {
            let hits = Arc::new((0..97).map(|_| AtomicUsize::new(0)).collect::<Vec<_>>());
            let sum = Arc::new(AtomicU64::new(0));
            let (h, s) = (hits.clone(), sum.clone());
            run(97, move |i| {
                h[i].fetch_add(1, Ordering::Relaxed);
                // Uneven work, so indices are claimed out of order.
                let mut x = 0u64;
                for k in 0..(i % 7) * 1000 {
                    x = x.wrapping_mul(31).wrapping_add(k as u64);
                }
                s.fetch_add(x | 1, Ordering::Relaxed);
            });
            assert!(hits.iter().all(|h| h.load(Ordering::Relaxed) == 1));
            assert!(sum.load(Ordering::Relaxed) > 0);
        }
    }
}
