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
//! This is the whole-recording path (`VoxLock.isolate` with a sample). It is
//! what the server needs: a dictation or a live pass arrives as one upload.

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
    let n = audio.len();
    if n <= PAD {
        return Ok(audio.to_vec());
    }
    // Reflect padding at both ends, as torch.stft(center=True).
    let mut x = Vec::with_capacity(n + 2 * PAD + NFFT);
    x.extend((1..=PAD).rev().map(|i| audio[i]));
    x.extend_from_slice(audio);
    x.extend((n - 1 - PAD..n - 1).rev().map(|i| audio[i]));
    let frames = 1 + (x.len() - NFFT) / HOP;
    x.resize((frames - 1) * HOP + NFFT, 0.0);

    let w2 = win2();
    let mut ola = vec![0.0f32; x.len()];
    let mut env = vec![0.0f32; x.len()];
    let mut done = 0;
    while done < frames {
        let k = FRAMES_PER_RUN.min(frames - done);
        let start = done * HOP;
        let wav = &x[start..start + (k - 1) * HOP + NFFT];
        let out = run_frames(wav, k)?;
        if out.len() != k * NFFT {
            bail!("the model returned {} values for {k} frames, expected {}", out.len(), k * NFFT);
        }
        for j in 0..k {
            let at = start + j * HOP;
            let frame = &out[j * NFFT..(j + 1) * NFFT];
            for i in 0..NFFT {
                ola[at + i] += frame[i];
                env[at + i] += w2[i];
            }
        }
        done += k;
    }
    Ok((PAD..PAD + n).map(|i| ola[i] / if env[i] > 1e-11 { env[i] } else { 1.0 } * GAIN).collect())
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
