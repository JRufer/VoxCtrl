//! Hands-free mode on the desktop (Settings → Commands, "Keep listening after
//! \"send\""): during a toggle or double-tap recording, saying "send" on its
//! own after a finished thought delivers what was said so far while the
//! microphone stays on. Issue #191; docs/voice-commands.md "Hands-free mode".
//!
//! Every decision is made by the shared crates VoxCtrl Keys runs too:
//! `voxctrl-segments` finds the island of speech between pauses and where a
//! part ends, and `voxctrl-commands` decides whether the island said "send"
//! and whether the part's transcript agrees. This module only moves audio and
//! transcripts between them and the pipeline:
//!
//! - the audio thread (`pipeline::spawn_audio_coordinator`) owns a
//!   [`Recording`]: it feeds the segmenter, sends each island to the on-device
//!   engine (`InferenceRequest::island`), and at a cut sends the part where
//!   dictation already goes and starts a new `session_id`;
//! - the delivery thread (`pipeline::spawn_text_delivery_worker`) owns a
//!   [`Deliveries`]: it answers islands back to the audio thread, puts parts'
//!   transcripts in order and hands on only what `end_part` says to send.
//!
//! No audio leaves the machine for this: an island is transcribed on the
//! device or not at all, and each part is sent once, where the whole
//! recording would have gone.

use std::collections::HashMap;
use std::sync::Mutex;

use voxctrl_commands::{end_part, join_parts, EndPhrases, PartEnd};
use voxctrl_inference::InferenceOutput;
use voxctrl_routing::{GestureType, HotkeyBinding};
use voxctrl_segments::{Config, InOrder, Segmenter};

/// What the overlay's command pill says while a part waits out the quiet
/// after "send".
const HINT_TITLE: &str = "Send";
const HINT_TEXT: &str = "Sending… keep talking to cancel";

/// Whether a recording that is starting is hands-free: the setting is on, an
/// on-device engine can hear the islands, it isn't an MCP recording (whose
/// caller waits for one result), and it wasn't started by a held key.
/// Recordings with no binding (the settings window, D-Bus without one) count.
pub(crate) fn applies(cfg: &voxctrl_config::AppConfig, binding: Option<&HotkeyBinding>, mcp: bool) -> bool {
    cfg.features.hands_free
        && !mcp
        && island_engine_available(cfg)
        && binding.is_none_or(|b| matches!(b.gesture, GestureType::Toggle | GestureType::DoubleTap))
}

/// An island is only ever transcribed on the device: the selected engine if
/// it is local, or a remote engine's offline fallback.
pub(crate) fn island_engine_available(cfg: &voxctrl_config::AppConfig) -> bool {
    voxctrl_inference::local_engine_choice(cfg).is_some()
}

/// The end phrases the settings ask for.
pub(crate) fn phrases(cfg: &voxctrl_config::AppConfig) -> EndPhrases {
    let phrases: Vec<&str> = cfg.features.hands_free_phrases.iter().map(String::as_str).collect();
    EndPhrases::new(&phrases)
}

/// A part of a hands-free recording, filed under the `session_id` its final
/// transcript will carry.
#[derive(Debug, Clone)]
struct Part {
    recording: u64,
    index: u64,
    /// Cut by the end phrase (`end_part` decides), or the last part, cut by
    /// the recording stopping (delivered whatever it ends with).
    by_phrase: bool,
}

/// What the audio thread and the delivery thread share.
pub struct Shared {
    /// Island answers, delivery → audio: (session_id, candidate, heard "send").
    island_tx: crossbeam_channel::Sender<(u64, u64, bool)>,
    island_rx: crossbeam_channel::Receiver<(u64, u64, bool)>,
    parts: Mutex<HashMap<u64, Part>>,
    /// The end phrases of the recording under way.
    phrases: Mutex<EndPhrases>,
    /// The candidate whose "sending" hint is up, if any.
    hint: Mutex<Option<(u64, u64)>>,
}

