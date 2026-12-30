//! The downloadable voices end to end on a real CPU: install the program the
//! engine runs on (Piper, or the pinned audio.cpp release) the way the app does,
//! download the model, speak, and check the audio. Needs network access to GitHub
//! and Hugging Face and up to 5 GB per engine, so everything here is ignored by
//! default; the "Voices check" workflow runs it on Linux and Windows:
//!
//! ```text
//! cargo test -p voxctrl-tts --no-default-features --release --test voices_live -- --ignored --nocapture --test-threads 1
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
    assert!(info.sample_rate >= 16_000, "{label}: sample rate");
    assert!(info.seconds > 1.0 && info.seconds < 20.0, "{label}: {}s is not a plausible length", info.seconds);
    assert!(info.peak > 0.03, "{label}: the audio is silent (peak {})", info.peak);
    wav
}

/// Download what `config` needs, twice (the second time must find it all), and
/// say one sentence.
fn downloads_and_speaks(config: &TtsConfig, label: &str) -> Vec<u8> {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let started = Instant::now();
    rt.block_on(ensure_assets(config)).unwrap_or_else(|e| panic!("{label}: {e:#}"));
    println!("{label}: downloaded in {:.1}s", started.elapsed().as_secs_f64());
    rt.block_on(ensure_assets(config)).unwrap();
    speak(&mut Synthesizer::new(), config, label, "The first meeting starts at half past nine.")
}

#[test]
#[ignore = "downloads Piper and a voice"]
fn piper() {
    let voices = tempfile::tempdir().unwrap();
    let config = TtsConfig {
        engine: TtsEngine::Piper,
        voice_dir: voices.path().to_string_lossy().into_owned(),
        ..Default::default()
    };
    downloads_and_speaks(&config, "Piper");
}

#[test]
#[ignore = "downloads audio.cpp and a 130 MB model"]
fn pocket_tts() {
    downloads_and_speaks(&TtsConfig { engine: TtsEngine::PocketTts, ..Default::default() }, "Pocket-TTS");
}

#[test]
#[ignore = "downloads audio.cpp and a 875 MB model"]
fn reverb() {
    let models = tempfile::tempdir().unwrap();
    let voices = tempfile::tempdir().unwrap();
    let mut config = TtsConfig { engine: TtsEngine::Reverb, ..Default::default() };
    config.reverb.model_dir = models.path().to_string_lossy().into_owned();
    config.reverb.voice_dir = voices.path().to_string_lossy().into_owned();
    let said = downloads_and_speaks(&config, "Reverb-TTS");

    // The first reply and its text make a clip to clone.
    std::fs::write(voices.path().join("echo.wav"), said).unwrap();
    std::fs::write(voices.path().join("echo.txt"), "The first meeting starts at half past nine.").unwrap();
    config.reverb.voice_mode = "clone".into();
    config.reverb.cloned_voice = "echo".into();
    speak(&mut Synthesizer::new(), &config, "Reverb-TTS, cloned", "Your reminder is set for five o'clock.");
}

#[test]
#[ignore = "downloads audio.cpp and a 3 GB model"]
fn vox_cpm_2() {
    let models = tempfile::tempdir().unwrap();
    let mut config = TtsConfig { engine: TtsEngine::VoxCpm2, ..Default::default() };
    config.vox_cpm_2.model_dir = models.path().to_string_lossy().into_owned();
    config.vox_cpm_2.voice_mode = "clone".into();
    downloads_and_speaks(&config, "VoxCPM2");
}

#[test]
#[ignore = "downloads audio.cpp and a 3.3 GB model"]
fn kitten_tts_2() {
    let models = tempfile::tempdir().unwrap();
    let mut config = TtsConfig { engine: TtsEngine::KittenTts2, ..Default::default() };
    config.kitten_tts_2.model_dir = models.path().to_string_lossy().into_owned();
    downloads_and_speaks(&config, "Kitten TTS 2");
}

#[test]
#[ignore = "downloads Piper, audio.cpp and a 5 GB model"]
fn breeze_tts_2() {
    // It clones only, from a clip with its transcript: Piper reads one out.
    let voices = tempfile::tempdir().unwrap();
    let piper = TtsConfig {
        engine: TtsEngine::Piper,
        voice_dir: voices.path().to_string_lossy().into_owned(),
        ..Default::default()
    };
    let clip = downloads_and_speaks(&piper, "Piper, for a clip to clone");
    std::fs::write(voices.path().join("clip.wav"), clip).unwrap();
    std::fs::write(voices.path().join("clip.txt"), "The first meeting starts at half past nine.").unwrap();

    let models = tempfile::tempdir().unwrap();
    let mut config = TtsConfig { engine: TtsEngine::BreezeTts2, ..Default::default() };
    config.breeze_tts_2.model_dir = models.path().to_string_lossy().into_owned();
    config.breeze_tts_2.voice_dir = voices.path().to_string_lossy().into_owned();
    config.breeze_tts_2.voice_mode = "clone".into();
    config.breeze_tts_2.cloned_voice = "clip".into();
    downloads_and_speaks(&config, "Breeze-TTS-2");
}

/// Qwen3-TTS with a built-in voice (speaker embedding only, no transcript), in
/// a set language, and with a clip cloned in full from its transcript.
#[test]
#[ignore = "downloads audio.cpp from GitHub and a 2 GB model from Hugging Face"]
fn qwen3_tts() {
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
