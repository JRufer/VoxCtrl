//! Recording notes: record a meeting, turn it into text as it goes, and have
//! the hosted agent write a summary, decisions and suggested to-dos
//! (docs/recording-notes.md). The parts with no microphone or window in them
//! are in `crates/voxctrl-notes`.
//!
//! While notes are being recorded the microphone is theirs: dictation is
//! refused (`AppState::begin_recording`). The audio is only ever in memory,
//! in parts of half a minute at most, each dropped once it is text. Nothing
//! of what was said is logged.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::Emitter;
use voxctrl_config::{AppConfig, BackendChoice};
use voxctrl_inference::{InferenceOutput, InferenceRequest};
use voxctrl_notes::{Cutter, Note, Store, SAMPLE_RATE};
use voxctrl_routing::{GestureType, HotkeyBinding, NOTES_BINDING_ID};

use crate::state::AppState;

/// The longest recording: four hours.
const MAX_SAMPLES: usize = 4 * 3600 * SAMPLE_RATE;
/// The most audio that may wait to become text (about 115 MB). A computer
/// that falls this far behind the speaker stops the recording.
const MAX_WAITING: usize = 30 * 60 * SAMPLE_RATE;
/// How long a speech server out of reach is tried again for one part.
const RETRY_FOR: Duration = Duration::from_secs(10 * 60);
/// No sound at all for this long means the microphone is not working.
const NO_AUDIO_AFTER: Duration = Duration::from_secs(5);

/// Why there are no notes to record while the agent does not write them.
const NOT_OFFERED: &str =
    "Your agent does not write notes on recordings. Vox AI does: sign in under Settings → Account to use it.";

/// The recording under way.
struct Recording {
    id: String,
    cutter: Cutter,
    samples: usize,
    /// Stop was asked for: the next empty chunk ends it.
    stopping: bool,
}

enum Job {
    Part { id: String, audio: Vec<f32> },
    End { id: String, seconds: u32 },
}

/// What is being done to a note that is not being recorded any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Work {
    /// What was recorded is still being turned into text.
    Transcribing,
    /// The agent is writing the notes.
    Writing,
}