impl Default for Shared {
    fn default() -> Self {
        let (island_tx, island_rx) = crossbeam_channel::unbounded();
        Shared {
            island_tx,
            island_rx,
            parts: Mutex::new(HashMap::new()),
            phrases: Mutex::new(EndPhrases::default()),
            hint: Mutex::new(None),
        }
    }
}

impl Shared {
    fn file_part(&self, session_id: u64, part: Part) {
        self.parts.lock().unwrap_or_else(|e| e.into_inner()).insert(session_id, part);
    }

    fn take_hint(&self, matching: impl Fn(&(u64, u64)) -> bool) -> bool {
        let mut hint = self.hint.lock().unwrap_or_else(|e| e.into_inner());
        if hint.as_ref().is_some_and(matching) {
            *hint = None;
            return true;
        }
        false
    }
}

/// The audio thread's side of one hands-free recording.
pub(crate) struct Recording {
    seg: Segmenter,
    /// The `session_id` of the recording's first part: names the recording.
    id: u64,
    /// Samples dropped from the front of the pipeline's buffer by cuts, so
    /// buffer index + `offset` = the segmenter's sample index.
    offset: usize,
    next_part: u64,
}

/// What the audio thread must do after a chunk.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Transcribe these buffer samples on the device as island `id`.
    Island { id: u64, range: std::ops::Range<usize> },
    /// Send everything buffered as one part, then start a new part.
    Cut,
    /// Nobody has spoken for the idle time: stop the recording.
    Stop,
}

impl Recording {
    pub(crate) fn start(shared: &Shared, cfg: &voxctrl_config::AppConfig, session_id: u64) -> Self {
        *shared.phrases.lock().unwrap_or_else(|e| e.into_inner()) = phrases(cfg);
        // Answers for an earlier recording are stale.
        while shared.island_rx.try_recv().is_ok() {}
        Recording {
            seg: Segmenter::new(Config::with_idle_secs(cfg.features.hands_free_idle_secs.max(10))),
            id: session_id,
            offset: 0,
            next_part: 0,
        }
    }

    /// Feed the newest samples (`buffer[from..]`); `speaking` is true while a
    /// reply is being read aloud, which must not be heard as the user.
    pub(crate) fn push(
        &mut self,
        shared: &Shared,
        buffer: &[f32],
        from: usize,
        speaking: bool,
        session_id: u64,
    ) -> Vec<Step> {
        self.seg.mute(speaking);
        let mut events = self.seg.push_f32(&buffer[from..]);
        while let Ok((session, id, heard)) = shared.island_rx.try_recv() {
            if session == session_id {
                events.extend(self.seg.island_heard(id, heard));
            }
        }
        let mut steps = Vec::new();
        for event in events {
            match event {
                voxctrl_segments::Event::Candidate { id, island, .. } => {
                    let start = island.start.saturating_sub(self.offset).min(buffer.len());
                    let end = island.end.saturating_sub(self.offset).min(buffer.len());
                    if end > start {
                        steps.push(Step::Island { id, range: start..end });
                    }
                }
                voxctrl_segments::Event::Withdrawn { id } => {
                    if shared.take_hint(|h| *h == (session_id, id)) {
                        voxctrl_routing::targets::notify_command_withdrawn();
                    }
                }
                voxctrl_segments::Event::Cut { .. } => steps.push(Step::Cut),
                voxctrl_segments::Event::Idle => steps.push(Step::Stop),
            }
        }
        steps
    }

    /// The buffer is about to be sent as part of `session_id`, cut by "send",
    /// and emptied.
    pub(crate) fn cut(&mut self, shared: &Shared, session_id: u64, buffered: usize) {
        shared.file_part(session_id, Part { recording: self.id, index: self.next_part, by_phrase: true });
        self.next_part += 1;
        self.offset += buffered;
    }

