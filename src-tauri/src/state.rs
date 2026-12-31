use std::collections::HashSet;
use std::sync::{
    atomic::{AtomicBool, AtomicU32, Ordering},
    Arc,
};

use tokio::sync::Mutex;
use voxctrl_config::Config;
use voxctrl_routing::OutputTargetRouter;

/// A command-executed overlay pill that is currently due on screen.
///
/// The text is kept, not just the deadline, because the pill is delivered to
/// the overlay as a one-shot `command-executed` event and the overlay window
/// is not always there to receive it (#187). Without a compositing manager
/// the window is built on first use and unmapped whenever it has nothing to
/// show (#181), while the event is emitted the instant the command fires —
/// up to a ticker tick before the window exists or is mapped. Keeping the
/// pill here lets `tray::spawn_status_ticker` replay it once the window is
/// actually up. With a compositor the window is mapped for the whole session,
/// so nothing is ever replayed.
#[derive(Clone, Debug)]
pub struct ActiveCommandOverlay {
    pub command: String,
    pub summary: String,
    pub until: std::time::Instant,
}

impl ActiveCommandOverlay {
    /// The pill and the whole seconds it still has to run, or `None` once it
    /// has expired. The remainder is rounded up so a pill with a fraction of
    /// a second left is still shown rather than replayed with a zero duration
    /// (which the frontend reads as "use the configured default").
    pub fn replay(&self, now: std::time::Instant) -> Option<(String, String, u32)> {
        let left = self.until.checked_duration_since(now)?;
        if left.is_zero() {
            return None;
        }
        let secs = left.as_secs_f64().ceil().max(1.0) as u32;
        Some((self.command.clone(), self.summary.clone(), secs))
    }
}

/// All shared mutable state, behind Arc so it can be handed to Tauri commands.
pub struct AppState {
    pub config: Arc<Mutex<Config>>,
    pub router: Arc<OutputTargetRouter>,

