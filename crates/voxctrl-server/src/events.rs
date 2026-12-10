//! What went wrong, kept where an operator (or a load test) can read it:
//! every warning and error the server logs, every panic, and whether the run
//! before this one ended without shutting down. Served at
//! `GET /admin/v1/events`.
//!
//! - **The log.** A tracing layer copies each `WARN` and `ERROR` line into a
//!   ring of the last [`CAPACITY`] events, numbered so a reader can ask for
//!   only the new ones (`?since=<seq>`). The lines are the ones already
//!   written to the log, which never hold audio or transcript text.
//! - **Panics.** A panic hook records the message and where it happened, and
//!   appends it to `crash.log` beside `server.toml`, so a panic that takes the
//!   whole process down is still there after a restart.
//! - **Runs that did not shut down.** `server.running` is written at start and
//!   removed on a clean stop. If it is still there at the next start, the
//!   previous run was killed (out of memory, `docker kill`, power) or crashed
//!   in native code where no panic hook runs; the first event of the new run
//!   says so, with the last panic from `crash.log` when there was one.

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tracing::field::{Field, Visit};
use tracing::{Level, Subscriber};
use tracing_subscriber::layer::Context;

/// Lines this module logs itself and records directly.
const OWN_TARGET: &str = "voxctrl_server::events";
/// How many events are kept.
pub const CAPACITY: usize = 2000;
/// `crash.log` is cut back to its newest half once it passes this size.
const CRASH_LOG_MAX: u64 = 256 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Event {
    /// Numbered from 1 for each run of the server.
    pub seq: u64,
    /// Unix time in milliseconds.
    pub t: u64,
    /// `error` or `warn`.
    pub level: &'static str,
    /// `log` (a logged warning or error), `panic`, or `previous_run` (the run
    /// before this one did not shut down cleanly).
    pub source: &'static str,
    /// The module that logged it, for `log`.
    pub target: String,
    pub message: String,
}

/// The run before this one, when it did not shut down cleanly.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PreviousRun {
    /// When it started, Unix ms.
    pub started_at: u64,
    pub version: String,
    pub pid: u32,
    /// The last panic it wrote to `crash.log`, if any.
    pub last_panic: Option<String>,
}

/// What `/admin/v1/events` answers.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    /// When this run started, Unix ms.
    pub started_at: u64,
    /// The newest `seq` so far (0 before anything happened).
    pub latest_seq: u64,
    /// Events older than the ring holds were dropped: `seq` values before
    /// this one are gone.
    pub oldest_seq: u64,
    pub previous_run: Option<PreviousRun>,
    /// Oldest first, after `since` when it was given.
    pub events: Vec<Event>,
}

struct Inner {
    next: u64,
    events: VecDeque<Event>,
    previous_run: Option<PreviousRun>,
    marker: Option<PathBuf>,
    crash_log: Option<PathBuf>,
}

pub struct Events {
    started_at: u64,
    inner: Mutex<Inner>,
}

static EVENTS: OnceLock<Events> = OnceLock::new();

/// The server's event log.
pub fn events() -> &'static Events {
    EVENTS.get_or_init(Events::new)
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[derive(Serialize, Deserialize)]
struct Marker {
    started_at: u64,
    version: String,
    pid: u32,
}

impl Events {
    fn new() -> Self {
        Self {
            started_at: now_ms(),
            inner: Mutex::new(Inner {
                next: 1,
                events: VecDeque::with_capacity(256),
                previous_run: None,
                marker: None,
                crash_log: None,
            }),
        }
    }

    pub fn record(&self, level: &'static str, source: &'static str, target: &str, message: String) {
        let mut inner = lock(&self.inner);
        let seq = inner.next;
        inner.next += 1;
        if inner.events.len() == CAPACITY {
            inner.events.pop_front();
        }
        inner.events.push_back(Event { seq, t: now_ms(), level, source, target: target.to_owned(), message });
    }

    pub fn report(&self, since: Option<u64>) -> Report {
        let inner = lock(&self.inner);
        Report {
            started_at: self.started_at,
            latest_seq: inner.next - 1,
            oldest_seq: inner.events.front().map_or(inner.next, |e| e.seq),
            previous_run: inner.previous_run.clone(),
            events: inner.events.iter().filter(|e| since.is_none_or(|s| e.seq > s)).cloned().collect(),
        }
    }