    /// The recording is stopping: what is buffered (maybe nothing) is the last
    /// part, delivered with any carried text without needing "send".
    pub(crate) fn finish(&mut self, shared: &Shared, session_id: u64) {
        self.seg.finish();
        shared.file_part(session_id, Part { recording: self.id, index: self.next_part, by_phrase: false });
        self.next_part += 1;
    }
}

/// One recording's parts, on the delivery thread.
struct Delivering {
    order: InOrder<(Part, InferenceOutput)>,
    carry: String,
}

/// The delivery thread's side: islands answered, parts in order, and only
/// what `end_part` says to send let through.
#[derive(Default)]
pub(crate) struct Deliveries {
    recordings: HashMap<u64, Delivering>,
}

impl Deliveries {
    /// Route one finished transcription. Returns what the delivery thread
    /// should handle as usual now: the output unchanged when it is not
    /// hands-free, nothing for an island or a part that was carried, and the
    /// text to send for a part that ended with "send" or the last part.
    pub(crate) fn route(&mut self, shared: &Shared, output: InferenceOutput) -> Vec<InferenceOutput> {
        if let Some(id) = output.island {
            let heard = output.error.is_none() && {
                let phrases = shared.phrases.lock().unwrap_or_else(|e| e.into_inner());
                phrases.is_island(&output.raw_text)
            };
            if heard {
                *shared.hint.lock().unwrap_or_else(|e| e.into_inner()) = Some((output.session_id, id));
                voxctrl_routing::targets::notify_command_trigger(HINT_TITLE, HINT_TEXT);
            }
            let _ = shared.island_tx.send((output.session_id, id, heard));
            return Vec::new();
        }
        if output.is_interim {
            return vec![output];
        }
        let part = shared.parts.lock().unwrap_or_else(|e| e.into_inner()).remove(&output.session_id);
        let Some(part) = part else {
            return vec![output];
        };
        let recording = part.recording;
        let entry = self
            .recordings
            .entry(recording)
            .or_insert_with(|| Delivering { order: InOrder::new(), carry: String::new() });
        let ready = entry.order.put(part.index, (part, output));
        let phrases = shared.phrases.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut out = Vec::new();
        let mut finished = false;
        for (part, output) in ready {
            let hinted = shared.take_hint(|h| h.0 == output.session_id);
            if output.error.is_some() {
                // A failed part is reported as any failed dictation is; what
                // was carried waits for the next part.
                if !part.by_phrase && !entry.carry.trim().is_empty() {
                    out.push(with_text(&output, std::mem::take(&mut entry.carry)));
                    finished = true;
                }
                out.push(output);
                continue;
            }
            if part.by_phrase {
                match end_part(&entry.carry, &output.text, &phrases) {
                    PartEnd::Send { text } => {
                        entry.carry.clear();
                        out.push(with_text(&output, text));
                    }
                    PartEnd::Carry { carry } => {
                        tracing::info!(
                            "Hands-free: the part's transcript doesn't end a thought with the end phrase; carried"
                        );
                        entry.carry = carry;
                        if hinted {
                            voxctrl_routing::targets::notify_command_withdrawn();
                        }
                    }
                }
            } else {
                let text = join_parts(&std::mem::take(&mut entry.carry), &output.text);
                out.push(with_text(&output, text));
                finished = true;
            }
        }
        if finished {
            self.recordings.remove(&recording);
        }
        out
    }
}

