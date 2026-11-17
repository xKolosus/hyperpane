//! A small persistent thread pool for rasterising tiles ([`crate::skia::render_rects`]).
//!
//! Workers are started on demand: a frame that asks for `k` threads ([`run_on`]) gets
//! `k - 1` workers, the ones alive woken one by one (each has its own condition variable)
//! and the missing ones started, each going straight to the frame that started it. So an
//! app whose frames are small never pays for a thread, and one that sits still gives its
//! threads back. The calling thread works too, so no core idles while it waits. Jobs are
//! indices `0..n` claimed from an atomic counter: a slow tile does not hold up the others
//! (work stealing in its simplest form).
//!
//! A job that panics does not hang the frame: the panic is caught on the thread that ran it,
//! the other jobs still run, and the panic is raised again on the calling thread once every
//! job is done (under `panic = "abort"`, a release binary's setting, the process aborts at
//! the panic itself, as any panic would).
//!
//! A worker idle for [`IDLE_TRIM`] after a job runs the functions given to [`on_idle`] on
//! its own thread, so per-thread buffers (a band's pixels, a stroke's rows) go back to the
//! system while the app sits still and stay warm while it animates. Idle a while longer it
//! exits, and its stack and thread-locals go too (a thread kept asleep holds about 240 KB):
//! [`IDLE_EXIT`] after the trim when it drew one frame (a form's first frame, a resize),
//! up to [`IDLE_EXIT_MAX`] when it has been drawing for a while (scrolling, an animation:
//! the user is likely to go on), since the frame that starts workers afresh is drawn by
//! fewer threads until they arrive (`starting_a_worker_costs_little` prints what that is).

use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long a worker waits without a job before it frees its per-thread buffers.
pub const IDLE_TRIM: Duration = Duration::from_millis(1000);

/// How long a worker waits after that, still without a job, before it exits, when all it
/// drew was a frame or two: the app is one whose frames are small (a form: its first
/// frame, a resize), and a sleeping thread is memory held for nothing. Not zero, so a
/// screen redrawn once a second (a clock, a poll) keeps its threads between frames.
pub const IDLE_EXIT: Duration = Duration::from_millis(250);

/// The longest a trimmed worker waits before it exits: one that has drawn frames over a
/// second or more (it waits [`IDLE_KEEP_FACTOR`] times the span of its frames, between
/// [`IDLE_EXIT`] and this). Starting threads again costs the first frame after the pause
/// about a millisecond (they arrive one by one while the others draw), so an app in use
/// keeps them through the user's pauses and gives them back when left alone.
pub const IDLE_EXIT_MAX: Duration = Duration::from_secs(10);

/// A trimmed worker stays this many times as long as its frames have spanned so far.
pub const IDLE_KEEP_FACTOR: u32 = 10;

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

/// Threads the pool may use in all, the caller included: the machine's cores, at most eight
/// (more tiles than that cost more in replays than they gain), or `HYPERPANE_THREADS`. How
/// many a frame uses is decided by its cost ([`run_on`], [`crate::skia::render_rects`]).
pub fn threads() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| {
        if let Some(n) = std::env::var("HYPERPANE_THREADS").ok().and_then(|s| s.parse().ok()) {
            return usize::max(n, 1);
        }
        std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 8)
    })
}

/// Worker threads started so far in this process (exited ones included): what the pool has
/// cost in threads. Zero for an app whose frames never needed one.
pub fn spawned() -> usize {
    SPAWNED.load(Ordering::Relaxed)
}

/// Worker threads alive now (sleeping between frames or working).
pub fn live() -> usize {
    POOL.get().map_or(0, |p| p.posted.lock().unwrap_or_else(|e| e.into_inner()).workers.len())
}

/// The most threads (the caller included) any [`run_on`] call used so far.
pub fn peak_threads() -> usize {
    PEAK.load(Ordering::Relaxed).max(1)
}

/// Threads (the caller included) the last [`run_on`] call used.
pub fn last_threads() -> usize {
    LAST.load(Ordering::Relaxed).max(1)
}

static SPAWNED: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static LAST: AtomicUsize = AtomicUsize::new(0);

type Job = Arc<dyn Fn(usize) + Send + Sync>;
type Panic = Box<dyn std::any::Any + Send>;

/// A worker's own wake-up call: the frame wakes exactly the workers it wants.
struct Worker {
    cv: Condvar,
}

struct Posted {
    /// The job's number, so a worker waking late never re-runs an old one.
    generation: u64,
    job: Option<(Job, Arc<Shared>)>,
    /// The workers alive, in the order they are woken.
    workers: Vec<Arc<Worker>>,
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
}

static POOL: OnceLock<Arc<Pool>> = OnceLock::new();

fn pool() -> &'static Arc<Pool> {
    POOL.get_or_init(|| Arc::new(Pool { posted: Mutex::new(Posted { generation: 0, job: None, workers: Vec::new() }) }))
}