    /// True while a hotkey hold/toggle is active (recording)
    pub recording: Arc<AtomicBool>,
    /// True while speech transcription/OpenAI post-processing is running
    pub processing: Arc<AtomicBool>,
    /// True while an interim (mid-recording) transcription pass is running
    pub interim_in_flight: Arc<AtomicBool>,
    /// True for a recording whose overlay shows live transcript text (a
    /// built-in style with live text switched on, or a custom overlay whose
    /// HTML has a `data-voxctrl-live-*` element), which is what turns on the
    /// extra mid-recording transcription passes that feed it. Decided when
    /// the recording starts.
    pub live_text_wanted: Arc<AtomicBool>,
    /// Whether the current speech engine can produce live text at all (a
    /// local engine that isn't a heavy model without a GPU). Mirrors the
    /// config so the status ticker can report it without locking.
    pub live_text_capable: Arc<AtomicBool>,
    /// The live transcript of the current recording: committed words, the
    /// uncommitted tail, and the pass in flight. See `live_text.rs`.
    pub live_session: Arc<std::sync::Mutex<crate::live_text::LiveSession>>,
    /// How long the last mid-recording pass took the speech model, in ms.
    /// Spaces out the next pass so the passes can't monopolise the CPU
    /// (`live_text::pass_interval_ms`).
    pub last_interim_ms: Arc<std::sync::atomic::AtomicU32>,
    /// The app focused when the recording with this session id started, for
    /// per-app cleanup styling (`S1MiniConfig::styling_for`). Only looked up
    /// when there are per-app rules; `None` when the desktop can't say.
    pub focused_app: Arc<std::sync::Mutex<(u64, Option<String>)>>,
    /// True when the current recording's interim passes are also used for
    /// early voice-command detection (`features.early_command_detection`).
    pub interim_for_commands: Arc<AtomicBool>,
    /// True when the audio in the interim pass in flight starts at the
    /// beginning of the recording. Live-text passes transcribe a rolling
    /// window of the most recent audio, which must not be mistaken for the
    /// opening of the utterance, where a command trigger is spoken.
    pub interim_from_start: Arc<AtomicBool>,
    /// True while TTS is playing back
    pub speaking: Arc<AtomicBool>,
    /// Live mirror of `ui.show_overlay` so the hot status-forwarding loops can
    /// gate the native overlay without locking the config on every audio sample.
    pub overlay_enabled: Arc<AtomicBool>,
    /// True while MCP server is actively recording/listening to the microphone
    pub mcp_recording: Arc<AtomicBool>,
    /// Hands-free mode: what the audio and delivery threads share about
    /// the recording under way (`crate::hands_free`).
    pub hands_free: Arc<crate::hands_free::Shared>,
    /// What the agent says aloud, for MCP's `wait_for_speech`.
    pub speech_feed: Arc<voxctrl_mcp::SpeechFeed>,
    /// Live mirror of `mcp.speech_feed`, read by the TTS thread, which can't
    /// wait on the config lock.
    pub speech_feed_on: Arc<AtomicBool>,
    /// Live mirror of `mcp.server_enabled`. The MCP sockets stay bound once
    /// opened; this decides whether they still answer.
    pub mcp_enabled: Arc<AtomicBool>,
    /// The command-executed overlay pill that should currently be showing, if
    /// any. Set by `services::register_command_trigger_target` and read by
    /// `tray::spawn_status_ticker`'s overlay-visibility decision — see that
    /// function's doc comment for why this needs to live in shared state
    /// rather than only being a frontend timer.
    ///
    /// It carries the pill's text, not just its deadline, because the overlay
    /// window may not exist (or may be unmapped) at the moment the command
    /// fires — see [`ActiveCommandOverlay`].
    pub command_overlay: Arc<std::sync::Mutex<Option<ActiveCommandOverlay>>>,
    /// When the last recording stopped (the key was released). Only used to
    /// log how long the text then took to arrive.
    pub released_at: Arc<std::sync::Mutex<Option<std::time::Instant>>>,
    /// True while the user is recording a new keybind in the settings UI.
    /// Any hotkey gesture event received while this is true is silently dropped,
    /// so the user cannot accidentally trigger dictation while pressing keys
    /// to set up a new binding.
    pub hotkeys_inhibited: Arc<AtomicBool>,
    /// True when dynamic stream has successfully opened and is active (Option A)
    pub audio_ready: Arc<AtomicBool>,
    /// Live sync atomic flag for dynamic stream preference
    pub dynamic_stream: Arc<AtomicBool>,
    /// True when Svelte settings Audio tab is actively monitoring audio level
    pub monitoring: Arc<AtomicBool>,
    /// Live input device index, mapped to u32::MAX when None (default system device)
    pub input_device_index: Arc<AtomicU32>,
    /// Live gain value, stored as f32 bits
    pub gain: Arc<AtomicU32>,
    /// Live noise-suppression preference, read by the capture callback
    pub noise_suppression: Arc<AtomicBool>,

    /// Total words injected this session
    pub word_count: Arc<std::sync::atomic::AtomicU32>,

    /// Most recent transcription result (shown in the overlay)
    pub last_text: Arc<Mutex<String>>,

    /// Monotonic counter — incremented each time last_text is written.
    /// MCP transcribe_voice uses this to detect a new result vs a stale one.
    pub last_text_version: Arc<std::sync::atomic::AtomicU64>,

    /// Currently active dictation target ID
    pub active_target: Arc<Mutex<String>>,

    /// Currently active keybind display name/label
    pub active_binding_label: Arc<Mutex<String>>,

    /// Currently active hotkey binding ID
    pub active_binding_id: Arc<Mutex<String>>,

    /// Currently configured target definitions (in-memory cache for fast lookups).
    /// Replace it through [`AppState::set_targets`], which also bumps
    /// `targets_version`.
    pub targets: Arc<Mutex<Vec<voxctrl_routing::OutputTarget>>>,

    /// Incremented every time `targets` is replaced, so anything caching a
    /// value derived from the targets (the tray's target label) can tell its
    /// cache is stale without re-deriving it on every tick.
    pub targets_version: Arc<std::sync::atomic::AtomicU64>,

    /// The saved hotkey bindings (in-memory cache, kept current by the
    /// `save_bindings` command), so the dictation path can look up a
    /// binding's per-hotkey settings without re-reading `bindings.toml`.
    pub bindings: Arc<Mutex<Vec<voxctrl_routing::HotkeyBinding>>>,

    /// Channel sender to send empty audio chunks as sentinels to unblock the coordinator thread
    pub audio_tx: crossbeam_channel::Sender<Vec<f32>>,
    /// Nudges the audio capture supervisor when a flag it watches changes, so
    /// a dynamic stream opens the microphone on the keypress instead of on the
    /// supervisor's next poll — the interval that used to eat the first
    /// syllable of the utterance.
    pub audio_wake: crossbeam_channel::Sender<()>,

