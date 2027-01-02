//! Hands-free mode on the desktop (Settings → Text Delivery, "Keep listening after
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
//! A conversation with the agent: once a part of a hands-free recording has
//! gone to the agent, the recording is in a conversation with it
//! ([`Shared::start_conversation`]). Every later part goes to the agent
//! without its name, a pause can end a turn (`features.hands_free_pause_end`),
//! and while a reply plays the microphone is either echo-cancelled
//! (`crate::echo_cancel`, so talking over the reply stops it) or muted. "We're
//! done" or "goodbye" ends the conversation and the recording.
//!
//! No audio leaves the machine for this: an island is transcribed on the
//! device or not at all, and each part is sent once, where the whole
//! recording would have gone.

use std::collections::{BTreeMap, HashMap};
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

/// How a part ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PartEnding {
    /// By the end phrase: `end_part` decides whether it is sent.
    Phrase,
    /// By a pause: in a conversation, or said to the agent ("Hey Carl, …"),
    /// delivered whatever it ends with, a "send" at its end taken off.
    /// Anything else is carried, as a part that didn't end a thought is.
    Pause,
    /// By the recording stopping: delivered whatever it ends with.
    Last,
}

/// A part of a hands-free recording, filed under the `session_id` its final
/// transcript will carry.
#[derive(Debug, Clone)]
struct Part {
    recording: u64,
    index: u64,
    ending: PartEnding,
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
    /// The recording (its first `session_id`) in a conversation with the agent.
    conversation: Mutex<Option<u64>>,
    /// What the overlay's live text keeps in front of the current part.
    screen: Mutex<Option<Screen>>,
}

/// The earlier parts of the hands-free recording under way, as the overlay's
/// live text shows them. Each cut starts a new `session_id` and so a new live
/// session that begins with no words; shown alone, it replaced everything
/// said before the pause, as if it had been forgotten. A carried part is not
/// typed until a later part is, so until then this is the only place it shows.
#[derive(Debug, Default)]
struct Screen {
    /// The recording (its first `session_id`).
    recording: u64,
    /// The `session_id` of the part being spoken now.
    live_session: u64,
    /// What the recording carries so far.
    carried: String,
    /// Parts cut whose transcripts aren't handled yet, by index: the live
    /// text each had when it was cut.
    waiting: BTreeMap<u64, String>,
    /// A part was handled: the live text should be shown again.
    changed: bool,
}

impl Screen {
    fn before_live(&self) -> String {
        self.waiting.values().fold(self.carried.clone(), |text, part| join_parts(&text, part))
    }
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
            conversation: Mutex::new(None),
            screen: Mutex::new(None),
        }
    }
}

impl Shared {
    /// A part of `recording` went to the agent: the rest of the recording is
    /// a conversation with it.
    pub(crate) fn start_conversation(&self, recording: u64) {
        let mut slot = self.conversation.lock().unwrap_or_else(|e| e.into_inner());
        if *slot != Some(recording) {
            tracing::info!("Hands-free: in a conversation with the agent until \"done\" or the recording stops");
            *slot = Some(recording);
        }
    }

    /// `recording`'s conversation is over: "we're done", or its last part
    /// has been delivered.
    pub(crate) fn end_conversation(&self, recording: u64) {
        let mut slot = self.conversation.lock().unwrap_or_else(|e| e.into_inner());
        if *slot == Some(recording) {
            *slot = None;
        }
    }

    /// Whether `recording` is in a conversation with the agent.
    pub(crate) fn in_conversation(&self, recording: u64) -> bool {
        *self.conversation.lock().unwrap_or_else(|e| e.into_inner()) == Some(recording)
    }

