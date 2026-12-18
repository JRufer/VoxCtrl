//! The signal plumbing around the model, ported from VoxLock's `core.py`
//! (Apache-2.0, <https://github.com/arbazsiddiqui/voxlock>).
//!
//! The chunk graph takes raw 16 kHz samples and returns one windowed 512-sample
//! frame per 128-sample hop; everything else happens here: the reflect padding
//! that `torch.stft(center=True)` would add, overlap-add of the frames with
//! squared-Hann normalisation, and the gain the network was trained to need.
//! Only the LSTM state crosses frames, and the caller carries it in its
//! closure, so running the frames in batches gives the same output as running
//! them one by one.
//!
//! [`isolate_with`] is the whole-recording path (`VoxLock.isolate` with a
//! sample); [`Stream`] gives the same result for a recording that arrives in
//! pieces, running each batch of frames as soon as its audio is in.

use anyhow::{bail, Result};

/// Sample rate the model works at.
pub const SAMPLE_RATE: u32 = 16_000;
/// STFT hop and frame length, and the centre padding on each side.
pub const HOP: usize = 128;
pub const NFFT: usize = 512;
pub const PAD: usize = NFFT / 2;
/// The enrollment graph takes exactly three seconds.
pub const SAMPLE_LEN: usize = 3 * SAMPLE_RATE as usize;
/// The network returns the target at about −2× (it was trained with a
/// scale-invariant loss); this restores the input level.
pub const GAIN: f32 = -0.5;
/// Frames handed to the chunk graph per run. VoxLock's file mode uses 100:
/// larger batches only cost memory.
pub const FRAMES_PER_RUN: usize = 100;

/// Squared periodic Hann window: the overlap-add normaliser.
fn win2() -> Vec<f32> {
    (0..NFFT)
        .map(|i| {
            let w = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / NFFT as f64).cos();
            (w * w) as f32
        })
        .collect()
}

/// The loudest `sec` seconds within the first `within` seconds, measured in
/// 10 ms frames. Shorter input is returned whole.
pub fn loudest(audio: &[f32], sec: f32, within: f32) -> &[f32] {
    let seg = &audio[..audio.len().min((within * SAMPLE_RATE as f32) as usize)];
    let n = seg.len() / 160;
    let w = (sec * SAMPLE_RATE as f32 / 160.0) as usize;
    if n <= w {
        return seg;
    }
    let energy: Vec<f64> = (0..n)
        .map(|i| seg[i * 160..(i + 1) * 160].iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>() / 160.0)
        .collect();
    // Sliding sum over `w` frames; the first maximum wins, as numpy's argmax.
    let mut sum: f64 = energy[..w].iter().sum();
    let (mut best, mut best_at) = (sum, 0);
    for start in 1..=(n - w) {
        sum += energy[start + w - 1] - energy[start - 1];
        if sum > best + 1e-12 {
            best = sum;
            best_at = start;
        }
    }
    let from = best_at * 160;
    &seg[from..(from + (sec * SAMPLE_RATE as f32) as usize).min(seg.len())]
}

/// A voice sample as the enrollment graph takes it: exactly three seconds.
/// A longer sample gives its loudest three seconds within the first thirty.
pub fn fit_sample(sample: &[f32]) -> Result<Vec<f32>> {
    if sample.len() < SAMPLE_LEN {
        bail!("the voice sample must be at least 3 s long, got {:.2} s", sample.len() as f32 / SAMPLE_RATE as f32);
    }
    if sample.len() == SAMPLE_LEN {
        return Ok(sample.to_vec());
    }
    let mut s = loudest(sample, 3.0, 30.0).to_vec();
    s.truncate(SAMPLE_LEN);
    Ok(s)
}

/// Run the whole recording through `run_frames` and overlap-add the result.
///
/// `run_frames(wav, k)` gets `(k - 1) * HOP + NFFT` samples and must return
/// `k * NFFT` values: `k` time-domain frames, in order. It is called with
/// consecutive, overlapping stretches of the padded recording and must carry
/// the model's recurrent state from one call to the next.
///
/// The result has the same length as `audio`. A recording too short to frame
/// (at most [`PAD`] samples) comes back unchanged.
pub fn isolate_with<F>(audio: &[f32], mut run_frames: F) -> Result<Vec<f32>>
where
    F: FnMut(&[f32], usize) -> Result<Vec<f32>>,
{
    let mut stream = Stream::default();
    stream.push(audio, &mut run_frames)?;
    stream.finish(&mut run_frames)
}