    /// Channel sender for notifying the inference worker thread of configuration changes
    pub inference_config_tx: crossbeam_channel::Sender<Arc<voxctrl_config::AppConfig>>,

    /// Playback engine handle
    pub tts_handle: Arc<Mutex<Option<voxctrl_tts::TtsEngineHandle>>>,

    /// Set of active FIFO response pipes currently being listened to
    pub active_fifos: Arc<Mutex<HashSet<String>>>,

    /// True while the TTS stop key is part of the listener's binding set.
    ///
    /// Where the desktop owns the key grab, a standing registration on bare
    /// Escape would take the key from every other app, so `stop_key` holds it
    /// only while VoxCtrl speaks. `stop_key::spawn` is the only writer; every
    /// reload path reads it, so a save from the settings window cannot drop a
    /// grab that is in use or resurrect one that was given back.
    pub stop_key_held: Arc<AtomicBool>,

    /// Tells the stop-key arbiter that playback started or stopped. Set once,
    /// when the arbiter starts; `set_speaking` is called from the playback
    /// thread, so this has to be lock-free and usable without a tokio runtime.
    pub speaking_tx: Arc<std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<bool>>>,

    /// Channel for sending hotkey configurations directly to background threads
    pub hotkey_reloader: Arc<Mutex<Option<crossbeam_channel::Sender<Vec<voxctrl_routing::HotkeyBinding>>>>>,

    /// Channel for forwarding hotkey gestures from listener to app coordinator
    pub hotkey_gesture_tx: Arc<Mutex<Option<voxctrl_hotkeys::GestureSender>>>,

    /// Live view of whether the global hotkey listener can actually see a
    /// keyboard. Drives the "finish setup" warnings — without it a missing
    /// permission is indistinguishable from a hotkey the user never pressed.
    pub hotkey_health: Arc<voxctrl_hotkeys::ListenerHealth>,

    /// Channel sender for `{"type":"position",...}` messages that reposition
    /// the dictation overlay window when `config.ui.overlay_position` /
    /// `overlay_monitor` change — see its consumer in `lib.rs`.
    pub overlay_tx: crossbeam_channel::Sender<String>,

    /// The update found by the last check, if there was one. Held so the update
    /// window can be opened, closed and reopened without asking GitHub again,
    /// and so installing does not have to re-resolve which asset to fetch.
    pub pending_update: Arc<Mutex<Option<voxctrl_update::PendingUpdate>>>,

    /// True while an update is downloading or being written into place. Guards
    /// against a second "Update and restart" — from an impatient click or a
    /// second window — starting a parallel download over the same file.
    pub updating: Arc<AtomicBool>,
    /// Recent dictations (the History window, tray → History). In memory unless the user
    /// opted in to an encrypted copy on disk; see `history.rs`.
    pub history: Arc<crate::history::HistoryService>,
    /// The conversation with an AI agent, when one is set up (docs/agents.md).
    pub agent: Arc<crate::agent::AgentService>,
    /// Recording notes: the recording under way and the notes kept
    /// (docs/recording-notes.md).
    pub notes: Arc<crate::notes::NotesService>,
}

impl AppState {
    /// A dictation is being recorded. Not a recording for notes, which has
    /// the microphone to itself while it runs (`notes.active()`).
    pub fn is_recording(&self) -> bool {
        self.recording.load(Ordering::SeqCst) && !self.notes.active()
    }

    pub fn is_speaking(&self) -> bool {
        self.speaking.load(Ordering::SeqCst)
    }

    pub fn is_hotkeys_inhibited(&self) -> bool {
        self.hotkeys_inhibited.load(Ordering::SeqCst)
    }

    pub fn set_hotkeys_inhibited(&self, v: bool) {
        self.hotkeys_inhibited.store(v, Ordering::SeqCst);
        self.hotkey_health.set_recorder_open(v);
    }

    pub fn is_processing(&self) -> bool {
        self.processing.load(Ordering::SeqCst)
    }

    pub fn set_processing(&self, v: bool) {
        self.processing.store(v, Ordering::SeqCst);
    }

    pub fn is_interim_in_flight(&self) -> bool {
        self.interim_in_flight.load(Ordering::SeqCst)
    }