    /// The live text to show for `session_id`: in a hands-free recording,
    /// the earlier parts' words (carried, or still being transcribed) come
    /// before the current part's own, which stay the tentative ones.
    pub(crate) fn on_screen(&self, session_id: u64, view: &crate::live_text::LiveView) -> crate::live_text::LiveView {
        let screen = self.screen.lock().unwrap_or_else(|e| e.into_inner());
        match screen.as_ref() {
            Some(screen) if screen.live_session == session_id => crate::live_text::LiveView {
                committed: join_parts(&screen.before_live(), &view.committed),
                tentative: view.tentative.clone(),
            },
            _ => view.clone(),
        }
    }

    /// The `session_id` whose live text should be shown again because an
    /// earlier part was handled (carried or delivered), once.
    pub(crate) fn take_screen_change(&self) -> Option<u64> {
        let mut screen = self.screen.lock().unwrap_or_else(|e| e.into_inner());
        let screen = screen.as_mut()?;
        std::mem::take(&mut screen.changed).then_some(screen.live_session)
    }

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
    /// Samples heard since the agent's reply began playing; 0 while it isn't.
    speaking_for: usize,
}

/// How long the start of each reply mutes the microphone even when the echo
/// is cancelled: the canceller needs a moment to learn the room, and until it
/// has, the reply's own first words could pass for the person talking over it.
pub(crate) const ECHO_SETTLE_SAMPLES: usize = 16_000;

/// What the audio thread must do after a chunk.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Transcribe these buffer samples on the device as island `id`.
    Island { id: u64, range: std::ops::Range<usize> },
    /// Send everything buffered as one part, then start a new part.
    Cut(PartEnding),
    /// The person spoke over the agent's echo-cancelled reply: stop it.
    Interrupt,
    /// Nobody has spoken for the idle time: stop the recording.
    Stop,
}

impl Recording {
    pub(crate) fn start(shared: &Shared, cfg: &voxctrl_config::AppConfig, session_id: u64) -> Self {
        *shared.phrases.lock().unwrap_or_else(|e| e.into_inner()) = phrases(cfg);
        // Answers for an earlier recording are stale.
        while shared.island_rx.try_recv().is_ok() {}
        *shared.screen.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(Screen { recording: session_id, live_session: session_id, ..Screen::default() });
        Recording {
            seg: Segmenter::new(Config::with_idle_secs(cfg.features.hands_free_idle_secs.max(10))),
            id: session_id,
            offset: 0,
            next_part: 0,
            speaking_for: 0,
        }
        .with_pause(cfg.features.hands_free_pause())
    }

    fn with_pause(mut self, pause_ms: u32) -> Self {
        // For the whole recording: the pause also ends the turn that starts
        // a conversation ("Hey Carl, …"); what it cuts elsewhere is carried.
        self.seg.set_pause_end(pause_ms);
        self
    }

    /// The recording's name: the `session_id` of its first part.
    #[cfg(test)]
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// Whether this recording is in a conversation with the agent.
    pub(crate) fn in_conversation(&self, shared: &Shared) -> bool {
        shared.in_conversation(self.id)
    }

