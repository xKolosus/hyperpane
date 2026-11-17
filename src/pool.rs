//! A small persistent thread pool for rasterising tiles ([`crate::skia::render_rects`]).
//!
//! Started lazily on the first job that has more than one tile, so an app whose damage is
//! always small (a keystroke, a caret) never pays for a thread. Workers sleep on a condition
//! variable between frames; the calling thread works too, so no core idles while it waits.
//! Jobs are indices `0..n` claimed from an atomic counter: a slow tile does not hold up the
//! others (work stealing in its simplest form).
//!
//! A job that panics does not hang the frame: the panic is caught on the thread that ran it,
//! the other jobs still run, and the panic is raised again on the calling thread once every
//! job is done (under `panic = "abort"`, a release binary's setting, the process aborts at
//! the panic itself, as any panic would).
//!
//! A worker idle for [`IDLE_TRIM`] after a job runs the functions given to [`on_idle`] on
//! its own thread, so per-thread buffers (a band's pixels, a stroke's rows) go back to the
//! system while the app sits still and stay warm while it animates.

use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

/// How long a worker waits without a job before it frees its per-thread buffers.
pub const IDLE_TRIM: Duration = Duration::from_millis(1000);

static TRIMS: Mutex<Vec<fn()>> = Mutex::new(Vec::new());

/// Runs `f` on each worker thread once it has been idle for [`IDLE_TRIM`] after a job: it
/// should free that thread's buffers (thread-locals). Registering the same `f` twice runs
/// it once.
pub fn on_idle(f: fn()) {
    let mut t = TRIMS.lock().unwrap_or_else(|e| e.into_inner());
    if !t.iter().any(|&g| g as usize == f as usize) {
        t.push(f);
    }
}

fn trim_this_thread() {
    let fs = TRIMS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for f in fs {
        f();
    }
}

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
type Panic = Box<dyn std::any::Any + Send>;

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
    /// The first panic a job raised, for the caller.
    panicked: Mutex<Option<Panic>>,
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
    // Buffers may be held since the last job: trim them after IDLE_TRIM without one.
    let mut warm = false;
    loop {
        let job = {
            let mut g = pool.posted.lock().unwrap_or_else(|e| e.into_inner());
            while g.generation == seen {
                if warm {
                    let (g2, t) = pool.cv.wait_timeout(g, IDLE_TRIM).unwrap_or_else(|e| e.into_inner());
                    g = g2;
                    if t.timed_out() && g.generation == seen {
                        drop(g);
                        trim_this_thread();
                        warm = false;
                        g = pool.posted.lock().unwrap_or_else(|e| e.into_inner());
                    }
                } else {
                    g = pool.cv.wait(g).unwrap_or_else(|e| e.into_inner());
                }
            }
            seen = g.generation;
            g.job.clone()
        };
        if let Some((f, shared)) = job {
            run_jobs(&f, &shared);
            warm = true;
        }
    }
}

/// Claims and runs indices until none are left; the one that finishes the last job wakes
/// the caller. A job's panic is kept for the caller; the index still counts as done, so
/// nobody waits forever.
fn run_jobs(f: &Job, shared: &Shared) {
    loop {
        let i = shared.next.fetch_add(1, Ordering::AcqRel);
        if i >= shared.n {
            return;
        }
        if let Err(p) = catch_unwind(AssertUnwindSafe(|| f(i))) {
            let mut slot = shared.panicked.lock().unwrap_or_else(|e| e.into_inner());
            if slot.is_none() {
                *slot = Some(p);
            }
        }
        if shared.done.fetch_add(1, Ordering::AcqRel) + 1 == shared.n {
            *shared.finished.lock().unwrap_or_else(|e| e.into_inner()) = true;
            shared.finished_cv.notify_all();
        }
    }
}