    /// At start: look for the previous run's marker, write this run's, and
    /// install the panic hook. `dir` is where `server.toml` lives.
    pub fn start_run(&'static self, dir: &Path) {
        let marker = dir.join("server.running");
        let crash_log = dir.join("crash.log");
        if let Ok(text) = std::fs::read_to_string(&marker) {
            if let Ok(m) = serde_json::from_str::<Marker>(&text) {
                let last_panic = last_panic_since(&crash_log, m.started_at);
                let message = format!(
                    "The previous run (version {}, process {}, started {}) ended without shutting down: it was \
                     killed (out of memory, docker kill, power loss) or crashed{}.",
                    m.version,
                    m.pid,
                    chrono::DateTime::from_timestamp_millis(m.started_at as i64)
                        .map(|d| d.format("%Y-%m-%d %H:%M:%S UTC").to_string())
                        .unwrap_or_else(|| m.started_at.to_string()),
                    match &last_panic {
                        Some(p) => format!(". Its last panic: {p}"),
                        None => " in native code, where no panic is recorded".to_owned(),
                    }
                );
                // Logged under its own target, which [`Layer`] skips, so it is
                // in the ring once, as what it is.
                tracing::error!(target: OWN_TARGET, "{message}");
                self.record("error", "previous_run", "", message);
                lock(&self.inner).previous_run =
                    Some(PreviousRun { started_at: m.started_at, version: m.version, pid: m.pid, last_panic });
            }
        }
        let this = Marker {
            started_at: self.started_at,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            pid: std::process::id(),
        };
        if let Err(e) = std::fs::write(&marker, serde_json::to_string(&this).unwrap_or_default()) {
            tracing::warn!("Could not write {}: {e}. A crash will not be noticed at the next start.", marker.display());
        }
        {
            let mut inner = lock(&self.inner);
            inner.marker = Some(marker);
            inner.crash_log = Some(crash_log);
        }
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let location = info.location().map(|l| format!(" at {}:{}", l.file(), l.line())).unwrap_or_default();
            let payload = info
                .payload()
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| info.payload().downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "(no message)".to_owned());
            let thread = std::thread::current().name().unwrap_or("unnamed").to_owned();
            let message = format!("thread '{thread}' panicked{location}: {payload}");
            events().record("error", "panic", "", message.clone());
            events().append_crash_log(&message);
            previous(info);
        }));
    }

    /// A clean stop: the next start will not report a crash.
    pub fn end_run(&self) {
        if let Some(marker) = lock(&self.inner).marker.take() {
            let _ = std::fs::remove_file(marker);
        }
    }

    fn append_crash_log(&self, message: &str) {
        let Some(path) = lock(&self.inner).crash_log.clone() else { return };
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > CRASH_LOG_MAX) {
            if let Ok(text) = std::fs::read_to_string(&path) {
                let keep = &text[text.len() / 2..];
                let keep = keep.find('\n').map_or("", |i| &keep[i + 1..]);
                let _ = std::fs::write(&path, keep);
            }
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "{} {}", now_ms(), message.replace('\n', " "));
        }
    }
}

/// The newest line of `crash.log` written at or after `since` (Unix ms).
fn last_panic_since(path: &Path, since: u64) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines().rev().find_map(|line| {
        let (t, message) = line.split_once(' ')?;
        (t.parse::<u64>().ok()? >= since).then(|| message.to_owned())
    })
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Copies `WARN` and `ERROR` log lines into [`events`].
pub struct Layer;

impl<S: Subscriber> tracing_subscriber::Layer<S> for Layer {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        let level = match *event.metadata().level() {
            Level::ERROR => "error",
            Level::WARN => "warn",
            _ => return,
        };
        if event.metadata().target() == OWN_TARGET {
            return;
        }
        let mut visitor = Message(String::new());
        event.record(&mut visitor);
        events().record(level, "log", event.metadata().target(), visitor.0);
    }
}

struct Message(String);

impl Visit for Message {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.push(field, value);
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.push(field, &format!("{value:?}"));
    }
}

impl Message {
    fn push(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            if self.0.is_empty() {
                self.0 = value.to_owned();
            } else {
                self.0 = format!("{value} {}", self.0);
            }
        } else {
            if !self.0.is_empty() {
                self.0.push(' ');
            }
            self.0.push_str(&format!("{}={value}", field.name()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_numbers_events_and_answers_since() {
        let e = Events::new();
        for i in 0..3 {
            e.record("warn", "log", "t", format!("m{i}"));
        }
        let r = e.report(Some(1));
        assert_eq!(r.latest_seq, 3);
        assert_eq!(r.oldest_seq, 1);
        assert_eq!(r.events.iter().map(|e| e.message.as_str()).collect::<Vec<_>>(), ["m1", "m2"]);
    }

    #[test]
    fn ring_drops_the_oldest() {
        let e = Events::new();
        for i in 0..CAPACITY + 5 {
            e.record("warn", "log", "t", i.to_string());
        }
        let r = e.report(None);
        assert_eq!(r.events.len(), CAPACITY);
        assert_eq!(r.oldest_seq, 6);
    }

    #[test]
    fn last_panic_is_read_from_the_crash_log() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("crash.log");
        std::fs::write(&path, "100 old one\n200 thread 'x' panicked at a.rs:1: boom\n").unwrap();
        assert_eq!(last_panic_since(&path, 150).as_deref(), Some("thread 'x' panicked at a.rs:1: boom"));
        assert_eq!(last_panic_since(&path, 300), None);
    }
}
