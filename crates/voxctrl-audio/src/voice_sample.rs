//! Recording the voice sample that voice isolation is enrolled with, and
//! judging whether it is good enough.
//!
//! Voice isolation (see `docs/voice-isolation.md`) learns the user's voice
//! from a short recording of them talking. The model itself needs only three
//! seconds, but it picks the clearest three from what it is given, so the app
//! asks for about twenty seconds of ordinary talking and checks that it holds
//! enough speech, at a usable level, without clipping. [`assess`] is that
//! check; it is pure so it can be tested without a microphone.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, StreamTrait};
use serde::Serialize;

use crate::{downmix_into, negotiate_config, resample_into, test_and_detect_active_device, TARGET_SAMPLE_RATE};

/// How long the app records for.
pub const RECORD_SECS: f32 = 20.0;
/// Least speech (not silence) a sample must hold, in seconds.
pub const MIN_SPEECH_SECS: f32 = 8.0;
/// Speech quieter than this (RMS of the voiced frames, dBFS) is too far from
/// the microphone to learn from.
pub const MIN_SPEECH_DBFS: f32 = -42.0;
/// More than this share of samples at full scale means the input is clipping.
pub const MAX_CLIPPED_SHARE: f32 = 0.002;
/// A frame counts as speech when it is this many dB above the noise floor.
const SPEECH_MARGIN_DB: f32 = 10.0;
/// 10 ms at 16 kHz.
const FRAME: usize = 160;

/// What [`assess`] found.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SampleReport {
    pub seconds: f32,
    /// Seconds that are speech rather than pauses or silence.
    pub speech_seconds: f32,
    /// Level of the speech, dBFS.
    pub speech_dbfs: f32,
    /// How far the speech stands above the background, dB.
    pub snr_db: f32,
    pub clipped_share: f32,
    /// Empty when the sample is good enough; otherwise what to do about it,
    /// one sentence each, for the user.
    pub problems: Vec<String>,
}

impl SampleReport {
    pub fn adequate(&self) -> bool {
        self.problems.is_empty()
    }
}

fn db(power: f64) -> f32 {
    (10.0 * (power + 1e-12).log10()) as f32
}

/// Judge a sample: 16 kHz mono.
pub fn assess(samples: &[f32]) -> SampleReport {
    let seconds = samples.len() as f32 / TARGET_SAMPLE_RATE as f32;
    let frames: Vec<f64> = samples
        .chunks_exact(FRAME)
        .map(|f| f.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>() / FRAME as f64)
        .collect();
    // Noise floor: the 10th-percentile frame, ignoring digital silence.
    let mut live: Vec<f64> = frames.iter().copied().filter(|&p| db(p) > -90.0).collect();
    live.sort_by(|a, b| a.total_cmp(b));
    let floor = live.get(live.len() / 10).copied().unwrap_or(0.0);
    let floor_db = db(floor);
    let voiced: Vec<f64> = frames.iter().copied().filter(|&p| db(p) >= floor_db + SPEECH_MARGIN_DB).collect();
    let speech_seconds = voiced.len() as f32 * FRAME as f32 / TARGET_SAMPLE_RATE as f32;
    let speech_power = if voiced.is_empty() { 0.0 } else { voiced.iter().sum::<f64>() / voiced.len() as f64 };
    let speech_dbfs = db(speech_power);
    let snr_db = if voiced.is_empty() { 0.0 } else { speech_dbfs - floor_db };
    let clipped = samples.iter().filter(|s| s.abs() >= 0.99).count();
    let clipped_share = if samples.is_empty() { 0.0 } else { clipped as f32 / samples.len() as f32 };

    let mut problems = Vec::new();
    if voiced.is_empty() || speech_dbfs < -60.0 {
        problems.push("No voice was heard. Check that the right microphone is selected and not muted.".to_string());
    } else {
        if speech_seconds < MIN_SPEECH_SECS {
            problems.push(format!(
                "Only {speech_seconds:.0} seconds of talking were heard; at least {MIN_SPEECH_SECS:.0} are needed. \
                 Keep talking for the whole recording, with only short pauses."
            ));
        }
        if speech_dbfs < MIN_SPEECH_DBFS {
            problems.push(
                "Your voice is very quiet. Move closer to the microphone or raise the input gain, then record again."
                    .to_string(),
            );
        }
        if clipped_share > MAX_CLIPPED_SHARE {
            problems.push(
                "Your voice is too loud and distorts. Move back a little or lower the input gain, then record again."
                    .to_string(),
            );
        }
    }
    SampleReport { seconds, speech_seconds, speech_dbfs, snr_db, clipped_share, problems }
}