/// [`isolate_with`] for a recording that arrives in pieces: [`Stream::push`]
/// each piece as it comes and [`Stream::finish`] once it has ended.
///
/// The network is causal (only its recurrent state crosses frames), so every
/// frame that lies wholly inside the audio received so far can be run at
/// once. `push` runs them in the same batches of [`FRAMES_PER_RUN`], from the
/// same starting frames, as the whole-recording path; `finish` runs the rest
/// (under one batch plus the end padding). The result is identical to
/// [`isolate_with`] on the whole recording, and the work left once the
/// recording ends no longer grows with its length.
#[derive(Debug, Default)]
pub struct Stream {
    /// The recording as received.
    audio: Vec<f32>,
    /// The padded signal the frames are cut from: the start padding, then
    /// the recording, once more than [`PAD`] samples have arrived.
    x: Vec<f32>,
    /// Overlap-added output and window envelope, as long as `x` is.
    ola: Vec<f32>,
    env: Vec<f32>,
    /// Frames run so far.
    done: usize,
    win2: Vec<f32>,
}

impl Stream {
    /// Samples received so far.
    pub fn len(&self) -> usize {
        self.audio.len()
    }

    pub fn is_empty(&self) -> bool {
        self.audio.is_empty()
    }

    /// Add `audio` and run every full batch of frames it completes.
    pub fn push<F>(&mut self, audio: &[f32], run_frames: &mut F) -> Result<()>
    where
        F: FnMut(&[f32], usize) -> Result<Vec<f32>>,
    {
        self.audio.extend_from_slice(audio);
        if self.audio.len() <= PAD {
            return Ok(());
        }
        if self.x.is_empty() {
            // Reflect padding at the start, as torch.stft(center=True).
            self.x.extend((1..=PAD).rev().map(|i| self.audio[i]));
            self.x.extend_from_slice(&self.audio);
        } else {
            self.x.extend_from_slice(audio);
        }
        // Frames that lie wholly inside what has arrived, in full batches only,
        // so the batches are the ones the whole recording would get.
        let batch_len = (FRAMES_PER_RUN - 1) * HOP + NFFT;
        while self.done * HOP + batch_len <= self.x.len() {
            self.run(FRAMES_PER_RUN, run_frames)?;
        }
        Ok(())
    }

    /// The recording has ended: run the frames that are left and return the
    /// isolated recording, as long as everything pushed.
    pub fn finish<F>(mut self, run_frames: &mut F) -> Result<Vec<f32>>
    where
        F: FnMut(&[f32], usize) -> Result<Vec<f32>>,
    {
        let n = self.audio.len();
        if n <= PAD {
            return Ok(self.audio);
        }
        // Reflect padding at the end, then zeros to a whole number of hops.
        let tail: Vec<f32> = (n - 1 - PAD..n - 1).rev().map(|i| self.audio[i]).collect();
        self.x.extend(tail);
        let frames = 1 + (self.x.len() - NFFT) / HOP;
        self.x.resize((frames - 1) * HOP + NFFT, 0.0);
        while self.done < frames {
            let k = FRAMES_PER_RUN.min(frames - self.done);
            self.run(k, run_frames)?;
        }
        let (ola, env) = (&self.ola, &self.env);
        Ok((PAD..PAD + n).map(|i| ola[i] / if env[i] > 1e-11 { env[i] } else { 1.0 } * GAIN).collect())
    }

