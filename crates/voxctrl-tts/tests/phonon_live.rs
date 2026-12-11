//! Phonon end to end: download the pinned model and a catalog voice, speak,
//! check the WAV. Needs network access to Hugging Face, so it is ignored by
//! default; the "Phonon check" workflow runs it:
//!
//! ```text
//! cargo test -p voxctrl-tts --features phonon --release --test phonon_live -- --ignored --nocapture
//! ```
#![cfg(feature = "phonon")]

use std::time::Instant;

use voxctrl_config::{TtsConfig, TtsEngine};
use voxctrl_tts::synth::{ensure_assets, Synthesizer};

#[test]
#[ignore = "downloads the model from Hugging Face"]
fn phonon_downloads_and_speaks() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = TtsConfig { engine: TtsEngine::Phonon, ..Default::default() };
    config.phonon.model_dir = dir.path().to_string_lossy().into_owned();
    config.phonon.voice = "Easton".into();

    tokio::runtime::Runtime::new().unwrap().block_on(ensure_assets(&config)).unwrap();
    assert!(voxctrl_tts::is_phonon_ready(&config.phonon.model_dir));

    let mut synth = Synthesizer::new();
    let started = Instant::now();
    synth.load(&config).unwrap();
    println!("load + prime: {:?}", started.elapsed());

    let text = "I found three meetings on your calendar tomorrow. The first one starts at 9:30.";
    for voice in [None, Some("Maeve"), Some("default")] {
        let started = Instant::now();
        let wav = synth.synthesize(&config, text, voice).unwrap();
        let elapsed = started.elapsed();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 24_000, "sample rate");
        let seconds = (wav.len() - 44) as f64 / 2.0 / 24_000.0;
        println!(
            "{voice:?}: {seconds:.2}s of audio in {elapsed:?} ({:.1}x real time)",
            seconds / elapsed.as_secs_f64()
        );
        assert!(seconds > 2.0 && seconds < 15.0, "{seconds}s is not a plausible length for the text");
        let samples: Vec<i16> = wav[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!(peak > 1000, "the audio is silent (peak {peak})");
    }

    let err = synth.synthesize(&config, "hi", Some("Nobody")).unwrap_err();
    assert!(err.to_string().contains("no voice named"), "{err}");
}
