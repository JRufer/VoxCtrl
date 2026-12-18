//! Hands-free mode's audio side, shared by VoxCtrl and VoxCtrl Keys.
//!
//! While a tap or toggle recording keeps running, saying "send" on its own
//! after a finished thought delivers what was said so far. [`Segmenter`]
//! watches the recording's loudness and finds gate 1 of
//! docs/voice-commands.md "Hands-free mode": a short island of speech with a
//! pause before it. The app transcribes just that island on the device and
//! tells the segmenter whether it was the end phrase
//! ([`Segmenter::island_heard`]); `voxctrl-commands` decides that. When the
//! pause after the island has lasted long enough too, the segmenter says
//! where the part ends ([`Event::Cut`]), and the app transcribes the part
//! where dictation already goes. [`InOrder`] hands the parts' transcripts back
//! in the order they were said.
//!
//! In a conversation with the agent two more things happen here. A pause can
//! end the turn without "send" ([`Segmenter::set_pause_end`],
//! [`Event::Paused`]). And while the agent's reply plays through an echo
//! canceller, the person can still be heard: speaking over the reply for a
//! moment asks the app to stop it ([`Segmenter::hear_over_reply`],
//! [`Event::Interrupt`]). Without an echo canceller the reply is muted
//! ([`Segmenter::mute`]), because the microphone would hear the speakers.
//!
//! No threads, clocks or models: time is counted in samples (16 kHz mono), so
//! a test feeds synthetic audio and gets the same answer every run. No
//! dependencies, so the crate builds for the phone too.

use std::collections::BTreeMap;
use std::ops::Range;

/// Audio arrives at 16 kHz mono on both apps.
pub const SAMPLE_RATE: usize = 16_000;

/// Loudness under this is never speech, however quiet the room.
const MIN_SPEECH_RMS: f32 = 0.004;
/// A frame is speech when it is this many times louder than the noise floor
/// (about 10 dB)...
const SPEECH_RATIO: f32 = 3.2;
/// ...and stays speech, once started, while over this many times the floor.
const KEEP_SPEECH_RATIO: f32 = 2.2;
/// Over an echo-cancelled reply, speech must start this much louder (about
/// 14 dB): what the canceller leaves of the reply must not sound like the
/// person.
const OVER_REPLY_SPEECH_RATIO: f32 = 5.0;

/// The tunable values. They change only here, so both apps behave the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    /// An island is at least this long...
    pub min_island_ms: u32,
    /// ...and at most this long ("send" is about 0.3 to 0.6 s).
    pub max_island_ms: u32,
    /// Quiet needed before the island.
    pub quiet_before_ms: u32,
    /// Quiet needed after the island before the part is cut. Speech sooner
    /// than this means "send" was part of a sentence.
    pub quiet_after_ms: u32,
    /// Quiet shorter than this inside speech doesn't end it (the closure in
    /// "send" before its "d").
    pub join_gap_ms: u32,
    /// Speech, besides the island, the part must hold: something to send.
    pub min_part_speech_ms: u32,
    /// Audio added around the island when it is transcribed.
    pub island_pad_ms: u32,
    /// No speech for this long ends the recording.
    pub idle_stop_ms: u32,
    /// Loudness is measured over frames this long.
    pub frame_ms: u32,
    /// Speech over an echo-cancelled reply this long asks for the reply to
    /// stop ([`Event::Interrupt`]). Long enough that a cough or a click
    /// doesn't.
    pub barge_in_ms: u32,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            min_island_ms: 200,
            max_island_ms: 1_000,
            quiet_before_ms: 350,
            quiet_after_ms: 700,
            join_gap_ms: 200,
            min_part_speech_ms: 300,
            island_pad_ms: 150,
            idle_stop_ms: 180_000,
            frame_ms: 20,
            barge_in_ms: 400,
        }
    }
}

impl Config {
    /// The default with a different idle stop, in seconds (Settings).
    pub fn with_idle_secs(secs: u32) -> Self {
        Config { idle_stop_ms: secs.saturating_mul(1_000), ..Config::default() }
    }

    fn samples(ms: u32) -> usize {
        ms as usize * SAMPLE_RATE / 1_000
    }
}