/// Record `secs` seconds from the configured microphone (`None` = the system
/// default), returning 16 kHz mono. Blocking. `progress` is called about ten
/// times a second with the seconds recorded so far and the current level
/// (0–1, for a meter). `cancel` ends the recording early; what was recorded
/// so far is returned.
pub fn record(
    device_index: Option<u32>,
    secs: f32,
    cancel: Arc<AtomicBool>,
    mut progress: impl FnMut(f32, f32),
) -> Result<Vec<f32>> {
    let device = test_and_detect_active_device(device_index)?;
    let config = negotiate_config(&device).context("the microphone has no usable input format")?;
    let rate = config.sample_rate.0;
    let channels = config.channels.max(1) as usize;
    let captured: Arc<Mutex<Vec<f32>>> = Arc::default();
    let level = Arc::new(std::sync::atomic::AtomicU32::new(0));

    let sink = captured.clone();
    let meter = level.clone();
    let mut mono = Vec::new();
    let stream = device
        .build_input_stream(
            &config,
            move |data: &[f32], _| {
                let mono_view: &[f32] = if channels == 1 {
                    data
                } else {
                    downmix_into(data, channels, &mut mono);
                    &mono
                };
                let rms = crate::rms(mono_view);
                meter.store(rms.to_bits(), Ordering::Relaxed);
                if let Ok(mut buf) = sink.lock() {
                    buf.extend_from_slice(mono_view);
                }
            },
            |e| tracing::warn!("Voice sample recording: stream error: {e}"),
            None,
        )
        .context("could not open the microphone")?;
    stream.play().context("could not start the microphone")?;

    let started = Instant::now();
    let target = Duration::from_secs_f32(secs);
    while started.elapsed() < target && !cancel.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
        let rms = f32::from_bits(level.load(Ordering::Relaxed));
        // The same scale as the settings VU meter: a little lift so speech fills it.
        progress(started.elapsed().as_secs_f32().min(secs), (rms * 4.0).min(1.0));
    }
    drop(stream);

    let raw = std::mem::take(&mut *captured.lock().unwrap_or_else(|p| p.into_inner()));
    if rate == TARGET_SAMPLE_RATE {
        return Ok(raw);
    }
    let mut out = Vec::with_capacity(raw.len() * TARGET_SAMPLE_RATE as usize / rate as usize + 1);
    resample_into(&raw, rate, TARGET_SAMPLE_RATE, &mut out);
    Ok(out)
}

/// 16 kHz mono 16-bit PCM WAV, the format the server and the app store.
pub fn to_wav(samples: &[f32]) -> Vec<u8> {
    let data: Vec<u8> =
        samples.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32_767.0).round() as i16).to_le_bytes()).collect();
    let mut wav = Vec::with_capacity(44 + data.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&TARGET_SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(TARGET_SAMPLE_RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend(data);
    wav
}

/// Read back a WAV written by [`to_wav`]: 16 kHz mono 16-bit PCM.
pub fn from_wav(bytes: &[u8]) -> Option<Vec<f32>> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" || &bytes[36..40] != b"data" {
        return None;
    }
    let rate = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
    let (channels, bits) = (u16::from_le_bytes([bytes[22], bytes[23]]), u16::from_le_bytes([bytes[34], bytes[35]]));
    if rate != TARGET_SAMPLE_RATE || channels != 1 || bits != 16 {
        return None;
    }
    Some(bytes[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32_768.0).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Speech-like bursts (`talk` seconds on, 0.3 s off) over a quiet hiss.
    fn talking(secs: f32, talk: f32, level: f32) -> Vec<f32> {
        let n = (secs * 16_000.0) as usize;
        let mut seed = 1u32;
        (0..n)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let hiss = ((seed >> 9) as f32 / (1u32 << 23) as f32 - 1.0) * 0.001;
                let t = i as f32 / 16_000.0;
                let on = (t % (talk + 0.3)) < talk;
                hiss + if on { level * (2.0 * std::f32::consts::PI * 180.0 * t).sin() } else { 0.0 }
            })
            .collect()
    }

    #[test]
    fn twenty_seconds_of_steady_talking_is_adequate() {
        let r = assess(&talking(20.0, 2.0, 0.2));
        assert!(r.adequate(), "{r:?}");
        assert!(r.speech_seconds > 15.0, "{r:?}");
        assert!(r.snr_db > 20.0, "{r:?}");
    }

    #[test]
    fn too_little_talking_is_not() {
        let mut audio = talking(5.0, 2.0, 0.2);
        audio.extend(talking(15.0, 0.0, 0.0));
        let r = assess(&audio);
        assert!(!r.adequate());
        assert!(r.problems[0].contains("seconds of talking"), "{r:?}");
    }

    #[test]
    fn silence_too_quiet_and_clipping_each_say_what_to_do() {
        let silent = assess(&vec![0.0; 16_000 * 20]);
        assert!(silent.problems[0].contains("No voice"), "{silent:?}");

        let quiet = assess(&talking(20.0, 2.0, 0.008));
        assert!(quiet.problems.iter().any(|p| p.contains("quiet")), "{quiet:?}");

        let loud: Vec<f32> = talking(20.0, 2.0, 1.6).into_iter().map(|s| s.clamp(-1.0, 1.0)).collect();
        assert!(assess(&loud).problems.iter().any(|p| p.contains("too loud")));
    }

    #[test]
    fn wav_round_trips() {
        let audio = talking(1.0, 0.5, 0.3);
        let back = from_wav(&to_wav(&audio)).unwrap();
        assert_eq!(back.len(), audio.len());
        assert!(audio.iter().zip(&back).all(|(a, b)| (a - b).abs() < 1e-4));
        assert!(from_wav(b"nope").is_none());
    }
}
