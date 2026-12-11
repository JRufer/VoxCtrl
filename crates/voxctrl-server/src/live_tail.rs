//! Live text that costs what is new, not what has been said.
//!
//! A client with live text on sends the recording *so far* again and again
//! while its user speaks (docs/server.md, "Live text and server load"), and
//! the model's work grows with the length of the clip. A 20 second dictation
//! sent every 0.6 seconds is about 30 clips averaging 10 seconds: fifteen
//! times the work of the dictation itself, and four people talking fill an
//! eight-core server with live text alone. No engine here can continue a
//! transcription where the last clip ended (Cohere Transcribe has no
//! streaming mode), so the saving is made around the model:
//!
//! - The text of the part of the recording already heard is kept, per
//!   client, up to a **cut**: a pause between words.
//! - A later clip that starts with the same audio up to the cut is only
//!   transcribed from the cut on (its **tail**), and the kept text is put in
//!   front of the answer.
//! - When the tail has grown past the window, the cut moves forward to a
//!   newer pause: the stretch between the old cut and the new one is
//!   transcribed once more on its own and its text joins the kept text.
//!
//! So a live clip costs at most about a window of audio however long the
//! recording is. The price is that the model hears the two sides of a cut
//! separately: measured with Cohere Nano on a 30 second clip, the joined
//! text differed from the whole clip's by one word in 64 and a comma. That
//! is live text only. The dictation sent when the user stops is always
//! transcribed whole, and replaces the live text on the client.
//!
//! Nothing is kept on disk, and nothing longer than [`IDLE`]: an entry holds
//! the words of a recording in progress, in memory, for its client's next
//! clip.

// A plan's parts are a list of ranges that often holds one.
#![allow(clippy::single_range_in_vec_init)]

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const RATE: usize = crate::audio::TARGET_RATE as usize;
/// An entry not used for this long belongs to a recording that has ended.
const IDLE: Duration = Duration::from_secs(60);
/// The newest audio is never cut off from what follows it: the model needs
/// the start of the next words to hear the last ones.
const KEEP_AFTER_CUT: usize = 2 * RATE;
/// A pause is looked for in windows of this length, in steps of [`FRAME`].
const PAUSE: usize = RATE / 5;
const FRAME: usize = RATE / 50;
/// A window counts as a pause when it is this much quieter than the stretch
/// it is in, or below [`SILENCE`] outright.
const PAUSE_RATIO: f32 = 0.25;
const SILENCE: f32 = 0.003;
/// A client whose clips do not start with the audio of its last clip (it
/// trims or rescales the recording) gets whole-clip transcriptions for this
/// long, rather than a cut it will never reuse.
const UNSTABLE: Duration = Duration::from_secs(120);
/// More clients than this at once is not live text: forget the idle ones
/// first, then stop keeping new ones.
const MAX_ENTRIES: usize = 20_000;

struct Entry {
    /// Samples of the recording whose text is kept.
    cut: usize,
    /// Of the samples before the cut, to know the next clip continues them.
    fingerprint: u64,
    text: String,
    used: Instant,
    /// Until when clips from this client are transcribed whole.
    unstable_until: Option<Instant>,
}

/// What to transcribe for one live clip.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// Text already known for the clip up to `parts[0].start`.
    kept: String,
    /// The stretches of the clip to transcribe, in order: the tail, or the
    /// stretch up to a new cut and then the tail.
    pub parts: Vec<Range<usize>>,
    /// The new cut, when `parts` has two stretches.
    new_cut: Option<usize>,
}

impl Plan {
    fn whole(len: usize) -> Self {
        Self { kept: String::new(), parts: vec![0..len], new_cut: None }
    }

    /// Samples the model is asked to hear.
    pub fn samples(&self) -> usize {
        self.parts.iter().map(|p| p.len()).sum()
    }

    /// The whole clip's text when no cut is to be remembered: the kept text
    /// and then `texts`, whatever stretches they are of.
    pub fn joined(&self, texts: &[String]) -> String {
        texts.iter().fold(self.kept.trim().to_owned(), |all, t| join(&all, t))
    }
}

pub struct LiveTails {
    /// The longest tail before the cut moves, in samples. 0: off.
    window: usize,
    entries: Mutex<HashMap<String, Entry>>,
}