/// What the app must do after a chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Gate 1 passed. Transcribe `island` on the device and call
    /// [`Segmenter::island_heard`] with `id`. `part` is everything since the
    /// last cut, island included. Ranges are samples since the recording
    /// started.
    Candidate { id: u64, island: Range<usize>, part: Range<usize> },
    /// Speech resumed inside the quiet window after candidate `id`: it was
    /// mid-sentence. Take down any "sending" hint.
    Withdrawn { id: u64 },
    /// Candidate `id` was the end phrase and the quiet after it lasted: send
    /// `part` as one dictation. The next part starts at `part.end`.
    Cut { id: u64, part: Range<usize> },
    /// No speech for [`Config::idle_stop_ms`]: end the recording.
    Idle,
    /// A pause as long as [`Segmenter::set_pause_end`] asks for ended the
    /// turn: send `part` as one dictation, delivered whatever it ends with (a
    /// "send" at its end is still taken off). The next part starts at
    /// `part.end`.
    Paused { part: Range<usize> },
    /// The person has been speaking over an echo-cancelled reply
    /// ([`Segmenter::hear_over_reply`]): stop the reply. Once per reply.
    Interrupt,
}

#[derive(Debug, Clone, Copy)]
struct Run {
    start: usize,
    /// End of its last speech frame.
    end: usize,
    speech_frames: usize,
}

#[derive(Debug, Clone)]
struct Pending {
    id: u64,
    island: Range<usize>,
    /// End of the island's last speech frame: the quiet window counts from here.
    spoken_end: usize,
    heard: Option<bool>,
    /// Speech frames since the window passed, while the island's transcription
    /// is still out: they belong to the next part.
    speech_after: usize,
    /// The quiet after the island has lasted `quiet_after_ms`.
    settled: bool,
}

/// Finds where a hands-free recording's parts end. One per recording.
#[derive(Debug)]
pub struct Segmenter {
    cfg: Config,
    frame: usize,
    /// Samples not yet making up a whole frame.
    partial: Vec<f32>,
    /// Samples in whole frames so far.
    pos: usize,
    floor: Option<f32>,
    speaking: bool,
    run: Option<Run>,
    /// End of the last run before the current one, in this part.
    last_run_end: Option<usize>,
    part_start: usize,
    part_speech_frames: usize,
    pending: Option<Pending>,
    next_id: u64,
    muted: bool,
    last_speech: usize,
    idle_sent: bool,
    /// Quiet that ends a turn, in samples; 0 when only "send" does.
    pause_end: usize,
    /// A reply is playing through an echo canceller.
    over_reply: bool,
    /// [`Event::Interrupt`] was sent for this reply.
    interrupted: bool,
}

impl Segmenter {
    pub fn new(cfg: Config) -> Self {
        let frame = Config::samples(cfg.frame_ms.max(5));
        Segmenter {
            cfg,
            frame,
            partial: Vec::with_capacity(frame),
            pos: 0,
            floor: None,
            speaking: false,
            run: None,
            last_run_end: None,
            part_start: 0,
            part_speech_frames: 0,
            pending: None,
            next_id: 1,
            muted: false,
            last_speech: 0,
            idle_sent: false,
            pause_end: 0,
            over_reply: false,
            interrupted: false,
        }
    }

    /// Feed float samples (desktop). Returns what the app must do now.
    pub fn push_f32(&mut self, chunk: &[f32]) -> Vec<Event> {
        let mut events = Vec::new();
        for &s in chunk {
            self.partial.push(s);
            if self.partial.len() == self.frame {
                let rms = rms(&self.partial);
                self.partial.clear();
                self.frame_done(rms, &mut events);
            }
        }
        events
    }

    /// Feed 16-bit samples (Keys' `Recorder` format).
    pub fn push_i16(&mut self, chunk: &[i16]) -> Vec<Event> {
        let floats: Vec<f32> = chunk.iter().map(|&s| f32::from(s) / 32_768.0).collect();
        self.push_f32(&floats)
    }

    /// The device transcription of candidate `id`'s island was (`true`) or
    /// wasn't the end phrase. Returns [`Event::Cut`] when the quiet window has
    /// already passed.
    pub fn island_heard(&mut self, id: u64, is_end_phrase: bool) -> Option<Event> {
        let pending = self.pending.as_mut().filter(|p| p.id == id)?;
        if !is_end_phrase {
            self.pending = None;
            return None;
        }
        pending.heard = Some(true);
        if pending.settled {
            return Some(self.cut());
        }
        None
    }

