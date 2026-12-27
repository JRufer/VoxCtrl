//! NeuTTS end to end: download the pinned model, speak with built-in voices,
//! make a voice from a clip and speak with it. Needs network access to
//! Hugging Face and the sidecar, so it is ignored by default:
//!
//! ```text
//! cargo build --release -p voxctrl-neutts-sidecar
//! cargo test -p voxctrl-tts --release --test neutts_live -- --ignored --nocapture
//! ```
//!
//! `NEUTTS_LIVE_OUT` names a folder that keeps the `.wav` files to listen to.
#![cfg(target_os = "linux")]

use std::time::Instant;

use voxctrl_config::{TtsConfig, TtsEngine};
use voxctrl_tts::synth::{ensure_assets, Synthesizer};
use voxctrl_tts::Clip;

/// Speak `text`, check that it is sound of a plausible length and print the speed.
fn speak(synth: &mut Synthesizer, config: &TtsConfig, name: &str, text: &str, voice: Option<&str>) -> Clip {
    let started = Instant::now();
    let wav = synth.synthesize(config, text, voice).unwrap();
    let elapsed = started.elapsed().as_secs_f32();
    if let Some(out) = std::env::var_os("NEUTTS_LIVE_OUT") {
        std::fs::write(std::path::Path::new(&out).join(format!("{name}.wav")), &wav).unwrap();
    }
    let clip = Clip::from_wav(&wav).unwrap();
    let seconds = clip.seconds();
    println!("{name}: {seconds:.2}s of audio in {elapsed:.2}s ({:.1}x real time)", seconds / elapsed);
    assert_eq!(clip.rate, 24_000);
    assert!(seconds > 2.0 && seconds < 16.0, "{seconds}s is not a plausible length for the text");
    let peak = clip.samples.iter().fold(0f32, |a, s| a.max(s.abs()));
    assert!(peak > 0.03, "the audio is silent (peak {peak})");
    clip
}

#[test]
#[ignore = "downloads the model from Hugging Face"]
fn neutts_downloads_speaks_and_clones() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = TtsConfig { engine: TtsEngine::NeuTts, ..Default::default() };
    config.neutts.model_dir = dir.path().join("model").to_string_lossy().into_owned();
    config.neutts.voice_dir = dir.path().join("voices").to_string_lossy().into_owned();
    std::fs::create_dir_all(&config.neutts.voice_dir).unwrap();

    tokio::runtime::Runtime::new().unwrap().block_on(ensure_assets(&config)).unwrap();
    assert!(voxctrl_tts::is_neutts_ready(&config.neutts.model_dir));

    let mut synth = Synthesizer::new();
    let started = Instant::now();
    synth.load(&config).unwrap();
    println!("load: {:?}", started.elapsed());

    let text = "I found three meetings on your calendar tomorrow. The first one starts at 9:30.";
    let clip = speak(&mut synth, &config, "amelia", text, None);
    speak(&mut synth, &config, "oscar", text, Some("Oscar"));
    speak(&mut synth, &config, "lena", "Morgen stehen drei Termine in deinem Kalender.", Some("Lena"));

    // A voice of one's own, from the clip just made.
    let voices = std::path::Path::new(&config.neutts.voice_dir);
    std::fs::write(voices.join("Mine.wav"), clip.to_wav()).unwrap();
    config.neutts.voice_mode = "clone".into();
    config.neutts.cloned_voice = "Mine".into();
    let err = voxctrl_tts::make_neutts_voice(&config).unwrap_err();
    assert!(err.to_string().contains("needs the words"), "{err}");
    std::fs::write(voices.join("Mine.txt"), text).unwrap();
    let started = Instant::now();
    println!("make voice: {:?} in {:?}", voxctrl_tts::make_neutts_voice(&config).unwrap(), started.elapsed());
    speak(&mut synth, &config, "cloned", "This is my own voice, made from a short recording of me.", None);

    let err = synth.synthesize(&config, "hi", Some("Nobody")).unwrap_err();
    assert!(err.to_string().contains("no voice named"), "{err}");
}