fn with_text(output: &InferenceOutput, text: String) -> InferenceOutput {
    InferenceOutput { text, error: None, ..output.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn final_output(session_id: u64, text: &str) -> InferenceOutput {
        InferenceOutput {
            text: text.into(),
            raw_text: text.into(),
            ..InferenceOutput::empty("default".into(), None, false, session_id)
        }
    }

    fn texts(outputs: &[InferenceOutput]) -> Vec<&str> {
        outputs.iter().map(|o| o.text.as_str()).collect()
    }

    #[test]
    fn only_toggles_and_unbound_recordings_are_hands_free() {
        let mut cfg = voxctrl_config::AppConfig::default();
        cfg.features.hands_free = true;
        let binding = |gesture: &str| -> HotkeyBinding {
            serde_json::from_value(
                serde_json::json!({"id": "b", "keys": ["F9"], "gesture": gesture, "target_id": "default"}),
            )
            .unwrap()
        };
        if !island_engine_available(&cfg) {
            return;
        }
        assert!(applies(&cfg, None, false));
        assert!(!applies(&cfg, None, true), "MCP waits for one result");
        assert!(applies(&cfg, Some(&binding("toggle")), false));
        assert!(applies(&cfg, Some(&binding("double_tap")), false));
        assert!(!applies(&cfg, Some(&binding("hold")), false));
        assert!(!applies(&cfg, Some(&binding("double_tap_hold")), false));
        cfg.features.hands_free = false;
        assert!(!applies(&cfg, None, false));
    }

    #[test]
    fn no_island_engine_no_hands_free() {
        let mut cfg = voxctrl_config::AppConfig::default();
        cfg.features.hands_free = true;
        cfg.engine.backend = voxctrl_config::BackendChoice::RemoteOpenAi;
        cfg.engine.remote_openai.fallback = Default::default();
        if voxctrl_inference::local_engine_choice(&cfg).is_none() {
            assert!(!applies(&cfg, None, false));
        }
    }

    #[test]
    fn islands_are_answered_to_the_audio_thread() {
        let shared = Shared::default();
        let mut d = Deliveries::default();
        let island = |text: &str, id| InferenceOutput { island: Some(id), ..final_output(4, text) };
        assert!(d.route(&shared, island("Send.", 1)).is_empty());
        assert!(d.route(&shared, island("sent", 2)).is_empty());
        assert_eq!(shared.island_rx.try_recv().unwrap(), (4, 1, true));
        assert_eq!(shared.island_rx.try_recv().unwrap(), (4, 2, false));
    }

    #[test]
    fn parts_are_sent_carried_and_finished_in_order() {
        let shared = Shared::default();
        let mut d = Deliveries::default();
        let cfg = voxctrl_config::AppConfig::default();
        let mut rec = Recording::start(&shared, &cfg, 10);
        rec.cut(&shared, 10, 100);
        rec.cut(&shared, 11, 100);
        rec.cut(&shared, 12, 100);
        rec.finish(&shared, 13);

        // Part 1 finishes first: held back for part 0.
        assert!(d.route(&shared, final_output(11, "Tell him I'll send")).is_empty());
        // Part 0 sends; then part 1 is released and carried (gate 6).
        let out = d.route(&shared, final_output(10, "Book the table for eight. Send."));
        assert_eq!(texts(&out), ["Book the table for eight."]);
        // Part 2 ends a thought: the carried text goes with it.
        let out = d.route(&shared, final_output(12, "Be there at six. Send."));
        assert_eq!(texts(&out), ["Tell him I'll send Be there at six."]);
        // The last part needs no "send".
        let out = d.route(&shared, final_output(13, "See you then"));
        assert_eq!(texts(&out), ["See you then"]);
        assert!(d.recordings.is_empty());
    }

    #[test]
    fn the_last_part_delivers_what_was_carried() {
        let shared = Shared::default();
        let mut d = Deliveries::default();
        let cfg = voxctrl_config::AppConfig::default();
        let mut rec = Recording::start(&shared, &cfg, 20);
        rec.cut(&shared, 20, 100);
        rec.finish(&shared, 21);
        assert!(d.route(&shared, final_output(20, "Press the button that says send")).is_empty());
        let out = d.route(&shared, final_output(21, ""));
        assert_eq!(texts(&out), ["Press the button that says send"]);
    }

    #[test]
    fn other_outputs_pass_through() {
        let shared = Shared::default();
        let mut d = Deliveries::default();
        let out = d.route(&shared, final_output(30, "hello send"));
        assert_eq!(texts(&out), ["hello send"]);
        let interim = InferenceOutput { is_interim: true, ..final_output(30, "x") };
        assert_eq!(d.route(&shared, interim).len(), 1);
    }
}