    /// Reply audio is playing: count everything as quiet and never find a
    /// candidate in it, so the app doesn't hear itself.
    pub fn mute(&mut self, on: bool) {
        self.muted = on;
        if on {
            self.speaking = false;
            self.run = None;
        }
    }

    /// A pause of `ms` after speech ends the turn ([`Event::Paused`]); 0
    /// turns it off, leaving only the end phrase. Used in a conversation with
    /// the agent, where a person who stops talking is waiting for an answer.
    pub fn set_pause_end(&mut self, ms: u32) {
        self.pause_end = Config::samples(ms);
    }

    /// A reply is playing (`on`) and the microphone's audio has had it taken
    /// out by an echo canceller: keep listening, and say when the person
    /// talks over it ([`Event::Interrupt`]). Call [`Segmenter::mute`] instead
    /// when there is no echo canceller.
    pub fn hear_over_reply(&mut self, on: bool) {
        if on && !self.over_reply {
            self.interrupted = false;
        }
        self.over_reply = on;
        if on {
            self.muted = false;
        }
    }

    /// Where the current part started.
    pub fn part_start(&self) -> usize {
        self.part_start
    }

    /// Samples pushed so far.
    pub fn position(&self) -> usize {
        self.pos + self.partial.len()
    }

    /// A candidate waiting on its island transcription or its quiet window.
    pub fn pending(&self) -> Option<u64> {
        self.pending.as_ref().map(|p| p.id)
    }

    /// The recording is stopping: the rest is the last part, delivered
    /// without an end phrase.
    pub fn finish(&mut self) -> Range<usize> {
        self.pending = None;
        self.part_start..self.position()
    }

    fn frame_done(&mut self, rms: f32, events: &mut Vec<Event>) {
        let start = self.pos;
        self.pos += self.frame;
        let speech = !self.muted && self.is_speech(rms);
        self.speaking = speech;

        if speech {
            self.last_speech = self.pos;
            self.idle_sent = false;
            self.part_speech_frames += 1;
            // Speech inside the quiet window: "send" was mid-sentence.
            if let Some(p) = self.pending.as_mut() {
                if p.settled {
                    p.speech_after += 1;
                } else {
                    events.push(Event::Withdrawn { id: p.id });
                    self.pending = None;
                }
            }
            let join = Config::samples(self.cfg.join_gap_ms);
            match self.run.as_mut() {
                Some(run) if start <= run.end + join => {
                    run.end = self.pos;
                    run.speech_frames += 1;
                }
                _ => {
                    if let Some(old) = self.run.take() {
                        self.last_run_end = Some(old.end);
                    }
                    self.run = Some(Run { start, end: self.pos, speech_frames: 1 });
                }
            }
            // Talking over the reply: long enough to be meant, not a cough.
            let barge_in = Config::samples(self.cfg.barge_in_ms);
            if self.over_reply
                && !self.interrupted
                && self.run.is_some_and(|run| run.speech_frames * self.frame >= barge_in)
            {
                self.interrupted = true;
                events.push(Event::Interrupt);
            }
        } else {
            if let Some(run) = self.run {
                if self.pos >= run.end + Config::samples(self.cfg.join_gap_ms) {
                    self.run = None;
                    self.run_ended(run, events);
                    self.last_run_end = Some(run.end);
                }
            }
            let quiet_after = Config::samples(self.cfg.quiet_after_ms);
            let window_over =
                self.pending.as_ref().is_some_and(|p| !p.settled && self.pos >= p.spoken_end + quiet_after);
            if window_over {
                let p = self.pending.as_mut().expect("checked");
                p.settled = true;
                if p.heard == Some(true) {
                    events.push(self.cut());
                }
            }
            if self.pause_ended() {
                // A "send" still being heard loses to the pause; the app takes
                // a "send" off the end of the part all the same.
                if let Some(old) = self.pending.take() {
                    events.push(Event::Withdrawn { id: old.id });
                }
                let at = (self.last_speech + Config::samples(self.cfg.island_pad_ms)).min(self.pos);
                events.push(Event::Paused { part: self.cut_at(at, 0) });
            }
        }

        if !self.idle_sent && self.pos >= self.last_speech + Config::samples(self.cfg.idle_stop_ms) {
            self.idle_sent = true;
            events.push(Event::Idle);
        }
    }

