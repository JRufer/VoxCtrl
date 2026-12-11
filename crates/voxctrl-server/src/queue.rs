//! Who runs next: a fair queue in front of a pool of model workers.
//!
//! The server loads each model `workers` times (`[capacity]` in server.toml).
//! A request takes a [`Slot`] — one worker, its own until the slot is dropped
//! — before it runs. When every worker is busy, a dictation or a sentence to
//! speak waits here; a live-text pass does not wait at all.
//!
//! Three limits keep the wait short and shared out fairly:
//!
//! - `max_waiting`: past this many waiting requests the pool refuses (503)
//!   rather than let everyone's wait grow without end.
//! - `max_waiting_per_key`: one key may not hold more than this many places
//!   in the queue (429), so one busy client cannot crowd out the rest.
//! - `max_wait`: a request that has waited this long is given up (503), as
//!   its client has likely fallen back to another engine by then.
//!
//! When a worker frees up, the next request is the oldest one from the key
//! that has the fewest requests running: two people dictating share the
//! model evenly even if one of them queued ten requests first.
//!
//! Every refusal carries a `Retry-After` estimate: how long the queue ahead
//! takes to drain at the pool's recent pace.
//!
//! A request whose client hangs up while it waits leaves the queue at once
//! (its future is dropped), so the model never runs for nobody.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::oneshot;

/// How a request may wait for a worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// Queue behind others, within the pool's limits.
    Queue,
    /// Run only if a worker is free and nobody is waiting; never queue.
    IfIdle,
}

/// Why a request was not given a worker. Nothing was run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Every worker is busy and (for [`Wait::Queue`]) the queue is full, or
    /// the request waited `max_wait` without its turn coming.
    Busy { retry_after: u64 },
    /// This key already has `max_waiting_per_key` requests waiting.
    KeyBusy { retry_after: u64 },
}

/// The pool's limits. See the module docs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub workers: usize,
    pub max_waiting: usize,
    pub max_waiting_per_key: usize,
    pub max_wait: Duration,
}

impl Default for Limits {
    /// One worker and the queue the server had before `[capacity]` existed.
    fn default() -> Self {
        Self { workers: 1, max_waiting: 8, max_waiting_per_key: 4, max_wait: Duration::from_secs(30) }
    }
}

struct Waiter {
    id: u64,
    key: Arc<str>,
    reply: oneshot::Sender<usize>,
}

#[derive(Default)]
struct KeyState {
    running: usize,
    /// [`State::tick`] when this key was last given a worker.
    last_served: u64,
}

struct State {
    /// Current limits; [`Pool::resize`] changes them while the server runs.
    limits: Limits,
    /// Workers with nothing to do. All below `limits.workers`.
    free: Vec<usize>,
    /// Workers at or above `limits.workers`, removed by a resize while busy:
    /// they finish their request and are then not handed out again.
    retiring: Vec<usize>,
    /// In arrival order.
    waiting: Vec<Waiter>,
    /// Keys with a request running or waiting.
    keys: HashMap<Arc<str>, KeyState>,
    next_id: u64,
    /// Counts workers handed out, to order keys by when they were last served.
    tick: u64,
    /// Recent time a request held a worker, in seconds.
    pace: f64,
}

/// Upper bounds, in seconds, of the histogram buckets `/metrics` reports.
pub const BUCKETS: [f64; 10] = [0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0];

/// A Prometheus-style histogram: a count per bucket (not cumulative), the sum
/// in milliseconds and the count.
#[derive(Default)]
pub struct Histogram {
    buckets: [AtomicU64; BUCKETS.len() + 1],
    sum_ms: AtomicU64,
    count: AtomicU64,
}

impl Histogram {
    fn observe(&self, took: Duration) {
        let secs = took.as_secs_f64();
        let i = BUCKETS.iter().position(|b| secs <= *b).unwrap_or(BUCKETS.len());
        self.buckets[i].fetch_add(1, Ordering::Relaxed);
        self.sum_ms.fetch_add(took.as_millis() as u64, Ordering::Relaxed);
        self.count.fetch_add(1, Ordering::Relaxed);
    }