    pub fn set_interim_in_flight(&self, v: bool) {
        self.interim_in_flight.store(v, Ordering::SeqCst);
    }

    pub fn is_audio_ready(&self) -> bool {
        self.audio_ready.load(Ordering::SeqCst)
    }

    pub fn set_dynamic_stream(&self, v: bool) {
        self.dynamic_stream.store(v, Ordering::SeqCst);
        self.wake_audio();
    }

    /// Tell the capture supervisor to look at its flags now. Never blocks: the
    /// channel holds one pending nudge and a second one would say nothing the
    /// first does not.
    fn wake_audio(&self) {
        let _ = self.audio_wake.try_send(());
    }

    pub fn set_monitoring(&self, v: bool) {
        self.monitoring.store(v, Ordering::SeqCst);
        self.wake_audio();
        if !v {
            let _ = self.audio_tx.send(Vec::new());
        }
    }

    pub fn set_input_device_index(&self, v: Option<u32>) {
        self.input_device_index.store(v.unwrap_or(u32::MAX), Ordering::SeqCst);
        self.wake_audio();
    }

    pub fn set_noise_suppression(&self, v: bool) {
        self.noise_suppression.store(v, Ordering::SeqCst);
    }

    pub fn set_gain(&self, v: f32) {
        self.gain.store(v.to_bits(), Ordering::SeqCst);
    }

    /// Start capturing, and stop anything VoxCtrl is saying while it does.
    ///
    /// Every path that starts dictation goes through this rather than
    /// `set_recording(true)`: the hotkey gesture, the settings window, the D-Bus
    /// service a desktop shortcut pokes, and MCP voice capture. A user who
    /// starts talking over a spoken response means to interrupt it — and
    /// capturing while the speakers are still going also feeds VoxCtrl's own
    /// voice back into the microphone.
    ///
    /// `TtsEngineHandle::stop` rather than the raw sink stop, so the generation
    /// counter is bumped: a streaming engine would otherwise keep appending the
    /// frames it already had in flight and pick the sentence back up.
    pub async fn begin_recording(&self) {
        if self.notes.active() {
            if self.notes.should_say_paused() {
                voxctrl_inject::show_notification(
                    "VoxCtrl notes",
                    "Dictation is paused while you record notes. Stop the recording to dictate.",
                );
            }
            return;
        }
        if let Some(tts) = self.tts_handle.lock().await.as_ref() {
            tts.stop();
        }
        self.set_recording(true);
    }

    /// Prefer `begin_recording` to start dictation — it also interrupts
    /// playback. This is the plain flag, and the only way to clear it.
    /// While notes are being recorded it does nothing: a dictation key let go
    /// must not end them.
    pub fn set_recording(&self, v: bool) {
        if !self.notes.active() {
            self.capture(v);
        }
    }

    /// Open or close the microphone, for a dictation or for notes.
    pub fn capture(&self, v: bool) {
        self.recording.store(v, Ordering::SeqCst);
        voxctrl_hotkeys::set_recording(v);
        // Straight after the flag, and before anything else: in dynamic-stream
        // mode this nudge is what opens the microphone, and the time until it
        // does is missing from the front of what the user is already saying.
        self.wake_audio();
        if !v {
            *self.released_at.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
            let _ = self.audio_tx.send(Vec::new());
        }
    }

    /// [`set_recording(false)`](Self::set_recording) for the thread that
    /// consumes the audio channel, which must not use that one: it ends by
    /// sending an empty chunk down the channel to wake this very thread, and
    /// the channel is bounded, so with it full the thread would wait for ever
    /// on room only it can make. It needs no waking; it is already here.
    pub fn end_recording_from_audio_thread(&self) {
        self.recording.store(false, Ordering::SeqCst);
        voxctrl_hotkeys::set_recording(false);
        self.wake_audio();
        *self.released_at.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
    }

    /// Milliseconds since the last recording stopped, for timing logs.
    pub fn ms_since_release(&self) -> Option<u128> {
        self.released_at.lock().unwrap_or_else(|e| e.into_inner()).map(|t| t.elapsed().as_millis())
    }

    pub fn set_speaking(&self, v: bool) {
        self.speaking.store(v, Ordering::SeqCst);
        // Wakes the stop-key arbiter so the grab is taken as playback starts
        // rather than at the next tick. Nothing here can block: this runs on
        // the playback thread, which has no tokio runtime and an audio deadline.
        if let Some(tx) = self.speaking_tx.get() {
            let _ = tx.send(v);
        }
    }

