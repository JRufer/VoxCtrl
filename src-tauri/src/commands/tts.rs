//! Text-to-speech: speaking, voices and TTS model downloads.

use std::sync::Arc;

use tauri::State;
use tracing::info;

use crate::state::AppState;

#[tauri::command]
pub async fn speak_text(state: State<'_, Arc<AppState>>, text: String, voice: Option<String>) -> Result<(), String> {
    info!("TTS speak_text via command: {} chars", text.chars().count());
    let handle = state.tts_handle.lock().await;
    if let Some(ref tts) = *handle {
        tts.speak_utterance(voxctrl_tts::Utterance { text, voice, source_label: None });
    }
    Ok(())
}

#[tauri::command]
pub async fn check_voice_downloaded(voice_name: String, voice_dir: String) -> Result<bool, String> {
    Ok(voxctrl_tts::is_voice_downloaded(&voice_name, &voice_dir))
}

#[tauri::command]
pub async fn download_voice(voice_name: String, voice_dir: String) -> Result<(), String> {
    voxctrl_tts::download_voice(&voice_name, &voice_dir).await.map_err(|e| e.to_string())
}

/// The HuggingFace token exported into the environment, if any.
///
/// The UI shows it in place of the configured one and stops editing, because
/// `HF_TOKEN` wins at download time — a value typed over it would be saved and
/// then ignored, which is worse than not offering the field.
#[tauri::command]
pub async fn hf_token_env() -> Option<String> {
    voxctrl_tts::hf_token_from_env()
}

#[tauri::command]
pub async fn check_breeze_tts_2_ready(model_dir: String) -> Result<bool, String> {
    Ok(voxctrl_tts::is_breeze_tts_2_ready(&model_dir))
}

#[tauri::command]
pub async fn download_breeze_tts_2(model_dir: String, hf_token: Option<String>) -> Result<(), String> {
    voxctrl_tts::download_breeze_tts_2_assets(&model_dir, hf_token).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn check_vox_cpm_2_ready(model_dir: String) -> Result<bool, String> {
    Ok(voxctrl_tts::is_vox_cpm_2_ready(&model_dir))
}

#[tauri::command]
pub async fn check_vox_cpm_2_downloaded(model_dir: String) -> Result<bool, String> {
    Ok(voxctrl_tts::is_vox_cpm_2_ready(&model_dir))
}

#[tauri::command]
pub async fn download_vox_cpm_2(model_dir: String, hf_token: Option<String>) -> Result<(), String> {
    voxctrl_tts::download_vox_cpm_2_assets(&model_dir, hf_token).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn check_kitten_tts_2_ready(model_dir: String) -> Result<bool, String> {
    Ok(voxctrl_tts::is_kitten_tts_2_ready(&model_dir))
}

#[tauri::command]
pub async fn download_kitten_tts_2(model_dir: String, hf_token: Option<String>) -> Result<(), String> {
    voxctrl_tts::download_kitten_tts_2_assets(&model_dir, hf_token).await.map_err(|e| e.to_string())
}

/// Kitten TTS 2's built-in preset voice names, for the Settings voice picker.
#[tauri::command]
pub fn list_kitten_tts_2_voices() -> Vec<&'static str> {
    voxctrl_tts::KITTEN_TTS_2_VOICES.to_vec()
}

#[tauri::command]
pub async fn check_phonon_ready(model_dir: String) -> Result<bool, String> {
    Ok(voxctrl_tts::is_phonon_ready(&model_dir))
}

/// Downloads the Phonon checkpoint, and `voice` when it is a catalog voice.
#[tauri::command]
pub async fn download_phonon(model_dir: String, voice: String, hf_token: Option<String>) -> Result<(), String> {
    voxctrl_tts::download_phonon_assets(&model_dir, &voice, hf_token).await.map_err(|e| e.to_string())
}

/// Phonon's catalog voices, for the Settings voice picker, and whether this
/// build can speak with Phonon at all.
#[tauri::command]
pub fn list_phonon_voices() -> serde_json::Value {
    serde_json::json!({ "compiled": voxctrl_tts::PHONON_COMPILED, "voices": voxctrl_tts::PHONON_VOICES })
}

/// Whether the Reverb-TTS model is downloaded. Whether the runtime can run it
/// is `reverb_runtime_supported`, which Settings shows separately. Takes the
/// audio.cpp server path as typed, which may not be saved yet.
#[tauri::command]
pub async fn check_reverb_ready(model_dir: String, audiocpp_server: Option<String>) -> Result<bool, String> {
    if let Some(path) = audiocpp_server.as_deref() {
        voxctrl_tts::set_audiocpp_server_override(path);
    }
    Ok(voxctrl_tts::is_reverb_downloaded(&model_dir))
}

/// Whether the configured audio.cpp runtime can run Reverb at all. No released
/// audio.cpp build ships the `reverb` family yet, so this is false until the
/// user points "audio.cpp server" at a build that has it.
#[tauri::command]
pub fn reverb_runtime_supported(audiocpp_server: Option<String>) -> bool {
    if let Some(path) = audiocpp_server.as_deref() {
        voxctrl_tts::set_audiocpp_server_override(path);
    }
    voxctrl_tts::reverb_runtime_supported()
}

#[tauri::command]
pub async fn download_reverb(model_dir: String, hf_token: Option<String>) -> Result<(), String> {
    voxctrl_tts::download_reverb_assets(&model_dir, hf_token).await.map_err(|e| e.to_string())
}

/// Reverb-TTS's built-in preset voice ids, for the Settings voice picker.
#[tauri::command]
pub fn list_reverb_voices() -> Vec<&'static str> {
    voxctrl_tts::REVERB_VOICES.to_vec()
}

