//! Where to cut a long recording into parts, so each can be transcribed and
//! its audio dropped while the recording goes on (docs/recording-notes.md).

/// Samples per second of everything VoxCtrl transcribes.
pub const SAMPLE_RATE: usize = 16_000;
/// Long enough for the speech model to have context.
pub const MIN_SAMPLES: usize = SAMPLE_RATE * 12;
/// Speech models are trained on clips up to about half a minute.
pub const MAX_SAMPLES: usize = SAMPLE_RATE * 28;
/// A pause this long ends a part.
pub const PAUSE_SAMPLES: usize = SAMPLE_RATE * 4 / 10;

const LOOKBACK_SAMPLES: usize = SAMPLE_RATE * 10;
const GAP_SAMPLES: usize = SAMPLE_RATE / 10;
const FRAME: usize = SAMPLE_RATE / 50;
const SPEECH_FLOOR_DBFS: f32 = -55.0;

/// Cuts a recording into parts as it is made. The same rules as VoxCtrl
/// Keys' `NoteCutter`.
///
/// A part is at least [`MIN_SAMPLES`] long and ends in the first pause after
/// that. Somebody who talks without one is cut at [`MAX_SAMPLES`] at the
/// latest, at the quietest moment of the last ten seconds, which is most
/// often between two words.
#[derive(Default)]
pub struct Cutter {
    /// The current part's audio so far.
    audio: Vec<f32>,
    /// Loudness of each whole [`FRAME`] of `audio`, in dBFS.
    frames: Vec<f32>,
}

impl Cutter {
    /// Take the recorder's next `chunk`; answers a finished part, if it ended one.
    pub fn push(&mut self, chunk: &[f32]) -> Option<Vec<f32>> {
        self.audio.extend_from_slice(chunk);
        while (self.frames.len() + 1) * FRAME <= self.audio.len() {
            let at = self.frames.len() * FRAME;
            self.frames.push(dbfs(&self.audio[at..at + FRAME]));
        }
        if self.frames.len() * FRAME < MIN_SAMPLES {
            return None;
        }
        let pause = PAUSE_SAMPLES / FRAME;
        let quiet = self.quiet_below();
        let end = self.frames.len();
        if self.frames[end - pause..].iter().all(|&f| f <= quiet) {
            return Some(self.cut(end - pause / 2));
        }
        if end * FRAME < MAX_SAMPLES {
            return None;
        }
        let window = GAP_SAMPLES / FRAME;
        let first = end - LOOKBACK_SAMPLES / FRAME;
        let sum = |at: usize| self.frames[at..at + window].iter().sum::<f32>();
        let quietest = (first..=end - window).min_by(|&a, &b| sum(a).total_cmp(&sum(b))).unwrap_or(first);
        Some(self.cut(quietest + window / 2))
    }

    /// The recording has ended: what is left of it.
    pub fn finish(&mut self) -> Vec<f32> {
        self.frames.clear();
        std::mem::take(&mut self.audio)
    }

    fn cut(&mut self, frame: usize) -> Vec<f32> {
        self.frames.drain(..frame);
        let rest = self.audio.split_off(frame * FRAME);
        std::mem::replace(&mut self.audio, rest)
    }

    /// A little above the room, and well below the voice.
    fn quiet_below(&self) -> f32 {
        let mut sorted = self.frames.clone();
        sorted.sort_by(f32::total_cmp);
        let room = sorted[sorted.len() / 10];
        let voice = sorted[sorted.len() * 9 / 10];
        (room + 6.0).min(voice - 15.0).max(SPEECH_FLOOR_DBFS)
    }
}

fn dbfs(samples: &[f32]) -> f32 {
    let energy: f32 = samples.iter().map(|s| s * s).sum();
    10.0 * (energy / samples.len() as f32 + 1e-12).log10()
}

/// How loud the loudest second of `audio` is (RMS). A part in which one
/// person across the table says a few words is quiet as a whole, so the
/// noise gate is held against this rather than against all of it.
pub fn loudest_second(audio: &[f32]) -> f32 {
    audio
        .chunks(SAMPLE_RATE)
        .map(|s| (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt())
        .fold(0.0, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `secs` of a tone at `level`, standing in for speech.
    fn tone(secs: f32, level: f32) -> Vec<f32> {
        (0..(secs * SAMPLE_RATE as f32) as usize).map(|i| level * (i as f32 * 0.2).sin()).collect()
    }

    fn parts(audio: &[f32]) -> (Vec<Vec<f32>>, Vec<f32>) {
        let mut cutter = Cutter::default();
        // An odd chunk size, as sound cards give them.
        let parts = audio.chunks(777).filter_map(|c| cutter.push(c)).collect();
        (parts, cutter.finish())
    }

    #[test]
    fn a_part_ends_in_the_first_pause_after_twelve_seconds() {
        let mut audio = tone(5.0, 0.3);
        audio.extend(tone(1.0, 0.0));
        audio.extend(tone(9.0, 0.3));
        audio.extend(tone(1.0, 0.0));
        audio.extend(tone(3.0, 0.3));
        let (parts, rest) = parts(&audio);
        assert_eq!(parts.len(), 1);
        let end = parts[0].len() as f32 / SAMPLE_RATE as f32;
        assert!((15.0..16.0).contains(&end), "cut at {end}");
        assert_eq!(parts[0].len() + rest.len(), audio.len());
    }

    #[test]
    fn talking_without_a_pause_is_cut_at_the_quietest_moment() {
        let mut audio = tone(24.0, 0.3);
        audio.extend(tone(0.1, 0.05));
        audio.extend(tone(10.0, 0.3));
        let (parts, rest) = parts(&audio);
        let end = parts[0].len() as f32 / SAMPLE_RATE as f32;
        assert!((23.9..24.2).contains(&end), "cut at {end}");
        assert_eq!(parts.iter().map(Vec::len).sum::<usize>() + rest.len(), audio.len());
    }

    #[test]
    fn nothing_is_lost_or_repeated() {
        let audio: Vec<f32> = (0..SAMPLE_RATE * 100).map(|i| ((i * 7919) % 1000) as f32 / 2000.0).collect();
        let (parts, rest) = parts(&audio);
        assert!(parts.iter().all(|p| p.len() <= MAX_SAMPLES + 777));
        let mut whole: Vec<f32> = parts.concat();
        whole.extend(rest);
        assert!(whole == audio);
    }

    #[test]
    fn a_few_quiet_words_in_a_long_silence_still_count_as_loud() {
        let mut audio = tone(20.0, 0.0);
        audio.extend(tone(1.0, 0.02));
        assert!(loudest_second(&audio) > 0.01);
        assert_eq!(loudest_second(&[]), 0.0);
    }
}