pub struct NotesService {
    pub store: Store,
    recording: Mutex<Option<Recording>>,
    /// Whether `recording` holds one, readable without the lock.
    active: AtomicBool,
    /// Samples cut but not yet text.
    waiting: AtomicUsize,
    working: Mutex<HashMap<String, Work>>,
    offers: Mutex<voxctrl_agent::Offers>,
    jobs: crossbeam_channel::Sender<Job>,
    /// Taken by the worker ([`spawn`]).
    todo: Mutex<Option<crossbeam_channel::Receiver<Job>>>,
    /// The on-device speech engine.
    engine: crossbeam_channel::Sender<InferenceRequest>,
    /// When "dictation is paused" was last said.
    refused: Mutex<Option<Instant>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl NotesService {
    pub fn default_folder() -> PathBuf {
        dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("voxctrl").join("notes")
    }

    pub fn new(folder: PathBuf, engine: crossbeam_channel::Sender<InferenceRequest>) -> Self {
        let (jobs, todo) = crossbeam_channel::unbounded();
        Self {
            store: Store::new(folder),
            recording: Mutex::new(None),
            active: AtomicBool::new(false),
            waiting: AtomicUsize::new(0),
            working: Mutex::new(HashMap::new()),
            offers: Mutex::new(voxctrl_agent::Offers::default()),
            jobs,
            todo: Mutex::new(Some(todo)),
            engine,
            refused: Mutex::new(None),
        }
    }

    /// Notes are being recorded: the microphone is not dictation's.
    pub fn active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    /// The recording under way and how many seconds it has.
    pub fn current(&self) -> Option<(String, u32)> {
        lock(&self.recording).as_ref().map(|r| (r.id.clone(), (r.samples / SAMPLE_RATE) as u32))
    }

    pub fn seconds(&self) -> Option<u32> {
        if !self.active() {
            return None;
        }
        self.current().map(|(_, seconds)| seconds)
    }

    pub fn offers(&self) -> voxctrl_agent::Offers {
        *lock(&self.offers)
    }

    fn work(&self, id: &str, work: Option<Work>) {
        let mut working = lock(&self.working);
        match work {
            Some(work) => working.insert(id.to_string(), work),
            None => working.remove(id),
        };
    }

    /// Whether to say (again) that dictation is paused.
    pub fn should_say_paused(&self) -> bool {
        let mut last = lock(&self.refused);
        let say = last.is_none_or(|at| at.elapsed() > Duration::from_secs(10));
        if say {
            *last = Some(Instant::now());
        }
        say
    }

    /// The audio thread's next chunk, when it belongs to a recording for
    /// notes; `false` leaves it to dictation. An empty chunk is the wake-up
    /// that follows a stop. `true` in the answer's second half: the
    /// recording ended by itself, at its limit.
    pub fn take(&self, chunk: &[f32]) -> (bool, Option<&'static str>) {
        if !self.active() {
            return (false, None);
        }
        let mut slot = lock(&self.recording);
        let Some(recording) = slot.as_mut() else { return (false, None) };
        if chunk.is_empty() {
            if recording.stopping {
                self.end(&mut slot);
            }
            return (true, None);
        }
        recording.samples += chunk.len();
        if let Some(audio) = recording.cutter.push(chunk) {
            self.waiting.fetch_add(audio.len(), Ordering::SeqCst);
            let _ = self.jobs.send(Job::Part { id: recording.id.clone(), audio });
        }
        let limit = if recording.samples >= MAX_SAMPLES {
            Some("The recording stopped at its four-hour limit. Your notes are being written.")
        } else if self.waiting.load(Ordering::SeqCst) >= MAX_WAITING {
            Some(
                "The recording stopped because this computer can't turn speech into text fast enough. \
                 The rest is being finished. A smaller speech model keeps up better.",
            )
        } else {
            None
        };
        if limit.is_some() {
            self.end(&mut slot);
        }
        (true, limit)
    }

    /// Hand over what is left of the recording and let the microphone go.
    fn end(&self, slot: &mut Option<Recording>) {
        let Some(mut recording) = slot.take() else { return };
        let audio = recording.cutter.finish();
        self.waiting.fetch_add(audio.len(), Ordering::SeqCst);
        self.work(&recording.id, Some(Work::Transcribing));
        let seconds = (recording.samples / SAMPLE_RATE) as u32;
        let _ = self.jobs.send(Job::Part { id: recording.id.clone(), audio });
        let _ = self.jobs.send(Job::End { id: recording.id, seconds });
        self.active.store(false, Ordering::SeqCst);
    }
}

fn now_ms() -> u64 {
    chrono::Utc::now().timestamp_millis().max(0) as u64
}

fn emit_change() {
    if let Some(app) = crate::window::get_app_handle() {
        let _ = app.emit("notes-changed", ());
    }
}

fn notify(text: &str) {
    voxctrl_inject::show_notification("VoxCtrl notes", text);
}

/// Start recording notes. The error is in words for the person.
pub async fn start(state: &Arc<AppState>) -> Result<(), String> {
    let notes = &state.notes;
    if notes.active() {
        return Ok(());
    }
    if !notes.offers().recording_notes {
        return Err(NOT_OFFERED.into());
    }
    if state.is_recording() {
        return Err("You are dictating. Finish that first.".into());
    }
    if let Some(problem) = crate::window::setup_blocker(state).await {
        return Err(problem);
    }
    let note = Note { started_at: now_ms(), ..Note::default() };
    let id = note.id();
    notes.store.save(&note).map_err(|e| format!("{e:#}"))?;
    if let Some(tts) = state.tts_handle.lock().await.as_ref() {
        tts.stop();
    }
    {
        let mut slot = lock(&notes.recording);
        if slot.is_some() {
            let _ = notes.store.delete(&id);
            return Ok(());
        }
        *slot = Some(Recording { id: id.clone(), cutter: Cutter::default(), samples: 0, stopping: false });
        notes.active.store(true, Ordering::SeqCst);
    }
    state.capture(true);
    tracing::info!("Notes: recording started");
    notify("Recording notes. Let the people around you know. Dictation is paused until you stop.");
    changed(state);
    let state = state.clone();
    tokio::spawn(async move { watch(&state, &id).await });
    Ok(())
}

/// Stop recording. The rest is turned into text and the notes written on
/// their own; the Notes window shows how far that is.
pub fn stop(state: &AppState) {
    match lock(&state.notes.recording).as_mut() {
        Some(recording) => recording.stopping = true,
        None => return,
    }
    tracing::info!("Notes: recording stopped");
    // Ends with the empty chunk that makes the audio thread finish it.
    state.capture(false);
    changed(state);
}

pub async fn toggle(state: &Arc<AppState>) {
    if state.notes.active() {
        stop(state);
        show_window();
    } else if let Err(problem) = start(state).await {
        notify(&problem);
    }
}

fn show_window() {
    if let Some(app) = crate::window::get_app_handle() {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            crate::window::open_from_main_thread(&handle, |app| {
                if let Err(e) = crate::window::open_notes_window(app) {
                    tracing::error!("Could not open Notes: {e}");
                }
            });
        });
    }
}