/// Starts the thread of a worker already listed in the pool. `seen` is the generation
/// before the job that wanted it, so the job is the first thing it sees. If the system
/// refuses a thread the worker is taken off the list and the frame goes on without it.
fn start_worker(pool: &Arc<Pool>, me: Arc<Worker>, seen: u64) {
    let (p, w) = (pool.clone(), me.clone());
    let i = SPAWNED.fetch_add(1, Ordering::Relaxed) + 1;
    if std::thread::Builder::new().name(format!("hyperpane-raster-{i}")).spawn(move || worker(p, w, seen)).is_err() {
        SPAWNED.fetch_sub(1, Ordering::Relaxed);
        pool.posted.lock().unwrap_or_else(|e| e.into_inner()).workers.retain(|w| !Arc::ptr_eq(w, &me));
    }
}

fn worker(pool: Arc<Pool>, me: Arc<Worker>, mut seen: u64) {
    // Buffers may be held since the last job: trim them after IDLE_TRIM without one, and
    // leave a while after that: the longer this thread has been drawing, the longer.
    let mut warm = false;
    // The first and last job since the thread started.
    let mut drew: Option<(Instant, Instant)> = None;
    loop {
        let job = {
            let mut g = pool.posted.lock().unwrap_or_else(|e| e.into_inner());
            while g.generation == seen {
                let keep = drew.map_or(IDLE_EXIT, |(a, b)| ((b - a) * IDLE_KEEP_FACTOR).clamp(IDLE_EXIT, IDLE_EXIT_MAX));
                let (g2, t) = me.cv.wait_timeout(g, if warm { IDLE_TRIM } else { keep }).unwrap_or_else(|e| e.into_inner());
                g = g2;
                if t.timed_out() && g.generation == seen {
                    if warm {
                        drop(g);
                        trim_this_thread();
                        warm = false;
                        g = pool.posted.lock().unwrap_or_else(|e| e.into_inner());
                    } else {
                        // Nobody asked for this thread all that time: give it back.
                        g.workers.retain(|w| !Arc::ptr_eq(w, &me));
                        return;
                    }
                }
            }
            seen = g.generation;
            g.job.clone()
        };
        if let Some((f, shared)) = job {
            run_jobs(&f, &shared);
            warm = true;
            let now = Instant::now();
            drew = Some((drew.map_or(now, |d| d.0), now));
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

/// Runs `f(0..n)` on every thread the pool has ([`threads`]) and the calling thread,
/// returning when every call is done. [`run_on`] with a thread count sized to the work is
/// what the renderer uses.
pub fn run(n: usize, f: impl Fn(usize) + Send + Sync + 'static) {
    run_on(threads(), n, f)
}

/// Runs `f(0..n)` on `threads` threads in all (the calling thread and `threads - 1` workers,
/// woken one by one or started if they do not exist; never more than [`threads`]), returning
/// when every call is done. `f` must not borrow anything that outlives the call: it is boxed and
/// shared, so give it `Arc`s or copies. With one thread (or one job) it just runs them in
/// order, on the caller, waking nobody. If a call panics, the others still run and the
/// panic is raised again here afterwards.
pub fn run_on(threads: usize, n: usize, f: impl Fn(usize) + Send + Sync + 'static) {
    if n == 0 {
        return;
    }
    let k = threads.clamp(1, self::threads()).min(n);
    PEAK.fetch_max(k, Ordering::Relaxed);
    LAST.store(k, Ordering::Relaxed);
    if k == 1 {
        for i in 0..n {
            f(i);
        }
        return;
    }
    let f: Job = Arc::new(f);
    let shared = Arc::new(Shared { n, next: AtomicUsize::new(0), done: AtomicUsize::new(0), finished: Mutex::new(false), finished_cv: Condvar::new(), panicked: Mutex::new(None) });
    let pool = pool();
    let (wake, start, seen) = {
        let mut g = pool.posted.lock().unwrap_or_else(|e| e.into_inner());
        let seen = g.generation;
        g.generation += 1;
        g.job = Some((f.clone(), shared.clone()));
        let wake: Vec<Arc<Worker>> = g.workers.iter().take(k - 1).cloned().collect();
        let start: Vec<Arc<Worker>> = (wake.len()..k - 1).map(|_| Arc::new(Worker { cv: Condvar::new() })).collect();
        g.workers.extend(start.iter().cloned());
        (wake, start, seen)
    };
    // Woken with the lock released, so a worker waking does not stop at it; one that timed
    // out meanwhile checks the generation under the lock and takes the job all the same.
    for w in &wake {
        w.cv.notify_one();
    }
    // The missing ones are started after that: the workers alive are drawing already, and
    // each new one joins as soon as its thread runs.
    for w in start {
        start_worker(pool, w, seen);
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

    /// The pool is one per process: its tests run one at a time, so a count of workers or
    /// trims is one test's doing.
    static SERIAL: Mutex<()> = Mutex::new(());

    #[test]
    fn idle_workers_free_their_buffers_and_busy_ones_keep_them() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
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

    #[test]
    fn a_frame_starts_only_the_workers_it_asks_for() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        if threads() < 3 {
            return;
        }
        // Workers may exist from an earlier test in this process: count from here.
        let (before, live_before) = (spawned(), live());
        run_on(2, 16, |_| std::thread::sleep(Duration::from_millis(1)));
        let started = 1usize.saturating_sub(live_before);
        assert!(live() >= 1, "two threads: the caller and one worker");
        assert_eq!(spawned() - before, started, "one worker at most was started");
        run_on(1, 16, |_| {});
        assert_eq!(spawned() - before, started, "one thread: nobody started");
        assert_eq!(last_threads(), 1);
        assert!(peak_threads() >= 2);
    }

    /// Waits until every worker has left (each idle for IDLE_TRIM, then IDLE_EXIT or more:
    /// workers of an earlier test may have drawn for a while).
    fn wait_for_no_workers() {
        let t = std::time::Instant::now();
        while live() > 0 && t.elapsed() < IDLE_TRIM + IDLE_EXIT_MAX + Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn a_worker_draws_in_the_frame_that_started_it_and_leaves_when_idle() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        if threads() < 2 {
            return;
        }
        run_on(2, 8, |_| std::thread::sleep(Duration::from_millis(1)));
        wait_for_no_workers();
        assert_eq!(live(), 0, "idle workers exit");
        let caller = std::thread::current().id();
        let others = Arc::new(AtomicUsize::new(0));
        let (o, before) = (others.clone(), spawned());
        run_on(2, 32, move |_| {
            std::thread::sleep(Duration::from_millis(1));
            if std::thread::current().id() != caller {
                o.fetch_add(1, Ordering::Relaxed);
            }
        });
        assert_eq!(spawned() - before, 1, "one worker started");
        assert!(others.load(Ordering::Relaxed) > 0, "and it drew part of the frame that started it");
    }

    /// What a frame pays for its threads: the time until every thread is drawing, with the
    /// workers started (nobody alive) and with them woken. Printed (`--nocapture`); the
    /// figures are in docs/wiki/cpu-and-gpu.md.
    #[test]
    fn starting_a_worker_costs_little() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let k = threads();
        if k < 2 {
            return;
        }
        // k jobs, each holding its thread until all k have arrived (or 2 s: no hang if a
        // thread could not be started), so the call's time is the last thread's arrival.
        let all_arrive = move || {
            let arrived = Arc::new(AtomicUsize::new(0));
            let t = std::time::Instant::now();
            run_on(k, k, move |_| {
                arrived.fetch_add(1, Ordering::AcqRel);
                let t = std::time::Instant::now();
                while arrived.load(Ordering::Acquire) < k && t.elapsed() < Duration::from_secs(2) {
                    std::hint::spin_loop();
                }
            });
            t.elapsed().as_secs_f64() * 1e6
        };
        let (mut cold, mut warm) = (Vec::new(), Vec::new());
        for _ in 0..3 {
            wait_for_no_workers();
            cold.push(all_arrive());
            // Workers asleep on their condition variables, as between two frames.
            for _ in 0..10 {
                std::thread::sleep(Duration::from_millis(7));
                warm.push(all_arrive());
            }
        }
        let median = |v: &mut Vec<f64>| {
            v.sort_by(|a, b| a.total_cmp(b));
            v[v.len() / 2]
        };
        let (c, w) = (median(&mut cold), median(&mut warm));
        eprintln!("pool: {k} threads all drawing after {c:.0} us when {} are started, {w:.0} us when woken", k - 1);
        assert!(c < 50_000.0, "starting the workers took {c:.0} us");
    }

    use std::sync::atomic::AtomicU64;

    #[test]
    fn every_index_runs_once_and_the_call_waits_for_all_of_them() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        for round in 0..20 {
            let hits = Arc::new((0..97).map(|_| AtomicUsize::new(0)).collect::<Vec<_>>());
            let sum = Arc::new(AtomicU64::new(0));
            let (h, s) = (hits.clone(), sum.clone());
            let f = move |i: usize| {
                h[i].fetch_add(1, Ordering::Relaxed);
                // Uneven work, so indices are claimed out of order.
                let mut x = 0u64;
                for k in 0..(i % 7) * 1000 {
                    x = x.wrapping_mul(31).wrapping_add(k as u64);
                }
                s.fetch_add(x | 1, Ordering::Relaxed);
            };
            // Every width, the pool's maximum included.
            run_on(1 + round % threads(), 97, f);
            assert!(hits.iter().all(|h| h.load(Ordering::Relaxed) == 1));
            assert!(sum.load(Ordering::Relaxed) > 0);
        }
    }

    #[test]
    fn a_panicking_job_finishes_the_frame_and_is_raised_on_the_caller() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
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