    fn run<F>(&mut self, k: usize, run_frames: &mut F) -> Result<()>
    where
        F: FnMut(&[f32], usize) -> Result<Vec<f32>>,
    {
        if self.win2.is_empty() {
            self.win2 = win2();
        }
        let start = self.done * HOP;
        let end = start + (k - 1) * HOP + NFFT;
        let out = run_frames(&self.x[start..end], k)?;
        if out.len() != k * NFFT {
            bail!("the model returned {} values for {k} frames, expected {}", out.len(), k * NFFT);
        }
        if self.ola.len() < end {
            self.ola.resize(end, 0.0);
            self.env.resize(end, 0.0);
        }
        for j in 0..k {
            let at = start + j * HOP;
            let frame = &out[j * NFFT..(j + 1) * NFFT];
            for ((o, e), (f, w)) in
                self.ola[at..at + NFFT].iter_mut().zip(&mut self.env[at..at + NFFT]).zip(frame.iter().zip(&self.win2))
            {
                *o += f;
                *e += w;
            }
        }
        self.done += k;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in for the network that returns its input frame windowed by
    /// Hann once: overlap-add with the squared-Hann normaliser then gives back
    /// the input exactly (times the gain), which pins the framing, padding and
    /// trimming without a model.
    fn identity_frames(wav: &[f32], k: usize) -> Result<Vec<f32>> {
        let w: Vec<f32> = (0..NFFT)
            .map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / NFFT as f64).cos()) as f32)
            .collect();
        let w2: Vec<f32> = w.iter().map(|v| v * v).collect();
        let mut out = Vec::with_capacity(k * NFFT);
        for j in 0..k {
            out.extend((0..NFFT).map(|i| wav[j * HOP + i] * w2[i]));
        }
        Ok(out)
    }

    fn tone(n: usize) -> Vec<f32> {
        (0..n).map(|i| (i as f32 * 0.05).sin() * 0.3 + (i as f32 * 0.0123).cos() * 0.1).collect()
    }

    #[test]
    fn framing_round_trips_through_an_identity_network() {
        for n in [PAD + 1, 511, 512, 513, 4_000, 16_000, 16_000 * 7 + 37] {
            let audio = tone(n);
            let out = isolate_with(&audio, identity_frames).unwrap();
            assert_eq!(out.len(), n, "length for {n}");
            for (i, (a, b)) in audio.iter().zip(&out).enumerate() {
                assert!((a * GAIN - b).abs() < 1e-4, "n={n} sample {i}: {a} vs {b}");
            }
        }
    }

    #[test]
    fn frames_are_handed_over_in_order_and_in_batches() {
        let audio = tone(16_000 * 3);
        let mut calls = Vec::new();
        isolate_with(&audio, |wav, k| {
            assert_eq!(wav.len(), (k - 1) * HOP + NFFT);
            calls.push(k);
            Ok(vec![0.0; k * NFFT])
        })
        .unwrap();
        let padded = audio.len() + 2 * PAD;
        assert_eq!(calls.iter().sum::<usize>(), 1 + (padded - NFFT) / HOP);
        assert!(calls[..calls.len() - 1].iter().all(|&k| k == FRAMES_PER_RUN));
    }

    /// A stand-in with memory, like the LSTM: each frame's output depends on
    /// everything before it, so a batch run out of order or twice shows.
    fn stateful() -> impl FnMut(&[f32], usize) -> Result<Vec<f32>> {
        let mut carry = 0.0f32;
        move |wav, k| {
            let mut out = Vec::with_capacity(k * NFFT);
            for j in 0..k {
                let frame = &wav[j * HOP..j * HOP + NFFT];
                carry = 0.9 * carry + frame.iter().sum::<f32>() / NFFT as f32;
                out.extend(frame.iter().map(|s| s * 0.5 + carry));
            }
            Ok(out)
        }
    }

    #[test]
    fn a_streamed_recording_gives_exactly_the_whole_recording_result() {
        for n in [0, PAD, PAD + 1, 513, 13_183, 13_184, 13_185, 16_000 * 3 + 77, 16_000 * 9] {
            let audio = tone(n);
            let whole = isolate_with(&audio, stateful()).unwrap();
            for piece in [1, 100, 160, 1_600, 4_096] {
                let mut run = stateful();
                let mut stream = Stream::default();
                for chunk in audio.chunks(piece) {
                    stream.push(chunk, &mut run).unwrap();
                }
                assert_eq!(stream.len(), n);
                assert_eq!(stream.finish(&mut run).unwrap(), whole, "n={n} in pieces of {piece}");
            }
        }
    }

    #[test]
    fn a_stream_runs_whole_batches_while_audio_arrives_and_little_at_the_end() {
        let audio = tone(16_000 * 10);
        let mut during = 0;
        let mut stream = Stream::default();
        let mut count = |_: &[f32], k: usize| {
            during += k;
            Ok(vec![0.0; k * NFFT])
        };
        for chunk in audio.chunks(1_600) {
            stream.push(chunk, &mut count).unwrap();
        }
        let mut after = 0;
        stream
            .finish(&mut |_: &[f32], k: usize| {
                after += k;
                Ok(vec![0.0; k * NFFT])
            })
            .unwrap();
        assert_eq!(during % FRAMES_PER_RUN, 0);
        assert_eq!(during + after, 1 + audio.len() / HOP);
        assert!(after <= FRAMES_PER_RUN + NFFT / HOP, "left for the end: {after} frames");
    }

    #[test]
    fn a_network_that_returns_the_wrong_size_is_an_error() {
        let err = isolate_with(&tone(4_000), |_, k| Ok(vec![0.0; k * NFFT - 1])).unwrap_err();
        assert!(err.to_string().contains("expected"));
    }

    #[test]
    fn a_recording_too_short_to_frame_comes_back_unchanged() {
        let audio = tone(PAD);
        assert_eq!(isolate_with(&audio, |_, _| unreachable!()).unwrap(), audio);
        assert!(isolate_with(&[], |_, _| unreachable!()).unwrap().is_empty());
    }

    #[test]
    fn the_sample_is_three_seconds_from_the_loudest_part() {
        assert!(fit_sample(&vec![0.1; SAMPLE_LEN - 1]).is_err());
        let exact = tone(SAMPLE_LEN);
        assert_eq!(fit_sample(&exact).unwrap(), exact);

        // Quiet, then four loud seconds from 5 s, then quiet.
        let mut long = vec![0.001f32; 16_000 * 12];
        for s in &mut long[16_000 * 5..16_000 * 9] {
            *s = 0.5;
        }
        let fitted = fit_sample(&long).unwrap();
        assert_eq!(fitted.len(), SAMPLE_LEN);
        assert!(fitted.iter().all(|&s| s == 0.5), "picked the loud stretch");
    }
}