/// Say so when the microphone gives nothing, and end a recording whose
/// microphone could not be opened at all.
async fn watch(state: &Arc<AppState>, id: &str) {
    let started = Instant::now();
    let mut said = false;
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let (samples, stopping) = match lock(&state.notes.recording).as_ref().filter(|r| r.id == id) {
            Some(r) => (r.samples, r.stopping),
            None => return changed(state),
        };
        if stopping {
            continue;
        }
        // The recorder clears the flag itself when the device won't open.
        if !state.recording.load(Ordering::SeqCst) {
            notify("The microphone could not be opened, so the recording stopped. Check Settings → Audio.");
            stop(state);
        } else if !said && started.elapsed() > NO_AUDIO_AFTER && (samples == 0 || !state.is_audio_ready()) {
            said = true;
            notify("No sound is arriving from the microphone. Check the input device in Settings → Audio.");
        }
    }
}

/// Tell the tray and the Notes window that something changed.
pub fn changed(state: &AppState) {
    if let Some(app) = crate::window::get_app_handle() {
        let offers = state.notes.offers();
        let offered = offers.recording_notes;
        let any = offered || offers.task_create || offers.conversation_messages || !state.notes.store.list().is_empty();
        crate::tray::update_tray_notes(&app, any, offered || state.notes.active(), state.notes.active());
    }
    emit_change();
}

/// Start the worker that turns parts into text, finish what an earlier run
/// left, and keep asking the agent whether it writes notes.
pub fn spawn(state: Arc<AppState>) {
    // A recording cut short by a crash or a shutdown: its text is all there is.
    for note in state.notes.store.list().iter().filter(|n| !n.complete) {
        let _ = state.notes.store.update(&note.id(), |n| {
            n.complete = true;
            n.problem = Some("VoxCtrl closed before this recording was finished.".into());
        });
    }
    let Some(todo) = lock(&state.notes.todo).take() else { return };
    let worker = state.clone();
    let rt = tokio::runtime::Handle::current();
    std::thread::Builder::new().name("voxctrl-notes".into()).spawn(move || run(&worker, &todo, &rt)).ok();
    tokio::spawn(async move { follow_offers(&state).await });
}