    pub fn is_live_text_capable(&self) -> bool {
        self.live_text_capable.load(Ordering::SeqCst)
    }

    pub fn set_live_text_capable(&self, v: bool) {
        self.live_text_capable.store(v, Ordering::SeqCst);
    }

    pub fn is_overlay_enabled(&self) -> bool {
        self.overlay_enabled.load(Ordering::SeqCst)
    }

    pub fn set_overlay_enabled(&self, v: bool) {
        self.overlay_enabled.store(v, Ordering::SeqCst);
    }

    pub fn is_speech_feed_on(&self) -> bool {
        self.speech_feed_on.load(Ordering::SeqCst)
    }

    pub fn set_speech_feed_on(&self, v: bool) {
        self.speech_feed_on.store(v, Ordering::SeqCst);
    }

    pub fn is_mcp_enabled(&self) -> bool {
        self.mcp_enabled.load(Ordering::SeqCst)
    }

    /// An utterance started playing. Only the agent's replies go to the speech
    /// feed (they carry the agent's name as their source), and only while the
    /// user has it turned on.
    /// `length` is how long it will play for, when the engine knows.
    pub fn speech_started(&self, utterance: &voxctrl_tts::Utterance, length: Option<std::time::Duration>) {
        if !self.is_speech_feed_on() {
            return;
        }
        if let Some(agent) = utterance.source_label.as_deref().filter(|s| !s.is_empty() && *s != "prewarm") {
            self.speech_feed.started(&utterance.text, agent, length);
        }
    }

    /// Whatever was playing ended.
    pub fn speech_ended(&self) {
        if self.is_speech_feed_on() {
            self.speech_feed.ended();
        }
    }

    /// Mark the command-executed overlay pill active for `duration` from now,
    /// showing `command` and `summary`.
    pub fn activate_command_overlay(&self, command: &str, summary: &str, duration: std::time::Duration) {
        *self.command_overlay.lock().unwrap() = Some(ActiveCommandOverlay {
            command: command.to_string(),
            summary: summary.to_string(),
            until: std::time::Instant::now() + duration,
        });
    }

    /// Stop showing the command-executed overlay pill now.
    pub fn clear_command_overlay(&self) {
        *self.command_overlay.lock().unwrap() = None;
    }

    /// Whether the command-executed overlay pill should still be showing.
    pub fn is_command_overlay_active(&self) -> bool {
        self.command_overlay.lock().unwrap().as_ref().is_some_and(|c| std::time::Instant::now() < c.until)
    }

    /// The command pill that is still due to be on screen, with however much
    /// of its time is left — for replaying it to an overlay window that was
    /// not there to receive the original event (see [`ActiveCommandOverlay`]).
    /// `None` once it has expired.
    pub fn active_command_overlay(&self) -> Option<(String, String, u32)> {
        self.command_overlay.lock().unwrap().as_ref().and_then(|c| c.replay(std::time::Instant::now()))
    }

    /// Claim the right to run an update, returning false if one is already
    /// running. Compare-and-swap rather than a check followed by a store: two
    /// clicks a millisecond apart must not both get through.
    pub fn begin_update(&self) -> bool {
        self.updating.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }

    pub fn end_update(&self) {
        self.updating.store(false, Ordering::SeqCst);
    }

    pub fn is_updating(&self) -> bool {
        self.updating.load(Ordering::SeqCst)
    }

    pub fn is_mcp_recording(&self) -> bool {
        self.mcp_recording.load(Ordering::SeqCst)
    }

    pub fn set_mcp_recording(&self, v: bool) {
        self.mcp_recording.store(v, Ordering::SeqCst);
    }

    /// Replace the in-memory targets cache and mark it changed.
    pub async fn set_targets(&self, targets: Vec<voxctrl_routing::OutputTarget>) {
        *self.targets.lock().await = targets;
        self.targets_version.fetch_add(1, Ordering::SeqCst);
    }

    /// The saved binding with this id, if there is one.
    ///
    /// Blocks on the lock, so it is for the pipeline's own threads; calling it
    /// from async code would panic.
    pub fn binding(&self, id: &str) -> Option<voxctrl_routing::HotkeyBinding> {
        if id.is_empty() {
            return None;
        }
        self.bindings.blocking_lock().iter().find(|b| b.id == id).cloned()
    }

