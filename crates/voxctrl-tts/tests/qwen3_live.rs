//! Qwen3-TTS end to end on a real CPU: install the pinned audio.cpp runtime,
//! download the 0.6B Base model, speak with a built-in voice (speaker
//! embedding only, no transcript), in a set language, and with a clip cloned
//! in full from its transcript, then check the audio and report the speed.
//! Needs network access to GitHub and Hugging Face and glibc 2.43 (audio.cpp's
//! runtime), so it is ignored by default; the "Qwen3-TTS check" workflow runs
//! it in an Ubuntu 26.04 container:
//!
//! ```text
//! cargo test -p voxctrl-tts --no-default-features --release --test qwen3_live -- --ignored --nocapture
//! ```

use std::time::Instant;

use voxctrl_config::{TtsConfig, TtsEngine};
use voxctrl_tts::synth::{ensure_assets, Synthesizer};

/// What a WAV file holds, from its `fmt ` and `data` chunks.
struct Wav {
    sample_rate: u32,
    seconds: f64,
    peak: f32,
}

fn parse_wav(bytes: &[u8]) -> Wav {
    assert_eq!(&bytes[..4], b"RIFF", "not a WAV file");
    assert_eq!(&bytes[8..12], b"WAVE", "not a WAV file");
    let (mut format, mut channels, mut sample_rate, mut bits) = (0u16, 0u16, 0u32, 0u16);
    let mut pos = 12;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = &bytes[pos + 8..(pos + 8 + len).min(bytes.len())];
        if id == b"fmt " {
            format = u16::from_le_bytes(body[0..2].try_into().unwrap());
            channels = u16::from_le_bytes(body[2..4].try_into().unwrap());
            sample_rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            bits = u16::from_le_bytes(body[14..16].try_into().unwrap());
            if format == 0xFFFE {
                // WAVE_FORMAT_EXTENSIBLE: the real format is the subformat GUID's first two bytes.
                format = u16::from_le_bytes(body[24..26].try_into().unwrap());
            }
        } else if id == b"data" {
            let samples: Vec<f32> = match (format, bits) {
                (1, 16) => body.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect(),
                (3, 32) => body.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect(),
                other => panic!("unexpected WAV sample format {other:?}"),
            };
            let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
            let frames = samples.len() as f64 / channels.max(1) as f64;
            return Wav { sample_rate, seconds: frames / sample_rate as f64, peak };
        }
        pos += 8 + len + (len & 1);
    }
    panic!("WAV file has no data chunk");
}

/// The largest resident size any `audiocpp_server` reached, in MB, read from
/// /proc. `None` when no such process is running.
fn audiocpp_server_peak_mb() -> Option<u64> {
    let mut peak = None;
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        let Ok(status) = std::fs::read_to_string(entry.path().join("status")) else { continue };
        if !status.lines().any(|l| l.starts_with("Name:") && l.contains("audiocpp_server")) {
            continue;
        }
        let kb = status
            .lines()
            .find(|l| l.starts_with("VmHWM:"))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok());
        if let Some(kb) = kb {
            peak = Some(peak.unwrap_or(0).max(kb / 1024));
        }
    }
    peak
}

fn speak(synth: &mut Synthesizer, config: &TtsConfig, label: &str, text: &str) -> Vec<u8> {
    let started = Instant::now();
    let wav = synth.synthesize(config, text, None).unwrap_or_else(|e| panic!("{label}: {e:#}"));
    let elapsed = started.elapsed();
    let info = parse_wav(&wav);
    println!(
        "{label}: {:.2}s of audio in {:.2}s ({:.2}x real time), {} Hz, peak {:.2}",
        info.seconds,
        elapsed.as_secs_f64(),
        info.seconds / elapsed.as_secs_f64(),
        info.sample_rate,
        info.peak
    );
    assert_eq!(info.sample_rate, 24_000, "{label}: sample rate");
    assert!(info.seconds > 2.0 && info.seconds < 20.0, "{label}: {}s is not a plausible length", info.seconds);
    assert!(info.peak > 0.03, "{label}: the audio is silent (peak {})", info.peak);
    wav
}

#[test]
#[ignore = "downloads audio.cpp from GitHub and a 2 GB model from Hugging Face"]
fn qwen3_tts_downloads_and_speaks() {
    let models = tempfile::tempdir().unwrap();
    let voices = tempfile::tempdir().unwrap();
    let mut config = TtsConfig { engine: TtsEngine::Qwen3Tts, ..Default::default() };
    config.qwen3_tts.model_dir = models.path().to_string_lossy().into_owned();
    config.qwen3_tts.voice_dir = voices.path().to_string_lossy().into_owned();

    let started = Instant::now();
    tokio::runtime::Runtime::new().unwrap().block_on(ensure_assets(&config)).unwrap();
    println!("runtime + model download: {:.1}s", started.elapsed().as_secs_f64());
    assert!(voxctrl_tts::is_qwen3_tts_ready(&config.qwen3_tts.model_dir));

    let mut synth = Synthesizer::new();
    let started = Instant::now();
    synth.load(&config).unwrap();
    println!("load + prime: {:.1}s", started.elapsed().as_secs_f64());

    let text = "I found three meetings on your calendar tomorrow. The first one starts at half past nine.";

    // A built-in clip, which has no transcript: speaker embedding only.
    config.qwen3_tts.voice = "alba".into();
    let first = speak(&mut synth, &config, "alba (built-in, no transcript)", text);
    speak(&mut synth, &config, "alba again (model warm)", text);

    config.qwen3_tts.voice = "charles".into();
    config.qwen3_tts.language = "en".into();
    speak(&mut synth, &config, "charles, language en", text);

    // A clip with its transcript next to it is cloned in full (in-context).
    // The first reply and its text make one.
    std::fs::write(voices.path().join("echo.wav"), &first).unwrap();
    std::fs::write(voices.path().join("echo.txt"), text).unwrap();
    config.qwen3_tts.voice = "echo".into();
    config.qwen3_tts.language.clear();
    speak(
        &mut synth,
        &config,
        "echo (custom clip + transcript)",
        "Your reminder is set for five o'clock, and I will read you the agenda before it starts.",
    );

    if let Some(mb) = audiocpp_server_peak_mb() {
        println!("audiocpp_server peak memory: {mb} MB");
    }
}