/// Runs `f(0..n)` on the pool and the calling thread, returning when every call is done.
/// `f` must not borrow anything that outlives the call: it is boxed and shared, so give it
/// `Arc`s or copies. With one thread (or one job) it just runs them in order. If a call
/// panics, the others still run and the panic is raised again here afterwards.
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
    let shared = Arc::new(Shared { n, next: AtomicUsize::new(0), done: AtomicUsize::new(0), finished: Mutex::new(false), finished_cv: Condvar::new(), panicked: Mutex::new(None) });
    let pool = pool();
    {
        let mut g = pool.posted.lock().unwrap_or_else(|e| e.into_inner());
        g.generation += 1;
        g.job = Some((f.clone(), shared.clone()));
        pool.cv.notify_all();
    }
    run_jobs(&f, &shared);
    let mut done = shared.finished.lock().unwrap_or_else(|e| e.into_inner());
    while !*done {
        done = shared.finished_cv.wait(done).unwrap_or_else(|e| e.into_inner());
    }
    drop(done);
    // Nothing holds the job past this frame.
    {
        let mut g = pool.posted.lock().unwrap_or_else(|e| e.into_inner());
        if g.job.as_ref().is_some_and(|(_, s)| Arc::ptr_eq(s, &shared)) {
            g.job = None;
        }
    }
    let panicked = shared.panicked.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(p) = panicked {
        resume_unwind(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static TRIMMED: AtomicUsize = AtomicUsize::new(0);
    fn count_trim() {
        TRIMMED.fetch_add(1, Ordering::Relaxed);
    }

    #[test]
    fn idle_workers_free_their_buffers_and_busy_ones_keep_them() {
        if threads() < 2 {
            return;
        }
        on_idle(count_trim);
        on_idle(count_trim); // registered once
        run(64, |_| std::thread::sleep(Duration::from_millis(2)));
        // Frames closer together than IDLE_TRIM: nothing is freed between them.
        let before = TRIMMED.load(Ordering::Relaxed);
        for _ in 0..3 {
            std::thread::sleep(IDLE_TRIM / 4);
            run(64, |_| std::thread::sleep(Duration::from_millis(1)));
        }
        let busy = TRIMMED.load(Ordering::Relaxed) - before;
        std::thread::sleep(IDLE_TRIM + Duration::from_millis(600));
        let idle = TRIMMED.load(Ordering::Relaxed) - before - busy;
        assert_eq!(busy, 0, "no trim while frames keep coming");
        assert!(idle >= 1 && idle <= threads() - 1, "each worker that ran trims once: {idle}");
    }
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

    #[test]
    fn a_panicking_job_finishes_the_frame_and_is_raised_on_the_caller() {
        if threads() == 1 {
            return;
        }
        // A quiet hook: the panic is expected, its message is not wanted in the test output.
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        for round in 0..5 {
            let hits = Arc::new((0..64).map(|_| AtomicUsize::new(0)).collect::<Vec<_>>());
            let h = hits.clone();
            let r = catch_unwind(AssertUnwindSafe(|| {
                run(64, move |i| {
                    h[i].fetch_add(1, Ordering::Relaxed);
                    if i == 7 + round {
                        panic!("job {i} failed");
                    }
                });
            }));
            let msg = r.expect_err("the job's panic reaches the caller");
            assert_eq!(msg.downcast_ref::<String>().map(String::as_str), Some(format!("job {} failed", 7 + round).as_str()));
            assert!(hits.iter().all(|h| h.load(Ordering::Relaxed) == 1), "every other job still ran");
        }
        // The pool is still whole: the next frame runs on every thread as before.
        let hits = Arc::new((0..32).map(|_| AtomicUsize::new(0)).collect::<Vec<_>>());
        let h = hits.clone();
        run(32, move |i| {
            h[i].fetch_add(1, Ordering::Relaxed);
        });
        assert!(hits.iter().all(|h| h.load(Ordering::Relaxed) == 1));
        std::panic::set_hook(hook);
    }
}