/// The language codes Reverb-TTS speaks (en, de, fr, es, it, pl, pt).
#[tauri::command]
pub fn list_reverb_languages() -> Vec<&'static str> {
    voxctrl_tts::REVERB_LANGUAGES.to_vec()
}

#[tauri::command]
pub async fn check_qwen3_tts_ready(model_dir: String) -> Result<bool, String> {
    Ok(voxctrl_tts::is_qwen3_tts_ready(&model_dir))
}

#[tauri::command]
pub async fn download_qwen3_tts(model_dir: String, hf_token: Option<String>) -> Result<(), String> {
    voxctrl_tts::download_qwen3_tts_assets(&model_dir, hf_token).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn check_pocket_tts_ready(voice: String, voice_dir: String) -> Result<bool, String> {
    Ok(voxctrl_tts::is_pocket_tts_ready(&voice, &voice_dir))
}

#[tauri::command]
pub async fn download_pocket_tts(voice: String, voice_dir: String, hf_token: Option<String>) -> Result<(), String> {
    voxctrl_tts::download_pocket_tts_assets(&voice, &voice_dir, hf_token).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn list_pocket_tts_voices(voice_dir: String) -> Result<Vec<voxctrl_tts::PocketTtsVoiceOption>, String> {
    Ok(voxctrl_tts::pocket_tts_voice_catalogue(&voice_dir))
}

/// Whether the Inflect-Micro-v2 ONNX engine was compiled into this build. The UI
/// uses this to warn that selecting the engine in a build without it will fail,
/// rather than letting the failure surface only on the first utterance.
#[tauri::command]
pub fn inflect_micro_available() -> bool {
    voxctrl_tts::INFLECT_MICRO_COMPILED
}

#[tauri::command]
pub async fn check_inflect_micro_downloaded(model_dir: String) -> Result<bool, String> {
    Ok(voxctrl_tts::is_inflect_micro_downloaded(&model_dir))
}

#[tauri::command]
pub async fn download_inflect_micro(model_dir: String) -> Result<(), String> {
    voxctrl_tts::download_inflect_micro_assets(&model_dir).await.map_err(|e| e.to_string())
}

/// Report the tensor names a downloaded Inflect-Micro-v2 export actually
/// declares. This is the diagnostic path for a graph whose naming doesn't match
/// what `inflect::model` binds against: it loads the graphs without building a
/// synthesis plan, so it still returns a useful answer when loading for playback
/// would fail.
#[tauri::command]
pub async fn inflect_micro_inspect(model_dir: String) -> Result<serde_json::Value, String> {
    #[cfg(feature = "inflect-micro")]
    {
        let dir = voxctrl_tts::inflect::resolve_model_dir(&model_dir);
        let signature = tokio::task::spawn_blocking(move || voxctrl_tts::inflect::model::inspect(&dir))
            .await
            .map_err(|e| format!("inspect task join: {e}"))?
            .map_err(|e| format!("{e:#}"))?;
        serde_json::to_value(signature).map_err(|e| e.to_string())
    }
    #[cfg(not(feature = "inflect-micro"))]
    {
        let _ = model_dir;
        Err("This build was compiled without the `inflect-micro` feature.".to_string())
    }
}

/// The resolved, absolute path to the shared voice-cloning reference-clip
/// folder (Pocket-TTS, Breeze-TTS-2, VoxCPM2, Kitten TTS 2, Reverb, Qwen3-TTS,
/// NeuTTS), for display in Settings.
#[tauri::command]
pub fn get_cloned_tts_voices_dir() -> String {
    voxctrl_tts::cloned_tts_voices_dir().display().to_string()
}

/// The Piper voices the picker should offer: the built-in catalogue plus any
/// model the user dropped into the voices folder (#190).
#[tauri::command]
pub async fn list_piper_voices(voice_dir: String) -> Result<Vec<voxctrl_tts::PiperVoiceOption>, String> {
    Ok(voxctrl_tts::piper_voice_catalogue(&voice_dir))
}

/// Whether the speech server at `endpoint` offers text-to-speech, and with
/// which engine and voice, in words for the Settings window. Takes the
/// endpoint and key as typed, which may not be saved yet.
#[tauri::command]
pub async fn check_server_tts(
    endpoint: String,
    api_key: Option<String>,
    tls_fingerprint: Option<String>,
) -> Result<voxctrl_tts::remote::ServerTtsStatus, String> {
    let link = voxctrl_tts::remote::ServerLink { endpoint, api_key, tls_fingerprint, ..Default::default() };
    // The client is blocking, for the TTS worker thread's sake.
    tokio::task::spawn_blocking(move || voxctrl_tts::remote::check_server_tts(&link)).await.map_err(|e| e.to_string())
}

/// What the TTS tab needs to offer this computer's own voices on a server.
#[derive(serde::Serialize)]
pub struct ServerVoiceSync {
    /// The voice clips on this computer that a server can take, by name.
    pub local: Vec<String>,
    pub uploaded: Vec<String>,
    pub removed: Vec<String>,
}

/// The names of this computer's own voice clips, for the server voice picker.
#[tauri::command]
pub async fn list_own_voices() -> Result<Vec<String>, String> {
    tokio::task::spawn_blocking(|| {
        voxctrl_tts::remote::local_custom_voices(&voxctrl_tts::cloned_tts_voices_dir())
            .into_iter()
            .map(|v| v.name)
            .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

/// Make the server's copy of this computer's voice clips match what is here:
/// upload new and changed ones, remove ones deleted here. They are stored
/// under this client's id and no other client can use them. `voice_dir` is
/// the engine's own voice folder setting; blank or absent is the default one.
#[tauri::command]
pub async fn sync_server_voices(
    endpoint: String,
    api_key: Option<String>,
    tls_fingerprint: Option<String>,
    voice_dir: Option<String>,
) -> Result<ServerVoiceSync, String> {
    tokio::task::spawn_blocking(move || {
        let link = voxctrl_tts::remote::ServerLink {
            endpoint,
            api_key,
            tls_fingerprint,
            client_id: voxctrl_tts::remote::default_client_id(),
            ..Default::default()
        };
        let dir = voxctrl_tts::resolve_cloned_tts_voices_dir(voice_dir.as_deref().unwrap_or(""));
        let local = voxctrl_tts::remote::local_custom_voices(&dir);
        let report = voxctrl_tts::remote::sync_voices(&link, &local).map_err(|e| format!("{e:#}"))?;
        Ok(ServerVoiceSync {
            local: local.into_iter().map(|v| v.name).collect(),
            uploaded: report.uploaded,
            removed: report.removed,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The clip at `path`, at most `max_seconds` of it.
fn read_clip(path: &std::path::Path, max_seconds: Option<f32>) -> Result<voxctrl_tts::Clip, String> {
    let clip = voxctrl_tts::Clip::read(path).map_err(|e| format!("{e:#}"))?;
    Ok(match max_seconds {
        Some(max) => clip.cut_to(max.clamp(2.0, 60.0)),
        None => clip,
    })
}

/// Add a voice clip (a `.wav` file) to this computer's cloned voices folder
/// (`voice_dir`, the engine's own folder setting; blank or absent is the
/// default), under `name`, with what is said in it when known. A clip longer
/// than `max_seconds` is cut at a pause. Returns the name, which is also the
/// voice's id in the engines' pickers. Used by "Add a voice" in the TTS tab;
/// the clip reaches a speech server with the next voice sync.
#[tauri::command]
pub async fn add_custom_voice(
    path: String,
    name: String,
    transcript: Option<String>,
    voice_dir: Option<String>,
    max_seconds: Option<f32>,
) -> Result<String, String> {
    let name = name.trim().to_string();
    if !voxctrl_tts::remote::uploadable_voice_name(&name) {
        return Err("Name the voice with letters, digits, spaces, - or _ (up to 64).".into());
    }
    let src = std::path::PathBuf::from(&path);
    if !src.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("wav")) {
        return Err("Pick a .wav file.".into());
    }
    let meta = std::fs::metadata(&src).map_err(|e| format!("Couldn't read the file: {e}"))?;
    if meta.len() > 20 * 1024 * 1024 {
        return Err("That clip is over 20 MB. A clean 5-20 second clip works best.".into());
    }
    let dir = voxctrl_tts::resolve_cloned_tts_voices_dir(voice_dir.as_deref().unwrap_or(""));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dest = dir.join(format!("{name}.wav"));
    if dest.exists() {
        return Err(format!("You already have a voice called {name}."));
    }
    let long = max_seconds.is_some_and(|max| voxctrl_tts::Clip::read(&src).is_ok_and(|c| c.seconds() > max));
    if long {
        std::fs::write(&dest, read_clip(&src, max_seconds)?.to_wav()).map_err(|e| e.to_string())?;
    } else {
        std::fs::copy(&src, &dest).map_err(|e| format!("Couldn't copy the clip: {e}"))?;
    }
    write_transcript(&dest, transcript.as_deref().unwrap_or(""))?;
    Ok(name)
}

/// Keep what is said in the clip `wav` beside it, where every engine that
/// clones looks for it.
fn write_transcript(wav: &std::path::Path, text: &str) -> Result<(), String> {
    let file = wav.with_extension("txt");
    match text.trim() {
        "" if file.exists() => std::fs::remove_file(file).map_err(|e| e.to_string()),
        "" => Ok(()),
        text => std::fs::write(file, text).map_err(|e| e.to_string()),
    }
}

/// One of the user's own voice clips.
#[derive(serde::Serialize)]
pub struct VoiceClip {
    pub name: String,
    pub path: String,
    /// Absent when the file can't be read as audio.
    pub seconds: Option<f32>,
    pub transcript: String,
}

/// The user's own clips in `voice_dir` (blank is the default folder), with
/// their length and what is said in them.
#[tauri::command]
pub async fn list_voice_clips(voice_dir: String) -> Result<Vec<VoiceClip>, String> {
    tokio::task::spawn_blocking(move || {
        voxctrl_tts::custom_voice_clips(&voice_dir)
            .into_iter()
            .map(|(name, path)| VoiceClip {
                name,
                seconds: voxctrl_tts::Clip::read(&path).ok().map(|c| c.seconds()),
                transcript: std::fs::read_to_string(path.with_extension("txt")).unwrap_or_default().trim().to_string(),
                path: path.to_string_lossy().into_owned(),
            })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

fn own_clip_path(voice_dir: &str, name: &str) -> Result<std::path::PathBuf, String> {
    voxctrl_tts::custom_voice_clips(voice_dir)
        .into_iter()
        .find(|(clip, _)| clip == name)
        .map(|(_, path)| path)
        .ok_or_else(|| format!("The voice clip {name} is no longer in the voice folder."))
}

/// Write down what is said in one of the user's own clips.
#[tauri::command]
pub async fn set_voice_transcript(voice_dir: String, name: String, transcript: String) -> Result<(), String> {
    write_transcript(&own_clip_path(&voice_dir, &name)?, &transcript)
}

/// Copy the first `max_seconds` of an own clip, cut at a pause, to a clip of
/// its own, for an engine that takes only short ones. Returns its name.
#[tauri::command]
pub async fn shorten_voice_clip(voice_dir: String, name: String, max_seconds: f32) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        let path = own_clip_path(&voice_dir, &name)?;
        let short = read_clip(&path, Some(max_seconds))?.to_wav();
        // Room for the ending within the longest name a server takes.
        let base: String = name.chars().take(56).collect();
        let (new, dest) = (1..)
            .map(|n| if n == 1 { format!("{base} short") } else { format!("{base} short {n}") })
            .map(|new| (new.clone(), path.with_file_name(format!("{new}.wav"))))
            .find(|(_, dest)| !dest.exists())
            .expect("a free name");
        std::fs::write(dest, short).map_err(|e| e.to_string())?;
        Ok(new)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// What is said in a voice clip (its first `max_seconds`, cut where
/// [`add_custom_voice`] cuts it), written down by dictation: on this computer,
/// or on the speech server when dictation runs there.
#[tauri::command]
pub async fn transcribe_voice_clip(
    state: State<'_, Arc<AppState>>,
    path: String,
    max_seconds: Option<f32>,
) -> Result<String, String> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        // A minute is more than any engine clones from.
        let clip = read_clip(std::path::Path::new(&path), Some(max_seconds.unwrap_or(60.0)))?;
        let mut audio = Vec::new();
        voxctrl_audio::resample_into(&clip.samples, clip.rate, 16_000, &mut audio);
        let text = crate::notes::hear(&state, audio)?;
        match text.trim() {
            "" => Err("No words were heard in the clip. Type them in.".to_string()),
            text => Ok(text.to_string()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

// ── NeuTTS ────────────────────────────────────────────────────────────────────

/// What the Settings page needs to offer NeuTTS: whether this install can run
/// it, its voices and languages, and its licence, which has to be shown.
#[tauri::command]
pub fn neutts_info() -> serde_json::Value {
    let languages: Vec<_> = voxctrl_tts::NEUTTS_LANGUAGES
        .iter()
        .map(|(code, name)| serde_json::json!({ "code": code, "name": name }))
        .collect();
    serde_json::json!({
        "available": voxctrl_tts::neutts_available(),
        "voices": voxctrl_tts::NEUTTS_VOICES,
        "languages": languages,
        "license_note": voxctrl_tts::NEUTTS_LICENSE_NOTE,
        "license": voxctrl_tts::NEUTTS_LICENSE,
    })
}

#[tauri::command]
pub async fn check_neutts_ready(model_dir: String) -> Result<bool, String> {
    Ok(voxctrl_tts::is_neutts_ready(&model_dir))
}

#[tauri::command]
pub async fn download_neutts(model_dir: String, hf_token: Option<String>) -> Result<(), String> {
    voxctrl_tts::download_neutts_assets(&model_dir, hf_token).await.map_err(|e| format!("{e:#}"))
}

/// Make the voice for the own clip that `neutts` (the settings as shown, which
/// may not be saved yet) picks. Returns what is worth knowing about it.
#[tauri::command]
pub async fn make_neutts_voice(neutts: voxctrl_config::NeuTtsConfig) -> Result<Vec<&'static str>, String> {
    tokio::task::spawn_blocking(move || {
        let config = voxctrl_config::TtsConfig { neutts, ..Default::default() };
        voxctrl_tts::make_neutts_voice(&config).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_long_clip_is_cut_and_its_words_are_kept_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("voices").to_string_lossy().into_owned();
        let src = dir.path().join("long.wav");
        let tone: Vec<f32> = (0..16_000 * 30).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        std::fs::write(&src, voxctrl_tts::Clip { samples: tone, rate: 16_000 }.to_wav()).unwrap();
        let src = src.to_string_lossy().into_owned();
        let add = |name: &str, words: Option<&str>, max| {
            add_custom_voice(src.clone(), name.into(), words.map(Into::into), Some(folder.clone()), max)
        };

        add("Whole", Some(" Hello there. "), None).await.unwrap();
        add("Cut", None, Some(10.0)).await.unwrap();
        assert_eq!(shorten_voice_clip(folder.clone(), "Whole".into(), 10.0).await.unwrap(), "Whole short");
        assert_eq!(shorten_voice_clip(folder.clone(), "Whole".into(), 10.0).await.unwrap(), "Whole short 2");
        set_voice_transcript(folder.clone(), "Cut".into(), "Hi.".into()).await.unwrap();

        let clips = list_voice_clips(folder.clone()).await.unwrap();
        let clip = |name: &str| clips.iter().find(|c| c.name == name).unwrap();
        assert_eq!(clip("Whole").seconds.map(f32::round), Some(30.0));
        assert_eq!((clip("Whole").transcript.as_str(), clip("Cut").transcript.as_str()), ("Hello there.", "Hi."));
        assert!(clip("Cut").seconds.unwrap() <= 10.0 && clip("Whole short").seconds.unwrap() <= 10.0);
        assert_eq!(clip("Whole short").transcript, "", "the words of the whole clip don't fit a part of it");

        set_voice_transcript(folder.clone(), "Cut".into(), String::new()).await.unwrap();
        assert!(!std::path::Path::new(&folder).join("Cut.txt").exists());
        assert!(set_voice_transcript(folder, "Gone".into(), "x".into()).await.is_err());
    }
}