    /// Feed the newest samples (`buffer[from..]`); `speaking` is true while a
    /// reply is being read aloud, which must not be heard as the user unless
    /// `echo_cancelled` took it out of the microphone's audio.
    pub(crate) fn push(
        &mut self,
        shared: &Shared,
        buffer: &[f32],
        from: usize,
        speaking: bool,
        echo_cancelled: bool,
        session_id: u64,
    ) -> Vec<Step> {
        let fresh = buffer.len().saturating_sub(from);
        self.speaking_for = if speaking { self.speaking_for.saturating_add(fresh) } else { 0 };
        if speaking && echo_cancelled && self.speaking_for > ECHO_SETTLE_SAMPLES {
            self.seg.hear_over_reply(true);
        } else {
            self.seg.hear_over_reply(false);
            self.seg.mute(speaking);
        }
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
                voxctrl_segments::Event::Cut { .. } => steps.push(Step::Cut(PartEnding::Phrase)),
                voxctrl_segments::Event::Paused { .. } => steps.push(Step::Cut(PartEnding::Pause)),
                voxctrl_segments::Event::Interrupt => steps.push(Step::Interrupt),
                voxctrl_segments::Event::Idle => steps.push(Step::Stop),
            }
        }
        steps
    }

    /// The buffer is about to be sent as part of `session_id`, cut by "send"
    /// or a pause, and emptied; the next part is `session_id + 1`. `shown` is
    /// the part's live text, kept on screen until its transcript is handled.
    pub(crate) fn cut(&mut self, shared: &Shared, session_id: u64, buffered: usize, ending: PartEnding, shown: String) {
        shared.file_part(session_id, Part { recording: self.id, index: self.next_part, ending });
        if let Some(screen) = shared.screen.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            if screen.recording == self.id {
                screen.waiting.insert(self.next_part, shown);
                screen.live_session = session_id.wrapping_add(1);
            }
        }
        self.next_part += 1;
        self.offset += buffered;
    }

    /// The recording is stopping: what is buffered (maybe nothing) is the last
    /// part, delivered with any carried text without needing "send".
    pub(crate) fn finish(&mut self, shared: &Shared, session_id: u64) {
        self.seg.finish();
        shared.file_part(session_id, Part { recording: self.id, index: self.next_part, ending: PartEnding::Last });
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
    /// The recording of each part just handed on, by `session_id`, for
    /// [`Deliveries::recording_of`].
    handed_on: HashMap<u64, Handed>,
}

/// Which hands-free recording a delivered part came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Handed {
    /// The recording's first `session_id`.
    pub recording: u64,
    /// The recording's last part: a conversation it was in ends with it.
    pub last: bool,
}

impl Deliveries {
    /// Route one finished transcription. Returns what the delivery thread
    /// should handle as usual now: the output unchanged when it is not
    /// hands-free, nothing for an island or a part that was carried, and the
    /// text to send for a part that ended with "send" or the last part.
    /// The hands-free recording a part [`Deliveries::route`] handed on belongs
    /// to; `None` for any other output. Asked once per output.
    pub(crate) fn recording_of(&mut self, session_id: u64) -> Option<Handed> {
        self.handed_on.remove(&session_id)
    }

