//! What VoxCtrl is saying aloud, for MCP clients that only watch.
//!
//! The TTS worker pushes an event when an utterance *starts playing* and when
//! it ends; `wait_for_speech` hands them out. Pushing never waits on readers:
//! the events go into a small ring buffer and waiting clients are woken, so a
//! slow or stuck client can't hold up speech. A client that falls more than
//! [`CAPACITY`] events behind is told it missed some.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tokio::sync::Notify;

/// How many events are kept for clients that are between calls.
pub const CAPACITY: usize = 32;
/// Longest text an event carries, in characters. A reply is spoken a sentence
/// at a time, so this only trims the odd runaway utterance.
pub const MAX_TEXT_CHARS: usize = 2000;
/// Longest a `wait_for_speech` call waits before returning nothing.
pub const MAX_WAIT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SpeechKind {
    /// An utterance started playing; `text` is what is being said.
    Start,
    /// The utterance that was playing finished or was stopped.
    End,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SpeechEvent {
    /// Increases by one per event, starting at 1.
    pub seq: u64,
    pub kind: SpeechKind,
    /// Empty for `end`.
    pub text: String,
    /// Who is speaking: the agent's name. Empty for `end`.
    pub source: String,
    /// How long the audio of a `start` will play for, in seconds, at the
    /// speed it plays at. Left out when the engine doesn't know ahead of time
    /// (engines that stream) and on `end`. Seconds, like `elapsedTime` in
    /// the Web Speech API's `SpeechSynthesisEvent`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_seconds: Option<f64>,
}

/// One `wait_for_speech` answer.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SpeechBatch {
    pub events: Vec<SpeechEvent>,
    /// Pass this as `after` on the next call.
    pub next: u64,
    /// True when events after `after` were dropped before this call.
    pub missed: bool,
}

#[derive(Default)]
struct Inner {
    events: VecDeque<SpeechEvent>,
    last_seq: u64,
}

#[derive(Default)]
pub struct SpeechFeed {
    inner: Mutex<Inner>,
    notify: Notify,
}

impl SpeechFeed {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// An utterance started playing, lasting `duration` when that is known.
    pub fn started(&self, text: &str, source: &str, duration: Option<Duration>) {
        // To the millisecond: finer than any client can use.
        let seconds = duration.map(|d| (d.as_secs_f64() * 1000.0).round() / 1000.0);
        self.push(SpeechKind::Start, clean(text), clean(source), seconds);
    }

    /// The utterance that was playing ended.
    pub fn ended(&self) {
        self.push(SpeechKind::End, String::new(), String::new(), None);
    }

    fn push(&self, kind: SpeechKind, text: String, source: String, duration_seconds: Option<f64>) {
        {
            let mut inner = self.lock();
            inner.last_seq += 1;
            let seq = inner.last_seq;
            if inner.events.len() == CAPACITY {
                inner.events.pop_front();
            }
            inner.events.push_back(SpeechEvent { seq, kind, text, source, duration_seconds });
        }
        self.notify.notify_waiters();
    }

    /// The newest event's number, 0 before the first.
    pub fn last_seq(&self) -> u64 {
        self.lock().last_seq
    }

    /// Events after `after`, waiting up to `timeout` (capped at [`MAX_WAIT`])
    /// for one when there are none yet. `None` for `after` means "from now
    /// on": only events that happen during this call.
    pub async fn wait(&self, after: Option<u64>, timeout: Duration) -> SpeechBatch {
        let after = after.unwrap_or_else(|| self.last_seq());
        let deadline = tokio::time::Instant::now() + timeout.min(MAX_WAIT);
        loop {
            // Registered before looking, so an event pushed in between still
            // wakes this call.
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            let batch = self.since(after);
            if !batch.events.is_empty() || batch.missed {
                return batch;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return self.since(after);
            }
        }
    }

    fn since(&self, after: u64) -> SpeechBatch {
        let inner = self.lock();
        // `after` from the future (an old client against a restarted app):
        // start over from what is there.
        let after = if after > inner.last_seq { 0 } else { after };
        let events: Vec<SpeechEvent> = inner.events.iter().filter(|e| e.seq > after).cloned().collect();
        let oldest = inner.events.front().map_or(inner.last_seq + 1, |e| e.seq);
        SpeechBatch { next: events.last().map_or(after, |e| e.seq), missed: after + 1 < oldest, events }
    }
}