    /// Cumulative counts for each bucket in [`BUCKETS`], then `+Inf`.
    pub fn cumulative(&self) -> Vec<u64> {
        let mut total = 0;
        self.buckets
            .iter()
            .map(|b| {
                total += b.load(Ordering::Relaxed);
                total
            })
            .collect()
    }

    pub fn sum_secs(&self) -> f64 {
        self.sum_ms.load(Ordering::Relaxed) as f64 / 1000.0
    }

    pub fn sum_ms(&self) -> u64 {
        self.sum_ms.load(Ordering::Relaxed)
    }

    pub fn count(&self) -> u64 {
        self.count.load(Ordering::Relaxed)
    }
}

/// Counters for `/metrics`. Only ever increase.
#[derive(Default)]
pub struct Counters {
    /// Given a worker (at once or after waiting).
    pub admitted: AtomicU64,
    /// Had to wait for one.
    pub queued: AtomicU64,
    /// Refused: the queue was full, or a live pass found no idle worker.
    pub refused_busy: AtomicU64,
    /// Refused: the key had too many requests waiting.
    pub refused_key: AtomicU64,
    /// Waited `max_wait` and were given up.
    pub timed_out: AtomicU64,
    /// Left the queue because the client went away.
    pub abandoned: AtomicU64,
    /// Time from arrival to getting a worker.
    pub wait: Histogram,
    /// Time a worker was held.
    pub service: Histogram,
}

/// A snapshot for `/metrics`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Load {
    pub workers: usize,
    pub busy: usize,
    pub waiting: usize,
}

pub struct Pool {
    name: &'static str,
    state: Mutex<State>,
    pub counters: Counters,
}