    pub fn targets_version(&self) -> u64 {
        self.targets_version.load(Ordering::SeqCst)
    }

    pub fn increment_words(&self, n: u32) {
        self.word_count.fetch_add(n, Ordering::SeqCst);
    }

    pub fn total_words(&self) -> u32 {
        self.word_count.load(Ordering::SeqCst)
    }

    /// Start loading the TTS model now, before anything asks it to speak.
    ///
    /// The load takes seconds, so kicking it off the moment we know speech is
    /// coming (the user has just started dictating, or a spoken command was
    /// recognised mid-speech) hides most of that behind the time they spend
    /// talking. That holds in both memory modes: on-demand drops the model
    /// when idle, and always-loaded without pre-warming loads it lazily. When
    /// the model is already resident the worker treats this as a no-op.
    pub async fn preload_tts(&self) {
        if !self.config.lock().await.data.tts.enabled {
            return;
        }
        if let Some(tts) = self.tts_handle.lock().await.as_ref() {
            tts.preload();
        }
    }

    /// True when dictating through `target_id` is likely to end in speech —
    /// either the target speaks the transcript itself, or it has a response
    /// pipe whose reply VoxCtrl reads back. Used to decide whether a recording
    /// is worth pre-loading the TTS model for; dictating into an editor is not.
    pub async fn target_leads_to_speech(&self, target_id: &str) -> bool {
        use voxctrl_routing::DeliveryType;
        let targets = self.targets.lock().await;
        targets.iter().any(|t| {
            t.id == target_id
                && (matches!(t.delivery, DeliveryType::Speak | DeliveryType::Answer)
                    || t.response_pipe.as_deref().is_some_and(|p| !p.trim().is_empty()))
        })
    }

    /// Pre-load the TTS model if `target_id` is one that ends in speech.
    pub async fn preload_tts_for_target(&self, target_id: &str) {
        if target_id.is_empty() || self.target_leads_to_speech(target_id).await {
            self.preload_tts().await;
        }
    }

    /// Start a responder for every target response pipe not already watched.
    ///
    /// Responders look the TTS worker up per line (see
    /// `voxctrl_tts::run_fifo_responder`), so one started while TTS is off
    /// begins speaking as soon as it is turned on, and none needs restarting
    /// when the worker is replaced.
    pub async fn spawn_fifo_responders(&self) {
        let targets_guard = self.targets.lock().await;
        let mut active_fifos_guard = self.active_fifos.lock().await;

        for target in targets_guard.iter() {
            if let Some(ref pipe_path) = target.response_pipe {
                if !pipe_path.trim().is_empty() && active_fifos_guard.insert(pipe_path.clone()) {
                    tokio::spawn(voxctrl_tts::run_fifo_responder(pipe_path.clone(), self.tts_handle.clone()));
                }
            }
        }
    }
}

#[cfg(test)]
mod command_overlay_tests {
    use super::ActiveCommandOverlay;
    use std::time::{Duration, Instant};

    fn pill(until: Instant) -> ActiveCommandOverlay {
        ActiveCommandOverlay { command: "Notes".into(), summary: "buy milk".into(), until }
    }

    /// The replay carries the pill's own text, so the window that missed the
    /// original event shows the same thing it would have (#187).
    #[test]
    fn a_live_pill_replays_with_its_text() {
        let now = Instant::now();
        let (command, summary, secs) = pill(now + Duration::from_secs(3)).replay(now).expect("still live");
        assert_eq!(command, "Notes");
        assert_eq!(summary, "buy milk");
        assert_eq!(secs, 3);
    }

    /// Rounded up, never to zero: the frontend reads a zero duration as "use
    /// the configured default", which would outlast the pill it replaces.
    #[test]
    fn a_part_second_left_still_replays_for_a_second() {
        let now = Instant::now();
        assert_eq!(pill(now + Duration::from_millis(1200)).replay(now).unwrap().2, 2);
        assert_eq!(pill(now + Duration::from_millis(50)).replay(now).unwrap().2, 1);
    }

    /// An expired pill is not put back on screen by a window appearing late.
    #[test]
    fn an_expired_pill_does_not_replay() {
        let now = Instant::now();
        assert!(pill(now).replay(now).is_none());
        assert!(pill(now - Duration::from_secs(1)).replay(now).is_none());
    }
}