    /// Gate 1 on a stretch of speech that has just ended.
    fn run_ended(&mut self, run: Run, events: &mut Vec<Event>) {
        let len = run.end - run.start;
        let long_enough = len >= Config::samples(self.cfg.min_island_ms);
        let short_enough = len <= Config::samples(self.cfg.max_island_ms);
        let quiet_before = Config::samples(self.cfg.quiet_before_ms);
        let after_pause =
            self.last_run_end.filter(|&end| end > self.part_start).is_some_and(|end| run.start >= end + quiet_before);
        let speech_before = self.part_speech_frames.saturating_sub(run.speech_frames) * self.frame;
        let something_before = speech_before >= Config::samples(self.cfg.min_part_speech_ms);
        if !(long_enough && short_enough && after_pause && something_before) {
            return;
        }
        // A candidate whose window has passed is still waiting on its island
        // transcription: it decides first, and this one is let go.
        if self.pending.as_ref().is_some_and(|p| p.settled) {
            return;
        }
        if let Some(old) = self.pending.take() {
            events.push(Event::Withdrawn { id: old.id });
        }
        let pad = Config::samples(self.cfg.island_pad_ms);
        let island = run.start.saturating_sub(pad).max(self.part_start)..(run.end + pad).min(self.pos);
        let id = self.next_id;
        self.next_id += 1;
        self.pending = Some(Pending {
            id,
            island: island.clone(),
            spoken_end: run.end,
            heard: None,
            speech_after: 0,
            settled: false,
        });
        events.push(Event::Candidate { id, island, part: self.part_start..run.end });
    }

    fn cut(&mut self) -> Event {
        let p = self.pending.take().expect("a cut needs a candidate");
        let at = p.island.end.min(self.pos);
        Event::Cut { id: p.id, part: self.cut_at(at, p.speech_after) }
    }

    /// End the part at `at`; `speech_after` speech frames already belong to
    /// the next one.
    fn cut_at(&mut self, at: usize, speech_after: usize) -> Range<usize> {
        let part = self.part_start..at;
        self.part_start = at;
        self.part_speech_frames = speech_after;
        self.last_run_end = self.last_run_end.filter(|&end| end > at);
        part
    }

    /// The pause that ends a turn has lasted, after enough speech in this part.
    fn pause_ended(&self) -> bool {
        self.pause_end > 0
            && self.run.is_none()
            && self.last_speech > self.part_start
            && self.part_speech_frames * self.frame >= Config::samples(self.cfg.min_part_speech_ms)
            && self.pos >= self.last_speech + self.pause_end
    }

    fn is_speech(&mut self, rms: f32) -> bool {
        let floor = *self.floor.get_or_insert(rms.max(1e-5));
        let ratio = match (self.speaking, self.over_reply) {
            (true, _) => KEEP_SPEECH_RATIO,
            (false, true) => OVER_REPLY_SPEECH_RATIO,
            (false, false) => SPEECH_RATIO,
        };
        let speech = rms >= (floor * ratio).max(MIN_SPEECH_RMS);
        // The floor follows quiet quickly and rises slowly, much more slowly
        // through speech, so a fan or a car becomes the new quiet in a few
        // seconds but a long sentence doesn't.
        let rate = if rms < floor {
            0.2
        } else if speech {
            0.0005
        } else {
            0.02
        };
        self.floor = Some((floor + (rms - floor) * rate).max(1e-5));
        speech
    }
}

fn rms(frame: &[f32]) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt()
}

/// Parts can finish out of order (a server answers the short one first);
/// this hands their results back in the order the parts were said.
#[derive(Debug)]
pub struct InOrder<T> {
    next: u64,
    held: BTreeMap<u64, T>,
}

impl<T> Default for InOrder<T> {
    fn default() -> Self {
        InOrder { next: 0, held: BTreeMap::new() }
    }
}

impl<T> InOrder<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Part `index` (from 0) finished. Returns every result now ready, in order.
    /// A part that failed must still be put (as an error or empty result), or
    /// the ones after it wait for ever.
    pub fn put(&mut self, index: u64, value: T) -> Vec<T> {
        if index >= self.next {
            self.held.insert(index, value);
        }
        let mut ready = Vec::new();
        while let Some(v) = self.held.remove(&self.next) {
            ready.push(v);
            self.next += 1;
        }
        ready
    }

    /// Results held back waiting for an earlier part.
    pub fn waiting(&self) -> usize {
        self.held.len()
    }
}

#[cfg(test)]
mod tests;