    /// `for_agent(target_id, text)`: whether text that a pause ended outside
    /// a conversation is for the agent (or a command for something else) all
    /// the same, so the pause ends that turn: a wake phrase, the reply
    /// window, a binding to a Vox AI chat target. Anything else is dictation, which waits for "send".
    pub(crate) fn route(
        &mut self,
        shared: &Shared,
        output: InferenceOutput,
        for_agent: &dyn Fn(&str, &str) -> bool,
    ) -> Vec<InferenceOutput> {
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
        let mut handled = Vec::new();
        for (part, output) in ready {
            handled.push(part.index);
            let hinted = shared.take_hint(|h| h.0 == output.session_id);
            if output.error.is_some() {
                // A failed part is reported as any failed dictation is; what
                // was carried waits for the next part.
                if part.ending == PartEnding::Last && !entry.carry.trim().is_empty() {
                    out.push(with_text(&output, std::mem::take(&mut entry.carry)));
                    finished = true;
                }
                out.push(output);
                continue;
            }
            if part.ending == PartEnding::Pause {
                // In a conversation, or said to the agent, the turn is over
                // whatever it ends with; a "send" said before the pause is
                // still taken off. Ordinary dictation waits for "send".
                let conversing = shared.in_conversation(recording);
                match end_part(&std::mem::take(&mut entry.carry), &output.text, &phrases) {
                    PartEnd::Send { text } => out.push(with_text(&output, text)),
                    PartEnd::Carry { carry } if conversing || for_agent(&output.target_id, &carry) => {
                        out.push(with_text(&output, carry))
                    }
                    PartEnd::Carry { carry } => entry.carry = carry,
                }
                if hinted {
                    voxctrl_routing::targets::notify_command_withdrawn();
                }
            } else if part.ending == PartEnding::Phrase {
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
        let carried = entry.carry.clone();
        {
            let mut slot = shared.screen.lock().unwrap_or_else(|e| e.into_inner());
            if slot.as_ref().is_some_and(|s| s.recording == recording) {
                if finished {
                    *slot = None;
                } else if let Some(screen) = slot.as_mut() {
                    for index in &handled {
                        screen.waiting.remove(index);
                    }
                    screen.carried = carried;
                    screen.changed |= !handled.is_empty();
                }
            }
        }
        if finished {
            self.recordings.remove(&recording);
        }
        for o in &out {
            self.handed_on.insert(o.session_id, Handed { recording, last: finished });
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

    /// Said to the agent by a wake phrase, as the app decides by default.
    fn woken(_target: &str, text: &str) -> bool {
        voxctrl_routing::after_wake_word(text, &voxctrl_routing::targets::wake_words()).is_some()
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
        assert!(d.route(&shared, island("Send.", 1), &woken).is_empty());
        assert!(d.route(&shared, island("sent", 2), &woken).is_empty());
        assert_eq!(shared.island_rx.try_recv().unwrap(), (4, 1, true));
        assert_eq!(shared.island_rx.try_recv().unwrap(), (4, 2, false));
    }

    #[test]
    fn parts_are_sent_carried_and_finished_in_order() {
        let shared = Shared::default();
        let mut d = Deliveries::default();
        let cfg = voxctrl_config::AppConfig::default();
        let mut rec = Recording::start(&shared, &cfg, 10);
        rec.cut(&shared, 10, 100, PartEnding::Phrase, String::new());
        rec.cut(&shared, 11, 100, PartEnding::Phrase, String::new());
        rec.cut(&shared, 12, 100, PartEnding::Phrase, String::new());
        rec.finish(&shared, 13);

        // Part 1 finishes first: held back for part 0.
        assert!(d.route(&shared, final_output(11, "Tell him I'll send"), &woken).is_empty());
        // Part 0 sends; then part 1 is released and carried (gate 6).
        let out = d.route(&shared, final_output(10, "Book the table for eight. Send."), &woken);
        assert_eq!(texts(&out), ["Book the table for eight."]);
        // Part 2 ends a thought: the carried text goes with it.
        let out = d.route(&shared, final_output(12, "Be there at six. Send."), &woken);
        assert_eq!(texts(&out), ["Tell him I'll send Be there at six."]);
        // The last part needs no "send".
        let out = d.route(&shared, final_output(13, "See you then"), &woken);
        assert_eq!(texts(&out), ["See you then"]);
        assert!(d.recordings.is_empty());
    }

    #[test]
    fn live_text_keeps_earlier_parts_in_front_across_pauses() {
        use crate::live_text::LiveView;
        let view =
            |committed: &str, tentative: &str| LiveView { committed: committed.into(), tentative: tentative.into() };
        let shared = Shared::default();
        let mut d = Deliveries::default();
        let cfg = voxctrl_config::AppConfig::default();
        let mut rec = Recording::start(&shared, &cfg, 30);
        // Before any cut the live text is the part's own.
        assert_eq!(shared.on_screen(30, &view("Running", "late")), view("Running", "late"));
        // A pause cuts part 0 while its live text reads "Running late.".
        rec.cut(&shared, 30, 100, PartEnding::Pause, "Running late.".into());
        // Part 1's live text starts from nothing: part 0 stays in front of it.
        assert_eq!(shared.on_screen(31, &view("", "Be there")), view("Running late.", "Be there"));
        // A stale session is left alone.
        assert_eq!(shared.on_screen(30, &view("x", "")), view("x", ""));
        // Part 0 comes back as plain dictation and is carried: its transcript replaces its live text.
        assert!(d.route(&shared, final_output(30, "Running late."), &woken).is_empty());
        assert_eq!(shared.take_screen_change(), Some(31));
        assert_eq!(shared.take_screen_change(), None, "once");
        assert_eq!(shared.on_screen(31, &view("Be there", "at six")), view("Running late. Be there", "at six"));
        // A second pause: both earlier parts, in order.
        rec.cut(&shared, 31, 100, PartEnding::Pause, "Be there at six.".into());
        assert_eq!(shared.on_screen(32, &view("", "See")), view("Running late. Be there at six.", "See"));
        // The last part delivers everything, and the screen is done with.
        rec.finish(&shared, 32);
        assert!(d.route(&shared, final_output(31, "Be there at six."), &woken).is_empty());
        let out = d.route(&shared, final_output(32, "See you."), &woken);
        assert_eq!(texts(&out), ["Running late. Be there at six. See you."]);
        assert_eq!(shared.on_screen(32, &view("a", "b")), view("a", "b"));
    }

    #[test]
    fn the_last_part_delivers_what_was_carried() {
        let shared = Shared::default();
        let mut d = Deliveries::default();
        let cfg = voxctrl_config::AppConfig::default();
        let mut rec = Recording::start(&shared, &cfg, 20);
        rec.cut(&shared, 20, 100, PartEnding::Phrase, String::new());
        rec.finish(&shared, 21);
        assert!(d.route(&shared, final_output(20, "Press the button that says send"), &woken).is_empty());
        let out = d.route(&shared, final_output(21, ""), &woken);
        assert_eq!(texts(&out), ["Press the button that says send"]);
    }

    #[test]
    fn a_pause_delivers_the_turn_whatever_it_ends_with() {
        let shared = Shared::default();
        let mut d = Deliveries::default();
        let cfg = voxctrl_config::AppConfig::default();
        let mut rec = Recording::start(&shared, &cfg, 40);
        shared.start_conversation(40);
        rec.cut(&shared, 40, 100, PartEnding::Phrase, String::new());
        rec.cut(&shared, 41, 100, PartEnding::Pause, String::new());
        rec.cut(&shared, 42, 100, PartEnding::Pause, String::new());
        rec.finish(&shared, 43);
        // Carried by "send" (it dangles)...
        assert!(d.route(&shared, final_output(40, "What did you"), &woken).is_empty());
        // ...then the pause hands it on with this turn.
        let out = d.route(&shared, final_output(41, "find for Friday"), &woken);
        assert_eq!(texts(&out), ["What did you find for Friday"]);
        assert_eq!(d.recording_of(41), Some(Handed { recording: 40, last: false }));
        assert_eq!(d.recording_of(41), None, "asked once");
        // A "send" before the pause is taken off.
        let out = d.route(&shared, final_output(42, "Move it to Monday. Send."), &woken);
        assert_eq!(texts(&out), ["Move it to Monday."]);
        assert!(d.recording_of(42).is_some());
        let out = d.route(&shared, final_output(43, ""), &woken);
        assert_eq!(texts(&out), [""]);
        assert_eq!(d.recording_of(43), Some(Handed { recording: 40, last: true }));
        assert!(d.handed_on.is_empty());
    }

    #[test]
    fn outside_a_conversation_a_pause_only_ends_a_turn_said_to_the_agent() {
        let shared = Shared::default();
        let mut d = Deliveries::default();
        let cfg = voxctrl_config::AppConfig::default();
        let mut rec = Recording::start(&shared, &cfg, 60);
        rec.cut(&shared, 60, 100, PartEnding::Pause, String::new());
        rec.cut(&shared, 61, 100, PartEnding::Pause, String::new());
        rec.cut(&shared, 62, 100, PartEnding::Pause, String::new());
        // Ordinary dictation: a pause is only a breath, carried...
        assert!(d.route(&shared, final_output(60, "Dear Sam"), &woken).is_empty());
        // ...until the wake phrase is said, which a pause then sends.
        assert!(d.route(&shared, final_output(61, "thanks for the notes"), &woken).is_empty());
        let out = d.route(&shared, final_output(62, "Vox Control, what time is it?"), &woken);
        assert_eq!(texts(&out), ["Dear Sam thanks for the notes Vox Control, what time is it?"]);
        assert_eq!(d.recording_of(62), Some(Handed { recording: 60, last: false }));
    }

    #[test]
    fn a_pause_ends_the_first_turn_said_to_the_agent() {
        let shared = Shared::default();
        let mut d = Deliveries::default();
        let cfg = voxctrl_config::AppConfig::default();
        let mut rec = Recording::start(&shared, &cfg, 70);
        rec.cut(&shared, 70, 100, PartEnding::Pause, String::new());
        let out = d.route(&shared, final_output(70, "Vox Control, what's on my calendar"), &woken);
        assert_eq!(texts(&out), ["Vox Control, what's on my calendar"]);
    }

    #[test]
    fn talking_straight_to_the_agent_a_pause_ends_every_turn() {
        let shared = Shared::default();
        let mut d = Deliveries::default();
        let cfg = voxctrl_config::AppConfig::default();
        let mut rec = Recording::start(&shared, &cfg, 90);
        rec.cut(&shared, 90, 100, PartEnding::Pause, String::new());
        let out = d.route(&shared, final_output(90, "what's on my calendar"), &|_, _| true);
        assert_eq!(texts(&out), ["what's on my calendar"]);
        assert_eq!(d.recording_of(90), Some(Handed { recording: 90, last: false }));
    }

    /// `seconds` of a loud tone (or silence), pushed 20 ms at a time.
    fn push_for(
        rec: &mut Recording,
        shared: &Shared,
        buffer: &mut Vec<f32>,
        seconds: f32,
        loud: bool,
        speaking: bool,
    ) -> bool {
        let mut interrupted = false;
        for _ in 0..(seconds * 50.0) as usize {
            let from = buffer.len();
            let start = from;
            buffer.extend((0..320).map(|i| if loud { 0.3 * ((start + i) as f32 * 0.07).sin() } else { 0.0 }));
            interrupted |= rec.push(shared, buffer, from, speaking, true, 80).contains(&Step::Interrupt);
        }
        interrupted
    }

    #[test]
    fn the_start_of_a_reply_is_never_taken_for_talking_over_it() {
        let shared = Shared::default();
        let cfg = voxctrl_config::AppConfig::default();
        let mut rec = Recording::start(&shared, &cfg, 80);
        shared.start_conversation(80);
        let mut buffer = Vec::new();
        assert!(!push_for(&mut rec, &shared, &mut buffer, 0.5, false, false));
        // The reply starts, and the canceller hasn't learned it yet.
        assert!(!push_for(&mut rec, &shared, &mut buffer, 0.9, true, true), "the reply's own start");
        assert!(!push_for(&mut rec, &shared, &mut buffer, 0.5, false, true));
        // Once it has, the person talking over it stops it.
        assert!(push_for(&mut rec, &shared, &mut buffer, 0.8, true, true), "talking over the reply");
    }

    #[test]
    fn a_conversation_lasts_until_the_recording_stops() {
        let shared = Shared::default();
        let cfg = voxctrl_config::AppConfig::default();
        let mut rec = Recording::start(&shared, &cfg, 50);
        assert!(!rec.in_conversation(&shared));
        shared.start_conversation(rec.id());
        assert!(rec.in_conversation(&shared));
        assert!(!shared.in_conversation(51));
        // The last part still goes to the agent; then it ends.
        rec.finish(&shared, 50);
        assert!(rec.in_conversation(&shared));
        shared.end_conversation(51);
        assert!(rec.in_conversation(&shared));
        shared.end_conversation(50);
        assert!(!rec.in_conversation(&shared));
    }

    #[test]
    fn other_outputs_pass_through() {
        let shared = Shared::default();
        let mut d = Deliveries::default();
        let out = d.route(&shared, final_output(30, "hello send"), &woken);
        assert_eq!(texts(&out), ["hello send"]);
        let interim = InferenceOutput { is_interim: true, ..final_output(30, "x") };
        assert_eq!(d.route(&shared, interim, &woken).len(), 1);
    }
}