impl Pool {
    pub fn new(name: &'static str, limits: Limits) -> Arc<Self> {
        let workers = limits.workers.max(1);
        let limits = Limits { workers, ..limits };
        Arc::new(Self {
            name,
            state: Mutex::new(State {
                limits,
                // Popped from the end: worker 0 is handed out first.
                free: (0..workers).rev().collect(),
                retiring: Vec::new(),
                waiting: Vec::new(),
                keys: HashMap::new(),
                next_id: 0,
                tick: 0,
                pace: 1.0,
            }),
            counters: Counters::default(),
        })
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn load(&self) -> Load {
        let state = self.lock();
        Load {
            workers: state.limits.workers,
            busy: state.limits.workers - state.free.len() + state.retiring.len(),
            waiting: state.waiting.len(),
        }
    }

    /// Workers removed by [`Pool::resize`] that are still finishing a request.
    pub fn retiring(&self) -> usize {
        self.lock().retiring.len()
    }

    /// The limits in force now.
    pub fn limits(&self) -> Limits {
        self.lock().limits
    }

    /// Change the limits while the server runs. Workers added are handed to
    /// waiting requests at once (the caller must have their models ready
    /// first); workers removed that are busy finish their request and are
    /// then retired, so nothing running is cut short.
    pub fn resize(&self, limits: Limits) {
        let mut state = self.lock();
        let old = state.limits.workers;
        let new = limits.workers.max(1);
        state.limits = Limits { workers: new, ..limits };
        if new < old {
            for i in new..old {
                if !state.free.contains(&i) && !state.retiring.contains(&i) {
                    state.retiring.push(i);
                }
            }
            state.free.retain(|w| *w < new);
        } else {
            for i in old..new {
                if let Some(at) = state.retiring.iter().position(|w| *w == i) {
                    // Still busy from before it was removed: it comes back
                    // when that request ends.
                    state.retiring.remove(at);
                } else {
                    self.hand_on(&mut state, i);
                }
            }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        // A panic while the lock was held cannot leave `State` half-changed
        // in a way that matters more than stopping the server would.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Seconds until a request joining the back of the queue could expect to
    /// start: the queue ahead, shared among the workers, at the recent pace.
    fn retry_after(&self, state: &State) -> u64 {
        let ahead = (state.waiting.len() + 1) as f64 / state.limits.workers as f64;
        (ahead * state.pace).ceil().clamp(1.0, 60.0) as u64
    }

    /// Ask for a worker for `key` (whoever is asking: a key id, or a client).
    pub fn enter(self: &Arc<Self>, key: &str, wait: Wait) -> Result<Entry, Refusal> {
        let arrived = Instant::now();
        let mut state = self.lock();
        let key: Arc<str> = key.into();
        if state.waiting.is_empty() {
            if let Some(worker) = state.free.pop() {
                Self::start_running(&mut state, &key);
                drop(state);
                self.counters.admitted.fetch_add(1, Ordering::Relaxed);
                self.counters.wait.observe(Duration::ZERO);
                return Ok(Entry::Ready(Slot::new(self.clone(), worker, key)));
            }
        }
        if wait == Wait::IfIdle || state.waiting.len() >= state.limits.max_waiting {
            self.counters.refused_busy.fetch_add(1, Ordering::Relaxed);
            return Err(Refusal::Busy { retry_after: self.retry_after(&state) });
        }
        let mine = state.waiting.iter().filter(|w| w.key == key).count();
        if mine >= state.limits.max_waiting_per_key {
            self.counters.refused_key.fetch_add(1, Ordering::Relaxed);
            return Err(Refusal::KeyBusy { retry_after: self.retry_after(&state) });
        }
        let id = state.next_id;
        state.next_id += 1;
        let (reply, answer) = oneshot::channel();
        state.waiting.push(Waiter { id, key: key.clone(), reply });
        drop(state);
        self.counters.queued.fetch_add(1, Ordering::Relaxed);
        Ok(Entry::Queued(Pending { pool: self.clone(), id, key, answer: Some(answer), arrived, expired: false }))
    }

    /// Give `worker` to the next waiter: from the key with the fewest
    /// requests running, then the one served longest ago (round robin), then
    /// the oldest request of that key. Or mark it free if nobody is waiting.
    fn hand_on(&self, state: &mut State, worker: usize) {
        if worker >= state.limits.workers {
            // Removed by a resize while it was busy.
            state.retiring.retain(|w| *w != worker);
            return;
        }
        loop {
            let next = state
                .waiting
                .iter()
                .enumerate()
                .min_by_key(|(i, w)| {
                    let key = state.keys.get(&w.key);
                    (key.map_or(0, |k| k.running), key.map_or(0, |k| k.last_served), *i)
                })
                .map(|(i, _)| i);
            let Some(i) = next else {
                state.free.push(worker);
                return;
            };
            let waiter = state.waiting.remove(i);
            // Counted as running before the waiter wakes, so the next choice
            // already sees it.
            Self::start_running(state, &waiter.key);
            if waiter.reply.send(worker).is_ok() {
                return;
            }
            // Its client went away between being chosen and now.
            Self::stop_running(state, &waiter.key);
        }
    }

    fn start_running(state: &mut State, key: &Arc<str>) {
        state.tick += 1;
        let tick = state.tick;
        let entry = state.keys.entry(key.clone()).or_default();
        entry.running += 1;
        entry.last_served = tick;
    }

    fn stop_running(state: &mut State, key: &Arc<str>) {
        if let Some(entry) = state.keys.get_mut(key) {
            entry.running = entry.running.saturating_sub(1);
            // Forget a key with nothing running or waiting, so the map stays
            // as small as the current load.
            if entry.running == 0 && !state.waiting.iter().any(|w| &w.key == key) {
                state.keys.remove(key);
            }
        }
    }

    fn release(&self, worker: usize, key: &Arc<str>, held: Option<Duration>) {
        let mut state = self.lock();
        Self::stop_running(&mut state, key);
        if let Some(held) = held {
            // A moving average, so Retry-After follows the recent load.
            state.pace = 0.8 * state.pace + 0.2 * held.as_secs_f64().max(0.01);
        }
        self.hand_on(&mut state, worker);
    }
}

/// The answer to [`Pool::enter`].
pub enum Entry {
    Ready(Slot),
    Queued(Pending),
}

impl Entry {
    /// Wait for the worker (asynchronously). Dropping the future leaves the
    /// queue.
    pub async fn ready(self) -> Result<Slot, Refusal> {
        match self {
            Self::Ready(slot) => Ok(slot),
            Self::Queued(pending) => pending.wait().await,
        }
    }

    /// Wait for the worker on this thread. Not on the async runtime. For
    /// tests, which drive the engine from plain threads.
    #[cfg(test)]
    pub fn ready_blocking(self) -> Result<Slot, Refusal> {
        match self {
            Self::Ready(slot) => Ok(slot),
            Self::Queued(pending) => pending.wait_blocking(),
        }
    }
}

/// A place in the queue. Dropping it gives the place up.
pub struct Pending {
    pool: Arc<Pool>,
    id: u64,
    key: Arc<str>,
    answer: Option<oneshot::Receiver<usize>>,
    arrived: Instant,
    /// Given up for waiting too long, which is not the client leaving.
    expired: bool,
}

impl Pending {
    async fn wait(mut self) -> Result<Slot, Refusal> {
        let max_wait = self.pool.lock().limits.max_wait;
        let answer = self.answer.as_mut().expect("answered only once");
        let got = tokio::time::timeout(max_wait, answer).await;
        match got {
            Ok(Ok(worker)) => Ok(self.admitted(worker)),
            // The sender is never dropped unanswered while queued (see
            // `hand_on`), so this is the timeout.
            _ => Err(self.timed_out()),
        }
    }

    #[cfg(test)]
    fn wait_blocking(mut self) -> Result<Slot, Refusal> {
        let answer = self.answer.take().expect("answered only once");
        match answer.blocking_recv() {
            Ok(worker) => Ok(self.admitted(worker)),
            Err(_) => Err(self.timed_out()),
        }
    }

    fn admitted(mut self, worker: usize) -> Slot {
        self.answer = None;
        self.pool.counters.admitted.fetch_add(1, Ordering::Relaxed);
        self.pool.counters.wait.observe(self.arrived.elapsed());
        Slot::new(self.pool.clone(), worker, self.key.clone())
    }

    fn timed_out(mut self) -> Refusal {
        self.expired = true;
        self.pool.counters.timed_out.fetch_add(1, Ordering::Relaxed);
        let state = self.pool.lock();
        let retry_after = self.pool.retry_after(&state);
        drop(state);
        // `Drop` takes it out of the queue, or hands on a worker that
        // arrived just too late.
        Refusal::Busy { retry_after }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let Some(mut answer) = self.answer.take() else { return };
        let mut state = self.pool.lock();
        if let Some(i) = state.waiting.iter().position(|w| w.id == self.id) {
            state.waiting.remove(i);
            // Its key may now have nothing running or waiting.
            if state.keys.get(&self.key).is_some_and(|k| k.running == 0)
                && !state.waiting.iter().any(|w| w.key == self.key)
            {
                state.keys.remove(&self.key);
            }
            drop(state);
            if !self.expired {
                self.pool.counters.abandoned.fetch_add(1, Ordering::Relaxed);
            }
            return;
        }
        // Already chosen: the worker was sent (under the lock we now hold)
        // but never taken up. Pass it on.
        if let Ok(worker) = answer.try_recv() {
            Pool::stop_running(&mut state, &self.key);
            self.pool.hand_on(&mut state, worker);
        }
    }
}

/// A worker, held. Dropping it hands the worker to the next request.
pub struct Slot {
    pool: Arc<Pool>,
    worker: usize,
    key: Arc<str>,
    since: Instant,
    /// Whether the time it was held says anything about the model's pace.
    timed: bool,
}

impl Slot {
    fn new(pool: Arc<Pool>, worker: usize, key: Arc<str>) -> Self {
        Self { pool, worker, key, since: Instant::now(), timed: true }
    }

    /// Which of the pool's workers this is, from 0.
    pub fn worker(&self) -> usize {
        self.worker
    }

    /// Leave this request out of the pace estimate (it did not run the
    /// model: silence, a cancelled live pass).
    pub fn untimed(&mut self) {
        self.timed = false;
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let held = self.since.elapsed();
        if self.timed {
            self.pool.counters.service.observe(held);
        }
        self.pool.release(self.worker, &self.key, self.timed.then_some(held));
    }
}

/// The pools' state in Prometheus' text format, for `/metrics`.
pub fn render_metrics(pools: &[&Pool]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let gauge = |out: &mut String, name: &str, help: &str, value: &dyn Fn(&Pool) -> String| {
        let _ = writeln!(out, "# HELP {name} {help}\n# TYPE {name} gauge");
        for pool in pools {
            let _ = writeln!(out, "{name}{{pool=\"{}\"}} {}", pool.name, value(pool));
        }
    };
    gauge(&mut out, "voxctrl_pool_workers", "Model instances loaded.", &|p| p.load().workers.to_string());
    gauge(&mut out, "voxctrl_pool_busy", "Model instances running a request now.", &|p| p.load().busy.to_string());
    gauge(&mut out, "voxctrl_pool_waiting", "Requests waiting for a model instance.", &|p| {
        p.load().waiting.to_string()
    });
    gauge(&mut out, "voxctrl_pool_max_waiting", "Most requests that may wait.", &|p| {
        p.limits().max_waiting.to_string()
    });

    let _ = writeln!(
        out,
        "# HELP voxctrl_pool_requests_total Requests by what became of them.\n# TYPE voxctrl_pool_requests_total counter"
    );
    for pool in pools {
        let c = &pool.counters;
        for (outcome, counter) in [
            ("admitted", &c.admitted),
            ("queued", &c.queued),
            ("refused_busy", &c.refused_busy),
            ("refused_key", &c.refused_key),
            ("timed_out", &c.timed_out),
            ("abandoned", &c.abandoned),
        ] {
            let _ = writeln!(
                out,
                "voxctrl_pool_requests_total{{pool=\"{}\",outcome=\"{outcome}\"}} {}",
                pool.name,
                counter.load(Ordering::Relaxed)
            );
        }
    }

    for (name, help, pick) in [
        (
            "voxctrl_pool_wait_seconds",
            "Time from arrival to getting a model instance.",
            (|c: &Counters| &c.wait) as fn(&Counters) -> &Histogram,
        ),
        ("voxctrl_pool_service_seconds", "Time a model instance was held.", |c: &Counters| &c.service),
    ] {
        let _ = writeln!(out, "# HELP {name} {help}\n# TYPE {name} histogram");
        for pool in pools {
            let h = pick(&pool.counters);
            let cumulative = h.cumulative();
            for (bound, count) in BUCKETS.iter().map(|b| b.to_string()).chain(["+Inf".to_string()]).zip(cumulative) {
                let _ = writeln!(out, "{name}_bucket{{pool=\"{}\",le=\"{bound}\"}} {count}", pool.name);
            }
            let _ = writeln!(out, "{name}_sum{{pool=\"{}\"}} {:.3}", pool.name, h.sum_secs());
            let _ = writeln!(out, "{name}_count{{pool=\"{}\"}} {}", pool.name, h.count());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool(workers: usize, max_waiting: usize, per_key: usize) -> Arc<Pool> {
        Pool::new(
            "test",
            Limits { workers, max_waiting, max_waiting_per_key: per_key, max_wait: Duration::from_secs(5) },
        )
    }

    fn ready(entry: Result<Entry, Refusal>) -> Slot {
        match entry {
            Ok(Entry::Ready(slot)) => slot,
            Ok(Entry::Queued(_)) => panic!("queued, expected a worker at once"),
            Err(e) => panic!("refused: {e:?}"),
        }
    }

    fn queued(entry: Result<Entry, Refusal>) -> Pending {
        match entry {
            Ok(Entry::Queued(p)) => p,
            Ok(Entry::Ready(_)) => panic!("expected to queue"),
            Err(e) => panic!("refused: {e:?}"),
        }
    }

    #[test]
    fn each_worker_is_handed_out_once() {
        let pool = pool(3, 8, 8);
        let slots: Vec<Slot> = (0..3).map(|_| ready(pool.enter("a", Wait::Queue))).collect();
        let mut workers: Vec<usize> = slots.iter().map(Slot::worker).collect();
        workers.sort();
        assert_eq!(workers, [0, 1, 2]);
        assert_eq!(pool.load(), Load { workers: 3, busy: 3, waiting: 0 });
        drop(slots);
        assert_eq!(pool.load(), Load { workers: 3, busy: 0, waiting: 0 });
    }

    fn limits(workers: usize) -> Limits {
        Limits { workers, max_waiting: 8, max_waiting_per_key: 8, max_wait: Duration::from_secs(5) }
    }

    #[test]
    fn growing_the_pool_serves_the_queue_at_once() {
        let pool = pool(1, 8, 8);
        let _a = ready(pool.enter("a", Wait::Queue));
        let waiting = queued(pool.enter("b", Wait::Queue));
        pool.resize(limits(3));
        let b = waiting.wait_blocking().unwrap();
        assert_eq!(b.worker(), 1);
        assert_eq!(pool.load(), Load { workers: 3, busy: 2, waiting: 0 });
        assert_eq!(ready(pool.enter("c", Wait::Queue)).worker(), 2);
    }

    #[test]
    fn shrinking_the_pool_lets_busy_workers_finish_then_retires_them() {
        let pool = pool(3, 8, 8);
        let slots: Vec<Slot> = (0..3).map(|_| ready(pool.enter("a", Wait::Queue))).collect();
        pool.resize(limits(1));
        assert_eq!(pool.load(), Load { workers: 1, busy: 3, waiting: 0 });
        let waiting = queued(pool.enter("b", Wait::Queue));
        let mut slots = slots.into_iter();
        let (w0, w1, w2) = (slots.next().unwrap(), slots.next().unwrap(), slots.next().unwrap());
        // Retired workers are not handed on to the waiting request.
        drop(w2);
        drop(w1);
        assert_eq!(pool.load(), Load { workers: 1, busy: 1, waiting: 1 });
        drop(w0);
        assert_eq!(waiting.wait_blocking().unwrap().worker(), 0);
        assert_eq!(pool.load(), Load { workers: 1, busy: 0, waiting: 0 });
        assert_eq!(pool.limits().max_waiting, 8);
    }

    #[test]
    fn a_worker_removed_and_added_back_while_busy_is_not_handed_out_twice() {
        let pool = pool(2, 8, 8);
        let _w0 = ready(pool.enter("a", Wait::Queue));
        let w1 = ready(pool.enter("a", Wait::Queue));
        pool.resize(limits(1));
        pool.resize(limits(2));
        // Worker 1 is still busy, so nothing is free.
        assert!(matches!(pool.enter("c", Wait::IfIdle), Err(Refusal::Busy { .. })));
        drop(w1);
        assert_eq!(ready(pool.enter("c", Wait::Queue)).worker(), 1);
    }

    #[test]
    fn a_live_pass_takes_only_an_idle_worker() {
        let pool = pool(2, 8, 8);
        let a = ready(pool.enter("a", Wait::IfIdle));
        let b = ready(pool.enter("b", Wait::Queue));
        assert!(matches!(pool.enter("c", Wait::IfIdle), Err(Refusal::Busy { .. })));
        // Someone waits; when a worker frees up it goes to them, and a live
        // pass may not jump in meanwhile.
        let waiting = queued(pool.enter("d", Wait::Queue));
        assert!(matches!(pool.enter("c", Wait::IfIdle), Err(Refusal::Busy { .. })));
        drop(a);
        let d = waiting.wait_blocking().unwrap();
        drop(b);
        assert!(matches!(pool.enter("c", Wait::IfIdle), Ok(Entry::Ready(_))));
        drop(d);
    }

    #[test]
    fn a_full_queue_refuses_with_a_retry_estimate() {
        let pool = pool(1, 2, 8);
        let _running = ready(pool.enter("a", Wait::Queue));
        let _w1 = queued(pool.enter("b", Wait::Queue));
        let _w2 = queued(pool.enter("c", Wait::Queue));
        let refused = pool.enter("d", Wait::Queue).err().unwrap();
        assert!(matches!(refused, Refusal::Busy { retry_after } if retry_after >= 1), "{refused:?}");
        assert_eq!(pool.counters.refused_busy.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn one_key_cannot_fill_the_queue() {
        let pool = pool(1, 8, 2);
        let _running = ready(pool.enter("greedy", Wait::Queue));
        let _w1 = queued(pool.enter("greedy", Wait::Queue));
        let _w2 = queued(pool.enter("greedy", Wait::Queue));
        assert!(matches!(pool.enter("greedy", Wait::Queue), Err(Refusal::KeyBusy { .. })));
        // Somebody else still gets in.
        let _other = queued(pool.enter("polite", Wait::Queue));
    }

    #[test]
    fn the_next_worker_goes_to_the_key_with_least_running() {
        let pool = pool(2, 8, 8);
        let a1 = ready(pool.enter("a", Wait::Queue));
        let _b1 = ready(pool.enter("b", Wait::Queue));
        // "a" queues twice first, then "c" once.
        let a2 = queued(pool.enter("a", Wait::Queue));
        let a3 = queued(pool.enter("a", Wait::Queue));
        let c1 = queued(pool.enter("c", Wait::Queue));
        // a1 ends. Neither "a" nor "c" has anything running, but "a" was
        // just served and "c" never was: "c" goes first, though it came last.
        drop(a1);
        let c1 = c1.wait_blocking().unwrap();
        assert_eq!(pool.load().waiting, 2);
        // Then "a" gets its turn, in its own order.
        drop(c1);
        let a2 = a2.wait_blocking().unwrap();
        drop(a2);
        drop(a3.wait_blocking().unwrap());
    }

    #[test]
    fn leaving_the_queue_frees_the_place_and_never_strands_a_worker() {
        let pool = pool(1, 8, 8);
        let running = ready(pool.enter("a", Wait::Queue));
        let gone = queued(pool.enter("b", Wait::Queue));
        drop(gone);
        assert_eq!(pool.load().waiting, 0);
        assert_eq!(pool.counters.abandoned.load(Ordering::Relaxed), 1);

        // Chosen, then dropped before taking the worker up: it is passed on.
        let chosen = queued(pool.enter("b", Wait::Queue));
        let next = queued(pool.enter("c", Wait::Queue));
        drop(running);
        drop(chosen);
        let c = next.wait_blocking().unwrap();
        drop(c);
        assert_eq!(pool.load(), Load { workers: 1, busy: 0, waiting: 0 });
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_that_waits_too_long_is_given_up() {
        let pool = pool(1, 8, 8);
        let _running = ready(pool.enter("a", Wait::Queue));
        let waiting = pool.enter("b", Wait::Queue).unwrap();
        let refused = waiting.ready().await.err().unwrap();
        assert!(matches!(refused, Refusal::Busy { .. }));
        assert_eq!(pool.counters.timed_out.load(Ordering::Relaxed), 1);
        assert_eq!(pool.load().waiting, 0);
    }

    #[test]
    fn metrics_name_each_pool() {
        let stt = Pool::new("transcription", Limits::default());
        let tts = Pool::new("speech", Limits { workers: 2, ..Limits::default() });
        drop(ready(stt.enter("a", Wait::Queue)));
        let text = render_metrics(&[&stt, &tts]);
        assert!(text.contains("voxctrl_pool_workers{pool=\"speech\"} 2"), "{text}");
        assert!(text.contains("voxctrl_pool_requests_total{pool=\"transcription\",outcome=\"admitted\"} 1"), "{text}");
        assert!(text.contains("voxctrl_pool_wait_seconds_bucket{pool=\"transcription\",le=\"+Inf\"} 1"), "{text}");
        assert!(text.contains("voxctrl_pool_service_seconds_count{pool=\"transcription\"} 1"), "{text}");
    }
}