/// Control characters out (newlines become spaces), capped at
/// [`MAX_TEXT_CHARS`].
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control())
        .take(MAX_TEXT_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
    }

    #[test]
    fn hands_out_events_after_the_given_number() {
        let feed = SpeechFeed::new();
        feed.started("Hello there.", "Vox", None);
        feed.ended();
        let batch = rt().block_on(feed.wait(Some(0), Duration::from_millis(10)));
        assert_eq!(batch.events.len(), 2);
        assert_eq!(batch.events[0].kind, SpeechKind::Start);
        assert_eq!(batch.events[0].text, "Hello there.");
        assert_eq!(batch.events[0].source, "Vox");
        assert_eq!(batch.events[1].kind, SpeechKind::End);
        assert_eq!(batch.next, 2);
        assert!(!batch.missed);

        let later = rt().block_on(feed.wait(Some(1), Duration::from_millis(10)));
        assert_eq!(later.events.len(), 1);
        assert_eq!(later.events[0].seq, 2);
    }

    #[test]
    fn a_known_length_is_sent_in_seconds_and_an_unknown_one_left_out() {
        let feed = SpeechFeed::new();
        feed.started("Timed.", "Vox", Some(Duration::from_micros(2_345_678)));
        feed.started("Streamed.", "Vox", None);
        feed.ended();
        let batch = rt().block_on(feed.wait(Some(0), Duration::from_millis(10)));
        let json = serde_json::to_value(&batch.events).unwrap();
        assert_eq!(json[0]["duration_seconds"], serde_json::json!(2.346));
        assert!(json[1].get("duration_seconds").is_none());
        assert!(json[2].get("duration_seconds").is_none());
    }

    #[test]
    fn nothing_new_returns_empty_after_the_timeout() {
        let feed = SpeechFeed::new();
        feed.started("Old news.", "Vox", None);
        let batch = rt().block_on(feed.wait(Some(1), Duration::from_millis(20)));
        assert!(batch.events.is_empty());
        assert_eq!(batch.next, 1);
    }

    #[test]
    fn without_after_only_new_events_are_returned() {
        let feed = std::sync::Arc::new(SpeechFeed::new());
        feed.started("Before the call.", "Vox", None);
        let rt = rt();
        let batch = rt.block_on(async {
            let f = feed.clone();
            let pusher = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                f.started("During the call.", "Vox", None);
            });
            let batch = feed.wait(None, Duration::from_secs(5)).await;
            pusher.await.unwrap();
            batch
        });
        assert_eq!(batch.events.len(), 1);
        assert_eq!(batch.events[0].text, "During the call.");
    }

    #[test]
    fn a_client_that_fell_behind_is_told() {
        let feed = SpeechFeed::new();
        for i in 0..(CAPACITY + 5) {
            feed.started(&format!("Sentence {i}."), "Vox", None);
        }
        let batch = rt().block_on(feed.wait(Some(1), Duration::from_millis(10)));
        assert!(batch.missed);
        assert_eq!(batch.events.len(), CAPACITY);
        assert_eq!(batch.next, (CAPACITY + 5) as u64);
    }

    #[test]
    fn text_is_cleaned_and_capped() {
        let feed = SpeechFeed::new();
        let long = "a".repeat(MAX_TEXT_CHARS + 100);
        feed.started("line one\nline\u{7} two", "Vox\u{1b}", None);
        feed.started(&long, "Vox", None);
        let batch = rt().block_on(feed.wait(Some(0), Duration::from_millis(10)));
        assert_eq!(batch.events[0].text, "line one line two");
        assert_eq!(batch.events[0].source, "Vox");
        assert_eq!(batch.events[1].text.chars().count(), MAX_TEXT_CHARS);
    }

    #[test]
    fn the_wait_is_capped() {
        let feed = SpeechFeed::new();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap();
        let start = rt.block_on(async { tokio::time::Instant::now() });
        let elapsed = rt.block_on(async {
            feed.wait(None, Duration::from_secs(3600)).await;
            tokio::time::Instant::now() - start
        });
        assert!(elapsed <= MAX_WAIT + Duration::from_millis(5), "waited {elapsed:?}");
    }
}