/// Ask the agent what it offers: when its settings change, now and then until
/// it writes notes, and rarely after that.
async fn follow_offers(state: &Arc<AppState>) {
    let mut asked: Option<(String, Instant)> = None;
    let mut first = true;
    loop {
        let cfg = state.config.lock().await.data.clone();
        let usable = cfg.agent.enabled && crate::account::agent_unlocked();
        let who =
            format!("{usable}|{}|{}|{}|{:?}", cfg.agent.on_server, cfg.agent.kind, cfg.agent.url, cfg.agent.api_key);
        let before = state.notes.offers();
        let every = Duration::from_secs(if before.recording_notes { 6 * 3600 } else { 10 * 60 });
        if asked.as_ref().is_none_or(|(w, at)| *w != who || at.elapsed() > every) {
            let same = asked.as_ref().is_some_and(|(w, _)| *w == who);
            let answer = match usable {
                true => match state.agent.link(&cfg).await {
                    Ok(link) => link.offers().await,
                    Err(e) => Err(e),
                },
                false => Ok(voxctrl_agent::Offers::default()),
            };
            // An agent out of reach for now still offers what it did.
            let now = answer.unwrap_or(if same { before } else { voxctrl_agent::Offers::default() });
            asked = Some((who, Instant::now()));
            if now != before || first {
                *lock(&state.notes.offers) = now;
                state.agent.set_takes_notes(now.recording_notes);
                changed(state);
                first = false;
            }
        }
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
}

fn run(state: &Arc<AppState>, todo: &crossbeam_channel::Receiver<Job>, rt: &tokio::runtime::Handle) {
    while let Ok(job) = todo.recv() {
        match job {
            Job::Part { id, audio } => {
                let samples = audio.len();
                let heard =
                    if state.notes.store.find(&id).is_some() { transcribe(state, audio) } else { Ok(String::new()) };
                state.notes.waiting.fetch_sub(samples, Ordering::SeqCst);
                let missed = heard.is_err();
                if let Err(e) = &heard {
                    tracing::warn!("Notes: a part could not be turned into text: {e}");
                }
                let text = heard.unwrap_or_default();
                if missed || !text.trim().is_empty() {
                    keep(state, &id, |n| {
                        n.add_part(&text);
                        n.missed += u32::from(missed);
                    });
                }
            }
            Job::End { id, seconds } => {
                keep(state, &id, |n| {
                    n.seconds = seconds;
                    n.complete = true;
                });
                state.notes.work(&id, None);
                let state = state.clone();
                rt.spawn(async move { write(&state, &id).await });
            }
        }
        emit_change();
    }
}

fn keep(state: &AppState, id: &str, change: impl FnOnce(&mut Note)) -> Option<Note> {
    state.notes.store.update(id, change).unwrap_or_else(|e| {
        tracing::error!("Notes: {e:#}");
        None
    })
}

/// Turn one part into text where dictation is: on the speech server, or on
/// this computer. A server out of reach is the fallback engine's, or is tried
/// again for a while when there is none.
fn transcribe(state: &AppState, audio: Vec<f32>) -> Result<String, String> {
    let started = Instant::now();
    let mut wait = Duration::from_secs(5);
    loop {
        let cfg = state.config.blocking_lock().data.clone();
        let gate = voxctrl_inference::finalize::noise_gate_threshold(cfg.audio.vad_threshold);
        if audio.is_empty() || voxctrl_notes::loudest_second(&audio) < gate {
            return Ok(String::new());
        }
        if cfg.engine.backend != BackendChoice::RemoteOpenAi {
            return on_device(&state.notes.engine, audio);
        }
        let problem = match on_server(&cfg, &audio) {
            Ok(text) => return Ok(text),
            Err(e) => e,
        };
        if voxctrl_inference::is_standby_config(&cfg) {
            return on_device(&state.notes.engine, audio);
        }
        if started.elapsed() > RETRY_FOR {
            return Err(problem);
        }
        std::thread::sleep(wait);
        wait = (wait * 2).min(Duration::from_secs(60));
    }
}

/// What is said in 16 kHz mono `audio`, turned into text where dictation is.
/// Answers right away when a server is out of reach. Blocks.
pub fn hear(state: &AppState, audio: Vec<f32>) -> Result<String, String> {
    let cfg = state.config.blocking_lock().data.clone();
    if cfg.engine.backend != BackendChoice::RemoteOpenAi {
        return on_device(&state.notes.engine, audio);
    }
    on_server(&cfg, &audio).or_else(|problem| {
        if voxctrl_inference::is_standby_config(&cfg) {
            on_device(&state.notes.engine, audio)
        } else {
            Err(problem)
        }
    })
}

fn on_server(cfg: &AppConfig, audio: &[f32]) -> Result<String, String> {
    use voxctrl_inference::backend::{TranscribeRequest, TranscriptionBackend};
    let server = voxctrl_inference::RemoteOpenAiBackend::for_room(cfg.engine.remote_openai.clone());
    let prompt = voxctrl_inference::finalize::initial_prompt(&cfg.features.custom_vocabulary, &cfg.features.snippets);
    let request =
        TranscribeRequest { audio: audio.to_vec(), initial_prompt: Some(prompt), ..TranscribeRequest::default() };
    server.transcribe(&request).map(|r| r.text).map_err(|e| voxctrl_inference::remote_openai::failure_reason(&e))
}

fn on_device(engine: &crossbeam_channel::Sender<InferenceRequest>, audio: Vec<f32>) -> Result<String, String> {
    let (reply, heard) = crossbeam_channel::bounded::<InferenceOutput>(1);
    let request = InferenceRequest {
        audio,
        target_id: String::new(),
        binding_id: None,
        is_interim: false,
        session_id: 0,
        processing: Default::default(),
        binding: None,
        island: None,
        reply: Some(reply),
    };
    let gone = || "the speech engine has stopped".to_string();
    engine.send(request).map_err(|_| gone())?;
    let output = heard.recv().map_err(|_| gone())?;
    match output.error {
        Some(error) => Err(error),
        None => Ok(output.text),
    }
}

/// Have the agent write the notes, carrying on after the pieces it has
/// already done.
pub async fn write(state: &Arc<AppState>, id: &str) {
    let Some(note) = state.notes.store.find(id).filter(|n| n.complete && n.notes.is_none()) else { return };
    {
        let mut working = lock(&state.notes.working);
        if working.contains_key(id) {
            return;
        }
        working.insert(id.to_string(), Work::Writing);
    }
    emit_change();
    let result = ask(state, id, &note).await;
    let title = result.as_ref().ok().map(|n| n.title.clone()).unwrap_or_default();
    let problem = result.as_ref().err().cloned();
    let kept = keep(state, id, |n| match result {
        Ok(notes) => {
            n.notes = Some(notes);
            n.pieces.clear();
            n.problem = None;
        }
        Err(e) => n.problem = Some(e),
    });
    state.notes.work(id, None);
    changed(state);
    if kept.is_none() {
        return; // Deleted meanwhile.
    }
    match problem {
        None if title.is_empty() => notify("Your notes are ready."),
        None => notify(&format!("Your notes are ready: {title}")),
        Some(e) => {
            tracing::warn!("Notes: they could not be written");
            notify(&format!("The notes could not be written. What was said is kept under Notes. {e}"));
        }
    }
}

async fn ask(state: &Arc<AppState>, id: &str, note: &Note) -> Result<voxctrl_notes::Summary, String> {
    if note.transcript.trim().is_empty() {
        return Err(if note.missed > 0 {
            "Speech could not be turned into text. Check Settings → Engine.".into()
        } else {
            "No speech was heard in this recording.".into()
        });
    }
    let cfg = state.config.lock().await.data.clone();
    let link = state.agent.link(&cfg).await?;
    let agent = link.direct()?;
    voxctrl_notes::write(
        &note.transcript,
        note.pieces.clone(),
        |piece| async move { agent.recording_notes(&piece).await },
        |pieces| async move { agent.combine_notes(&pieces).await },
        |done| {
            keep(state, id, |n| n.pieces = done.to_vec());
        },
    )
    .await
}

/// Put the picked suggestions on the to-do list, one after the other; those
/// already there are left alone.
pub async fn add_todos(state: &Arc<AppState>, id: &str, picked: &[usize]) -> Result<Note, String> {
    let gone = || "That note is gone.".to_string();
    let mut note = state.notes.store.find(id).ok_or_else(gone)?;
    let cfg = state.config.lock().await.data.clone();
    let link = state.agent.link(&cfg).await?;
    for &i in picked {
        let Some(title) = note.notes.as_ref().and_then(|n| n.todos.get(i)).cloned() else { continue };
        if note.added.contains(&i) {
            continue;
        }
        link.direct()?.add_task(&title).await?;
        note = keep(state, id, |n| n.added.push(i)).ok_or_else(gone)?;
        emit_change();
    }
    Ok(note)
}

/// A line of the Notes window's list.
#[derive(Debug, Serialize)]
pub struct Line {
    pub id: String,
    pub started_at: u64,
    pub seconds: u32,
    pub title: String,
    pub problem: Option<String>,
    pub work: Option<Work>,
}

/// What the Notes window shows besides the note that is open.
#[derive(Debug, Serialize)]
pub struct View {
    /// The agent writes notes, so recording is possible.
    pub offered: bool,
    /// Suggested to-dos can be added to the user's list.
    pub can_add: bool,
    pub notes: Vec<Line>,
}

pub fn view(state: &AppState) -> View {
    let offers = state.notes.offers();
    let recording = state.notes.current().map(|(id, _)| id);
    let notes = state.notes.store.list();
    let working = lock(&state.notes.working);
    View {
        offered: offers.recording_notes,
        can_add: offers.task_create,
        notes: notes
            .into_iter()
            .filter(|n| Some(n.id()) != recording)
            .map(|n| Line {
                id: n.id(),
                started_at: n.started_at,
                seconds: n.seconds,
                title: n.notes.map(|s| s.title).unwrap_or_default(),
                problem: n.problem,
                work: working.get(&n.started_at.to_string()).copied(),
            })
            .collect(),
    }
}

/// The binding that carries the notes shortcut into the hotkey listener. Like
/// the stop key's it has no target: `pipeline` matches its id.
pub fn shortcut_binding(keys: Vec<String>) -> HotkeyBinding {
    HotkeyBinding {
        id: NOTES_BINDING_ID.to_string(),
        label: "Record notes".to_string(),
        gesture: GestureType::Hold,
        ..crate::stop_key::stop_binding(keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service() -> (NotesService, crossbeam_channel::Receiver<Job>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let (engine, _) = crossbeam_channel::unbounded();
        let notes = NotesService::new(dir.path().join("notes"), engine);
        let todo = lock(&notes.todo).take().unwrap();
        (notes, todo, dir)
    }

    fn begin(notes: &NotesService, samples: usize) {
        *lock(&notes.recording) =
            Some(Recording { id: "1".into(), cutter: Cutter::default(), samples, stopping: false });
        notes.active.store(true, Ordering::SeqCst);
    }

    #[test]
    fn audio_goes_to_the_recording_until_it_is_stopped() {
        let (notes, todo, _dir) = service();
        assert_eq!(notes.take(&[0.1; 160]), (false, None), "dictation's audio is left alone");
        begin(&notes, 0);
        assert_eq!(notes.take(&[0.1; SAMPLE_RATE]), (true, None));
        // A wake-up that is not a stop changes nothing.
        assert_eq!(notes.take(&[]), (true, None));
        assert!(notes.active());
        assert_eq!(notes.seconds(), Some(1));
        lock(&notes.recording).as_mut().unwrap().stopping = true;
        // What was still on its way when Stop was pressed is part of it.
        notes.take(&[0.1; SAMPLE_RATE]);
        assert_eq!(notes.take(&[]), (true, None));
        assert!(!notes.active());
        assert!(matches!(todo.try_recv(), Ok(Job::Part { audio, .. }) if audio.len() == 2 * SAMPLE_RATE));
        assert!(matches!(todo.try_recv(), Ok(Job::End { seconds: 2, .. })));
        assert_eq!(lock(&notes.working).get("1"), Some(&Work::Transcribing));
        assert_eq!(notes.take(&[0.1; 160]), (false, None));
    }

    /// A recording from the first sound to the to-do list, with a stand-in
    /// speech engine and a stand-in agent.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_recording_becomes_notes_and_its_audio_is_not_kept() {
        let (url, seen) = voxctrl_agent::testing::fake_voxagent(voxctrl_agent::testing::SIMPLE_REPLY).await;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("notes");
        let (engine, requests) = crossbeam_channel::unbounded::<InferenceRequest>();
        std::thread::spawn(move || {
            for (i, request) in requests.iter().enumerate() {
                // The second part fails: the note says so and goes on.
                let output = match i {
                    1 => InferenceOutput::failed(String::new(), None, &anyhow::anyhow!("no model"), false, 0),
                    _ => InferenceOutput {
                        text: format!("Part {}.", i + 1),
                        ..InferenceOutput::empty(String::new(), None, false, 0)
                    },
                };
                request.reply.unwrap().send(output).unwrap();
            }
        });
        let mut state = crate::tests::make_test_state();
        state.notes = Arc::new(NotesService::new(folder.clone(), engine));
        {
            let mut cfg = state.config.lock().await;
            cfg.data = AppConfig::default();
            cfg.data.agent.enabled = true;
            cfg.data.agent.on_server = false;
            cfg.data.agent.kind = voxctrl_agent::hosted::KIND.into();
            cfg.data.agent.url = url;
            cfg.data.agent.api_key = Some(voxctrl_agent::testing::KEY.into());
        }
        let state = Arc::new(state);
        // One left behind by a run that was killed.
        let cut_short = Note { started_at: 5, transcript: "Hello.".into(), ..Note::default() };
        state.notes.store.save(&cut_short).unwrap();
        spawn(state.clone());
        let left = state.notes.store.find("5").unwrap();
        assert!(left.complete && left.problem.unwrap().contains("closed"));

        state.notes.store.save(&Note { started_at: 1, ..Note::default() }).unwrap();
        begin(&state.notes, 0);
        assert!(!state.is_recording());
        state.begin_recording().await;
        state.set_recording(false);
        assert!(state.notes.active(), "a dictation key neither starts one nor ends the notes");
        let loud = |i: usize| 0.3 * (i as f32 * 0.2).sin();
        for second in 0..70 {
            let chunk: Vec<f32> = (0..SAMPLE_RATE).map(|i| loud(second * SAMPLE_RATE + i)).collect();
            state.notes.take(&chunk);
        }
        lock(&state.notes.recording).as_mut().unwrap().stopping = true;
        state.notes.take(&[]);
        let done = async {
            loop {
                let note = state.notes.store.find("1").unwrap();
                if note.notes.is_some() && view(&state).notes[1].work.is_none() {
                    return note;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let note = tokio::time::timeout(Duration::from_secs(20), done).await.unwrap();
        assert_eq!((note.transcript.as_str(), note.missed, note.seconds), ("Part 1. Part 3. Part 4.", 1, 70));
        assert_eq!(state.notes.waiting.load(Ordering::SeqCst), 0);
        assert_eq!(seen.notes.lock().unwrap().len(), 1);

        add_todos(&state, "1", &[0, 7]).await.unwrap();
        let note = add_todos(&state, "1", &[0]).await.unwrap();
        assert_eq!(note.added, vec![0]);
        assert_eq!(seen.tasks.lock().unwrap().len(), 1, "a to-do is added once");

        // Text only on the disk, one small file a note.
        let files: Vec<_> = std::fs::read_dir(&folder).unwrap().flatten().collect();
        assert_eq!(files.len(), 2);
        assert!(files.iter().all(|f| f.metadata().unwrap().len() < 1000));
    }

    #[test]
    fn a_recording_ends_by_itself_at_its_limits() {
        let (notes, todo, _dir) = service();
        begin(&notes, MAX_SAMPLES);
        assert!(notes.take(&[0.1; 160]).1.unwrap().contains("four-hour"));
        assert!(!notes.active());
        assert_eq!(todo.len(), 2);
        begin(&notes, 0);
        notes.waiting.store(MAX_WAITING, Ordering::SeqCst);
        assert!(notes.take(&[0.1; 160]).1.unwrap().contains("fast enough"));
        assert!(!notes.active());
    }

    #[test]
    fn dictation_is_said_to_be_paused_once_in_a_while() {
        let (notes, _todo, _dir) = service();
        assert!(notes.should_say_paused());
        assert!(!notes.should_say_paused());
    }
}