impl LiveTails {
    /// `window_secs`: `[capacity] live_tail_secs`. 0 turns this off: every
    /// clip is transcribed whole.
    pub fn new(window_secs: u64) -> Self {
        Self { window: window_secs as usize * RATE, entries: Mutex::new(HashMap::new()) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Decide what of `samples`, a live clip from `client`, to transcribe.
    pub fn plan(&self, client: &str, samples: &[f32]) -> Plan {
        let len = samples.len();
        if self.window == 0 {
            return Plan::whole(len);
        }
        let now = Instant::now();
        let mut entries = self.lock();
        let (mut cut, mut kept) = (0, String::new());
        if let Some(entry) = entries.get_mut(client) {
            if entry.unstable_until.is_some_and(|t| now < t) {
                return Plan::whole(len);
            }
            if entry.cut > 0 && entry.cut <= len && fingerprint(&samples[..entry.cut]) == entry.fingerprint {
                (cut, kept) = (entry.cut, entry.text.clone());
                entry.used = now;
            } else if entry.cut > 0 && entry.cut <= len && now.duration_since(entry.used) < Duration::from_secs(10) {
                // Long enough to hold the kept part, moments after it, and
                // yet different audio: this client's clips do not repeat.
                entry.cut = 0;
                entry.text.clear();
                entry.unstable_until = Some(now + UNSTABLE);
                return Plan::whole(len);
            } else {
                // Another recording has begun.
                entries.remove(client);
            }
        }
        drop(entries);

        let tail = len - cut;
        if tail <= self.window {
            return Plan { kept, parts: vec![cut..len], new_cut: None };
        }
        // Look for a pause that leaves at least half a window before it (a
        // cut is worth its second transcription) and the newest audio after.
        let from = cut + self.window / 2;
        let to = len.saturating_sub(KEEP_AFTER_CUT);
        // Past two windows the cut moves at the quietest point there is: a
        // speaker who never pauses must not bring back the growing clip.
        let must = tail > self.window * 2;
        match find_pause(samples, from..to, must) {
            Some(new_cut) => Plan { kept, parts: vec![cut..new_cut, new_cut..len], new_cut: Some(new_cut) },
            None => Plan { kept, parts: vec![cut..len], new_cut: None },
        }
    }

    /// The whole clip's text from the texts of `plan.parts`, remembering a
    /// new cut for the client's next clip.
    pub fn finish(&self, client: &str, samples: &[f32], plan: &Plan, texts: &[String]) -> String {
        let part = |i: usize| texts.get(i).map(String::as_str).unwrap_or("");
        let Some(new_cut) = plan.new_cut.filter(|_| self.window > 0) else {
            return join(&plan.kept, part(0));
        };
        let kept = join(&plan.kept, part(0));
        let whole = join(&kept, part(1));
        let now = Instant::now();
        let mut entries = self.lock();
        if entries.len() >= MAX_ENTRIES {
            entries.retain(|_, e| now.duration_since(e.used) < IDLE);
        }
        if entries.len() < MAX_ENTRIES || entries.contains_key(client) {
            entries.insert(
                client.to_owned(),
                Entry {
                    cut: new_cut,
                    fingerprint: fingerprint(&samples[..new_cut]),
                    text: kept,
                    used: now,
                    unstable_until: None,
                },
            );
        }
        whole
    }

    /// The client's recording is over (its dictation arrived): forget its
    /// words. Entries nobody ends this way go when [`IDLE`].
    pub fn forget(&self, client: &str) {
        if self.window == 0 {
            return;
        }
        let now = Instant::now();
        let mut entries = self.lock();
        // A client marked as not repeating its audio stays marked.
        if entries.get(client).is_some_and(|e| e.unstable_until.is_none()) {
            entries.remove(client);
        }
        if entries.len() > 64 {
            entries.retain(|_, e| now.duration_since(e.used) < IDLE || e.unstable_until.is_some_and(|t| now < t));
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.lock().len()
    }
}

/// Two stretches of text as one, with a single space between.
///
/// A model ends every clip with a full stop and starts it with a capital,
/// wherever the clip was cut, so neither says a sentence ended at the join.
/// The stop is dropped and the capital lowered: a live text that misses a
/// sentence break reads better than one with a break in mid-sentence, and
/// the dictation's own text replaces it either way. A question or
/// exclamation mark is the model's own choice and stays, as do "I" and
/// words with capitals further in ("NASA", "McKay").
fn join(a: &str, b: &str) -> String {
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() || b.is_empty() {
        return format!("{a}{b}");
    }
    if a.ends_with(['?', '!', '\u{3002}']) || a.ends_with("..") || a.ends_with('\u{2026}') {
        return format!("{a} {b}");
    }
    let a = a.strip_suffix('.').unwrap_or(a);
    format!("{a} {}", lowered(b))
}

/// `text` with its first letter in lower case, unless its first word is one
/// that keeps its capital anywhere in a sentence.
fn lowered(text: &str) -> String {
    let word = text.split_whitespace().next().unwrap_or("");
    let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
    let keeps = word == "I" || word.starts_with("I'") || letters.iter().skip(1).any(|c| c.is_uppercase());
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if !keeps => first.to_lowercase().chain(chars).collect(),
        _ => text.to_owned(),
    }
}

/// FNV-1a over the samples' bits: enough to tell "the same audio again"
/// from anything else, in a few milliseconds for a five-minute recording.
fn fingerprint(samples: &[f32]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for s in samples {
        h = (h ^ u64::from(s.to_bits())).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h ^ samples.len() as u64
}

/// Where to cut within `range`: the middle of the latest pause in it (the
/// quietest [`PAUSE`] of the last quiet stretch), so the kept text reaches
/// as far as it can. With no pause there: the quietest point when `must`,
/// otherwise `None`. Also `None` when `range` is too short to hold one.
fn find_pause(samples: &[f32], range: Range<usize>, must: bool) -> Option<usize> {
    let range = range.start..range.end.min(samples.len());
    if range.end < range.start + PAUSE {
        return None;
    }
    let energy: Vec<f32> =
        samples[range.clone()].chunks_exact(FRAME).map(|f| f.iter().map(|s| s * s).sum::<f32>()).collect();
    let per_window = PAUSE / FRAME;
    if energy.len() < per_window {
        return None;
    }
    // A window is a pause when its level is under `limit`.
    let around = (energy.iter().sum::<f32>() / (energy.len() * FRAME) as f32).sqrt();
    let limit = SILENCE.max(around * PAUSE_RATIO);
    let limit = limit * limit * PAUSE as f32;

    let mut sum: f32 = energy[..per_window].iter().sum();
    let mut quietest = (sum, 0);
    // The quietest window of the stretch of pause being walked through, and
    // of the last one walked out of.
    let mut run: Option<(f32, usize)> = None;
    let mut last_pause = None;
    for at in 0..=energy.len() - per_window {
        if at > 0 {
            sum += energy[at + per_window - 1] - energy[at - 1];
        }
        if sum < quietest.0 {
            quietest = (sum, at);
        }
        if sum <= limit {
            run = Some(match run {
                Some(best) if best.0 <= sum => best,
                _ => (sum, at),
            });
        } else if let Some(best) = run.take() {
            last_pause = Some(best);
        }
    }
    let chosen = run.or(last_pause).or(must.then_some(quietest))?;
    Some(range.start + chosen.1 * FRAME + PAUSE / 2)
}

/// `secs` of a steady tone standing in for speech, silent for 0.3 s before
/// each second in `pauses`.
#[cfg(test)]
pub fn test_speech(secs: f32, pauses: &[f32]) -> Vec<f32> {
    let n = (secs * RATE as f32) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            if pauses.iter().any(|p| t >= p - 0.3 && t < *p) {
                0.0
            } else {
                0.2 * (i as f32 * 0.05).sin() + 0.01 * ((i * 7919) % 13) as f32 / 13.0
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::test_speech as speech;
    use super::*;

    fn texts(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_short_clip_is_transcribed_whole() {
        let tails = LiveTails::new(10);
        let clip = speech(6.0, &[3.0]);
        let plan = tails.plan("a", &clip);
        assert_eq!(plan.parts, vec![0..clip.len()]);
        assert_eq!(tails.finish("a", &clip, &plan, &texts(&["hello there"])), "hello there");
        assert_eq!(tails.len(), 0, "nothing is kept until a cut is made");
    }

    #[test]
    fn a_long_recording_is_cut_at_a_pause_and_only_its_tail_is_heard_again() {
        let tails = LiveTails::new(10);
        let recording = speech(30.0, &[4.0, 7.0, 13.0, 19.0, 26.0]);
        let at = |secs: f32| &recording[..(secs * RATE as f32) as usize];

        // 12 s: past the window. The pause before 7 s is the only one that
        // leaves half a window before it and two seconds after.
        let clip = at(12.0);
        let plan = tails.plan("a", clip);
        assert_eq!(plan.parts.len(), 2, "{plan:?}");
        let cut = plan.parts[0].end;
        assert!((6.7 * RATE as f32..7.0 * RATE as f32).contains(&(cut as f32)), "cut at {cut}");
        assert_eq!(plan.parts, vec![0..cut, cut..clip.len()]);
        assert_eq!(tails.finish("a", clip, &plan, &texts(&["One two.", "Three."])), "One two three.");

        // 13 s of the same recording: only what follows the cut.
        let clip = at(13.0);
        let plan = tails.plan("a", clip);
        assert_eq!(plan.parts, vec![cut..clip.len()]);
        assert!(plan.samples() < 7 * RATE);
        assert_eq!(tails.finish("a", clip, &plan, &texts(&["Three four."])), "One two three four.");

        // 24 s: the tail is past the window again, so the cut moves on and
        // the kept text grows by the stretch between the cuts.
        let clip = at(24.0);
        let plan = tails.plan("a", clip);
        assert_eq!(plan.parts.len(), 2, "{plan:?}");
        assert_eq!(plan.parts[0].start, cut);
        let cut2 = plan.parts[0].end;
        assert!(cut2 > cut + 5 * RATE && cut2 < clip.len() - 2 * RATE);
        assert_eq!(
            tails.finish("a", clip, &plan, &texts(&["Three four five.", "Six."])),
            "One two three four five six."
        );
        let plan = tails.plan("a", at(25.0));
        assert_eq!(plan.parts, vec![cut2..25 * RATE]);
    }

    #[test]
    fn another_recording_from_the_same_client_starts_again() {
        let tails = LiveTails::new(10);
        let first = speech(12.0, &[7.0]);
        let plan = tails.plan("a", &first);
        tails.finish("a", &first, &plan, &texts(&["one", "two"]));
        assert_eq!(tails.len(), 1);

        // A new recording: shorter than the cut, so plainly not the old one.
        let second: Vec<f32> = speech(3.0, &[]).iter().map(|s| s * 0.5).collect();
        let plan = tails.plan("a", &second);
        assert_eq!(plan, Plan::whole(second.len()));
        assert_eq!(tails.len(), 0);

        // And the dictation that ends a recording forgets it.
        let plan = tails.plan("a", &first);
        tails.finish("a", &first, &plan, &texts(&["one", "two"]));
        tails.forget("a");
        assert_eq!(tails.len(), 0);
    }

    #[test]
    fn a_client_that_does_not_repeat_its_audio_is_transcribed_whole() {
        let tails = LiveTails::new(10);
        let first = speech(12.0, &[7.0]);
        let plan = tails.plan("a", &first);
        tails.finish("a", &first, &plan, &texts(&["one", "two"]));

        // The same recording a second later, but rescaled: no cut is reused,
        // and no new one is made for it.
        let louder: Vec<f32> = speech(13.0, &[7.0]).iter().map(|s| s * 1.1).collect();
        assert_eq!(tails.plan("a", &louder), Plan::whole(louder.len()));
        let longer: Vec<f32> = speech(25.0, &[7.0, 14.0]).iter().map(|s| s * 1.2).collect();
        assert_eq!(tails.plan("a", &longer), Plan::whole(longer.len()));
        // Other clients are not affected.
        assert_eq!(tails.plan("b", &first).parts.len(), 2);
    }

    #[test]
    fn without_a_pause_the_tail_grows_to_two_windows_and_no_further() {
        let tails = LiveTails::new(10);
        let droning = speech(30.0, &[]);
        let plan = tails.plan("a", &droning[..15 * RATE]);
        assert_eq!(plan.parts.len(), 1, "no pause, and not yet two windows");
        let plan = tails.plan("a", &droning[..21 * RATE]);
        assert_eq!(plan.parts.len(), 2, "cut at the quietest point there is");
    }

    #[test]
    fn off_means_every_clip_whole() {
        let tails = LiveTails::new(0);
        let clip = speech(25.0, &[7.0, 14.0]);
        let plan = tails.plan("a", &clip);
        assert_eq!(plan, Plan::whole(clip.len()));
        assert_eq!(tails.finish("a", &clip, &plan, &texts(&["all of it"])), "all of it");
        assert_eq!(tails.len(), 0);
    }

    #[test]
    fn texts_are_joined_with_one_space() {
        assert_eq!(join("one ", " two"), "one two");
        assert_eq!(join("", "two"), "two");
        assert_eq!(join("one", "  "), "one");
        // No sentence break is made up where the recording was cut.
        assert_eq!(join("My recording so that.", "It can be used."), "My recording so that it can be used.");
        assert_eq!(join("Is that so?", "It is."), "Is that so? It is.");
        assert_eq!(join("Then.", "I'm sure NASA knows."), "Then I'm sure NASA knows.");
        assert_eq!(join("We asked.", "NASA knows."), "We asked NASA knows.");
        assert_eq!(join("Wait...", "No."), "Wait... No.");
    }
}
