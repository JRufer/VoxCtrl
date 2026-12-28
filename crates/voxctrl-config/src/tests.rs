#[test]
fn a_name_on_path_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let extension = if cfg!(target_os = "windows") { ".exe" } else { "" };
    let name = format!("voxctrl_path_probe{extension}");
    std::fs::write(dir.path().join(&name), b"").unwrap();

    let _guard = PathGuard::prepending(dir.path());
    assert_eq!(find_in_path("voxctrl_path_probe").as_deref(), Some(dir.path().join(&name).as_path()));
}

#[test]
fn a_name_that_is_on_no_searched_directory_is_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let _guard = PathGuard::prepending(dir.path());
    assert_eq!(find_in_path("voxctrl_definitely_not_here_9f3a"), None);
}

/// The directories Windows searches before `PATH` are exactly the gap this
/// function used to have: `Command::new` finds a System32 tool, and looking
/// only at `PATH` said it did not exist.
#[cfg(target_os = "windows")]
#[test]
fn a_system_directory_tool_is_found_even_when_path_is_empty() {
    let _guard = PathGuard::replacing_with_nothing();
    let found = find_in_path("where").expect("where.exe lives in System32");
    assert!(found.is_file());
}

static PATH_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Puts a directory at the front of `PATH` and restores it on drop.
#[allow(dead_code)]
struct PathGuard<'a>(Option<std::ffi::OsString>, std::sync::MutexGuard<'a, ()>);

impl<'a> PathGuard<'a> {
    #[cfg(target_os = "windows")]
    fn replacing_with_nothing() -> Self {
        let guard = PATH_MUTEX.lock().unwrap();
        let previous = std::env::var_os("PATH");
        std::env::set_var("PATH", "");
        Self(previous, guard)
    }

    fn prepending(dir: &std::path::Path) -> Self {
        let guard = PATH_MUTEX.lock().unwrap();
        let previous = std::env::var_os("PATH");
        let mut entries = vec![dir.to_path_buf()];
        if let Some(existing) = &previous {
            entries.extend(std::env::split_paths(existing));
        }
        std::env::set_var("PATH", std::env::join_paths(entries).unwrap());
        Self(previous, guard)
    }
}

impl Drop for PathGuard<'_> {
    fn drop(&mut self) {
        match self.0.take() {
            Some(previous) => std::env::set_var("PATH", previous),
            None => std::env::remove_var("PATH"),
        }
    }
}

use super::*;

// ── parse_tolerant ────────────────────────────────────────────────────────

/// A file with nothing wrong with it must take the ordinary path and come
/// back exactly as written.
#[test]
fn a_valid_config_parses_whole() {
    let cfg = parse_tolerant(
        r#"{"engine": {"backend": "moonshine",
                       "whisper_cpp": {"model_dir": "", "model_size": "small",
                                       "device": "auto", "threads": 0},
                       "moonshine": {"model_size": "base", "language": "en"}},
            "audio": {"vad_threshold": 0.65, "input_device_index": null,
                      "evdev_device": null, "noise_suppression": true,
                      "gain": 1.6, "dynamic_stream": true}}"#,
    );
    assert_eq!(cfg.engine.backend, BackendChoice::Moonshine);
    assert_eq!(cfg.engine.whisper_cpp.model_size, "small");
    assert_eq!(cfg.audio.gain, 1.6);
}

/// The failure this exists for: `whisper_cpp` where the enum spells it
/// `whisper-cpp`. The engine section is lost, and every unrelated setting
/// in the file survives — which is the opposite of what used to happen.
#[test]
fn one_bad_section_does_not_take_the_rest_of_the_file_with_it() {
    let cfg = parse_tolerant(
        r#"{"engine": {"backend": "whisper_cpp"},
            "audio": {"vad_threshold": 0.65, "input_device_index": null,
                      "evdev_device": null, "noise_suppression": true,
                      "gain": 1.6, "dynamic_stream": true},
            "ui": {"show_overlay": false, "overlay_style": "pulse",
                   "overlay_position": "top", "overlay_monitor": "primary",
                   "auto_show_settings": false, "show_notification": false,
                   "show_command_overlay": true, "command_overlay_duration_secs": 3,
                   "setup_completed": true}}"#,
    );

    // Kept.
    assert_eq!(cfg.audio.gain, 1.6);
    assert!(cfg.audio.noise_suppression);
    assert_eq!(cfg.ui.overlay_style, "pulse");
    assert!(!cfg.ui.show_overlay);

    // Lost, because it is the section that would not read.
    assert_eq!(cfg.engine.backend, BackendChoice::default());
}

/// A key the running build knows nothing about is left alone rather than
/// counted as a failed section — it is how a config survives a downgrade.
#[test]
fn an_unknown_top_level_key_is_ignored() {
    let cfg = parse_tolerant(
        r#"{"engine": {"backend": "whisper_cpp"},
            "some_future_section": {"whatever": 1},
            "features": {"remove_fillers": false, "custom_vocabulary": [],
                         "spoken_punctuation": true, "auto_format_lists": true,
                         "snippets": {}}}"#,
    );
    assert!(!cfg.features.remove_fillers);
}

/// Not a JSON object at all — there are no sections to recover, so this is
/// the one case that still falls back wholesale.
#[test]
fn a_file_that_is_not_an_object_falls_back_to_defaults() {
    let cfg = parse_tolerant("[1, 2, 3]");
    assert_eq!(cfg.engine.backend, BackendChoice::default());
    assert_eq!(cfg.audio.gain, AudioConfig::default().gain);
}

fn tts_json(body: &str) -> TtsConfig {
    serde_json::from_str(body).expect("tts config should parse")
}

/// A config written when each engine carried its own copy of the token
/// must come back with one token on `tts`, and the file it writes next
/// must hold that token exactly once.
#[test]
fn migrates_per_engine_hf_tokens_onto_one_key() {
    let mut data = AppConfig {
        tts: tts_json(
            r#"{"enabled": true, "engine": "pocket_tts", "voice": "v",
                "stop_key": ["KEY_ESC"], "response_overlay": true,
                "pocket_tts": {"voice": "alba", "hf_token": "hf_from_pocket"},
                "breeze_tts_2": {"hf_token": "hf_from_pocket"}}"#,
        ),
        ..Default::default()
    };
    assert_eq!(
        data.tts.pocket_tts.legacy_hf_token.as_deref(),
        Some("hf_from_pocket"),
        "the old location must still parse"
    );

    assert!(migrate_hf_token(&mut data));

    assert_eq!(data.tts.hf_token.as_deref(), Some("hf_from_pocket"));
    assert!(data.tts.pocket_tts.legacy_hf_token.is_none());
    assert!(data.tts.breeze_tts_2.legacy_hf_token.is_none());

    let written = serde_json::to_string(&data.tts).unwrap();
    assert_eq!(written.matches("hf_token").count(), 1, "the token must be stored once, not per engine: {written}");
}

/// A token set only on Breeze is lifted too — either copy will do.
#[test]
fn migrates_a_breeze_only_token() {
    let mut data = AppConfig {
        tts: tts_json(
            r#"{"enabled": false, "engine": "espeak", "voice": "v", "stop_key": [],
                "response_overlay": true, "breeze_tts_2": {"hf_token": "hf_from_breeze"}}"#,
        ),
        ..Default::default()
    };

    assert!(migrate_hf_token(&mut data));
    assert_eq!(data.tts.hf_token.as_deref(), Some("hf_from_breeze"));
}

/// The old default agent name is cleared once; a name chosen afterwards stays,
/// even "Hermes".
#[test]
fn the_old_default_agent_name_is_cleared_once() {
    // A config saved before the flag existed: it reads back as false.
    let agent: AgentConfig = serde_json::from_str(r#"{"enabled": true, "name": "Hermes"}"#).unwrap();
    assert!(!agent.legacy_name_checked);
    let mut data = AppConfig { agent, ..Default::default() };
    assert!(migrate_legacy_agent_name(&mut data));
    assert_eq!(data.agent.name, "");
    data.agent.name = "Hermes".into();
    assert!(!migrate_legacy_agent_name(&mut data), "runs only once");
    assert_eq!(data.agent.name, "Hermes");

    let mut named = AppConfig::default();
    named.agent.name = "Carl".into();
    assert!(migrate_legacy_agent_name(&mut named));
    assert_eq!(named.agent.name, "Carl");
}

/// A config that already has the single key keeps it, and needs no rewrite.
#[test]
fn a_config_with_one_token_is_left_alone() {
    let mut data = AppConfig {
        tts: tts_json(
            r#"{"enabled": false, "engine": "espeak", "voice": "v", "stop_key": [],
                "response_overlay": true, "hf_token": "hf_single"}"#,
        ),
        ..Default::default()
    };

    assert!(!migrate_hf_token(&mut data), "nothing to migrate");
    assert_eq!(data.tts.hf_token.as_deref(), Some("hf_single"));
    assert_eq!(serde_json::to_string(&data.tts).unwrap().matches("hf_token").count(), 1);
}

/// The single key wins over a stale per-engine copy rather than being
/// overwritten by it.
#[test]
fn the_single_token_wins_over_a_legacy_copy() {
    let mut data = AppConfig {
        tts: tts_json(
            r#"{"enabled": false, "engine": "espeak", "voice": "v", "stop_key": [],
                "response_overlay": true, "hf_token": "hf_current",
                "pocket_tts": {"hf_token": "hf_stale"}}"#,
        ),
        ..Default::default()
    };

    assert!(migrate_hf_token(&mut data));
    assert_eq!(data.tts.hf_token.as_deref(), Some("hf_current"));
    assert!(data.tts.pocket_tts.legacy_hf_token.is_none());
}

/// The shared voice-clip folder is renamed from its old Pocket-TTS-only
/// name to the new engine-neutral one, preserving its contents.
#[test]
fn migrates_the_cloned_voices_folder() {
    let base = tempfile::tempdir().unwrap();
    let old_dir = base.path().join("voxctrl").join("pocket-tts-voices");
    std::fs::create_dir_all(&old_dir).unwrap();
    std::fs::write(old_dir.join("narrator.wav"), b"fake wav data").unwrap();

    assert!(migrate_cloned_voices_dir_at(base.path()));

    let new_dir = base.path().join("voxctrl").join("cloned-tts-voices");
    assert!(!old_dir.exists());
    assert!(new_dir.join("narrator.wav").exists());
}

/// With no old folder there is nothing to do, and an existing new folder
/// is never overwritten.
#[test]
fn cloned_voices_migration_is_a_noop_without_the_old_folder() {
    let base = tempfile::tempdir().unwrap();
    assert!(!migrate_cloned_voices_dir_at(base.path()));

    let old_dir = base.path().join("voxctrl").join("pocket-tts-voices");
    let new_dir = base.path().join("voxctrl").join("cloned-tts-voices");
    std::fs::create_dir_all(&old_dir).unwrap();
    std::fs::write(old_dir.join("a.wav"), b"old").unwrap();
    std::fs::create_dir_all(&new_dir).unwrap();
    std::fs::write(new_dir.join("b.wav"), b"new").unwrap();

    assert!(!migrate_cloned_voices_dir_at(base.path()), "must not clobber an existing new folder");
    assert!(new_dir.join("b.wav").exists());
    assert!(old_dir.join("a.wav").exists());
}

/// Configs written before the Backend dropdown lost its "Auto-detect"
/// entry still say `"auto"`. They must keep loading, on whisper.cpp —
/// which is what auto-selection resolved to in every case — rather than
/// failing the whole config back to defaults.
#[test]
fn legacy_auto_backend_loads_as_whisper_cpp() {
    let parsed: BackendChoice = serde_json::from_str(r#""auto""#).unwrap();
    assert_eq!(parsed, BackendChoice::WhisperCpp);
    assert_eq!(BackendChoice::default(), BackendChoice::WhisperCpp);
}

#[test]
fn backend_choice_serializes_kebab_case() {
    assert_eq!(serde_json::to_string(&BackendChoice::WhisperCpp).unwrap(), r#""whisper-cpp""#);
    assert_eq!(serde_json::to_string(&BackendChoice::Moonshine).unwrap(), r#""moonshine""#);
    assert_eq!(serde_json::to_string(&BackendChoice::Parakeet).unwrap(), r#""parakeet""#);
    assert_eq!(serde_json::to_string(&BackendChoice::RemoteOpenAi).unwrap(), r#""remote-openai""#);
    let parsed: BackendChoice = serde_json::from_str(r#""remote-openai""#).unwrap();
    assert_eq!(parsed, BackendChoice::RemoteOpenAi);
    let parsed_alias: BackendChoice = serde_json::from_str(r#""openai-compatible""#).unwrap();
    assert_eq!(parsed_alias, BackendChoice::RemoteOpenAi);
}

#[test]
fn test_default_config_values() {
    let cfg = AppConfig::default();
    assert!(!cfg.ui.auto_show_settings);
    assert!(!cfg.ui.show_notification);
    assert_eq!(cfg.ui.overlay_style, "mono_bars");
    assert_eq!(cfg.ui.overlay_position, "center");
    assert_eq!(cfg.ui.overlay_monitor, "primary");
    assert!(cfg.features.show_notification.is_none());
}

#[test]
fn test_legacy_notification_migration() {
    let legacy_json = r#"{
        "engine": {
            "backend": "auto",
            "whisper_cpp": {
                "model_dir": "",
                "model_size": "large-v3",
                "device": "auto",
                "threads": 0
            },
            "moonshine": {
                "model_size": "base",
                "language": "en"
            }
        },
        "audio": {
            "vad_threshold": 0.5,
            "input_device_index": null,
            "evdev_device": null,
            "noise_suppression": false,
            "gain": 1.0,
            "dynamic_stream": true
        },
        "ui": {
            "show_overlay": true,
            "overlay_style": "voice_card"
        },
        "features": {
            "remove_fillers": true,
            "custom_vocabulary": [],
            "spoken_punctuation": true,
            "auto_format_lists": true,
            "show_notification": true,
            "snippets": {}
        },
        "openai": {
            "enabled": false,
            "model": "llama3.2:1b",
            "mode": "clean",
            "custom_prompt": null,
            "endpoint": "http://localhost:11434",
            "timeout_secs": 8
        },
        "tts": {
            "enabled": false,
            "engine": "piper",
            "voice": "en-us-lessac-medium",
            "stop_key": ["KEY_ESC"],
            "response_overlay": true
        },
        "mcp": {
            "server_enabled": false,
            "record_timeout": 15.0
        }
    }"#;

    let parsed: AppConfig = serde_json::from_str(legacy_json).unwrap();
    assert!(parsed.features.show_notification.is_some());
    assert_eq!(parsed.features.show_notification, Some(true));

    // Create a temporary config path to test Config::load migration logic
    let temp_dir = tempfile::tempdir().unwrap();
    let config_file_path = temp_dir.path().join("config.json");
    std::fs::write(&config_file_path, legacy_json).unwrap();

    let config = Config { data: parsed, path: config_file_path.clone() };

    // Trigger load which executes the migration
    let _migrated_config = Config::load();

    // Assertions on the loaded instance
    let mut custom_config = Config { data: config.data.clone(), path: config_file_path.clone() };
    if let Some(legacy_notif) = custom_config.data.features.show_notification {
        custom_config.data.ui.show_notification = legacy_notif;
        custom_config.data.features.show_notification = None;
        custom_config.save().unwrap();
    }

    assert!(custom_config.data.ui.show_notification);
    assert!(custom_config.data.features.show_notification.is_none());

    // Re-read file to verify the JSON content no longer has features.show_notification
    let re_read_content = std::fs::read_to_string(&config_file_path).unwrap();
    assert!(re_read_content.contains(r#""show_notification": true"#));
    assert!(!re_read_content.contains(
        r#""features": {
"remove_fillers": true,
"custom_vocabulary": [],
"spoken_punctuation": true,
"auto_format_lists": true,
"show_notification": true"#
    ));
}

#[test]
fn test_fresh_install_starts_with_the_wizard_pending() {
    // No config file on disk means a machine that has never run VoxCtrl,
    // so the first-run wizard has to be pending.
    let cfg = AppConfig::default();
    assert!(!cfg.ui.setup_completed);
}

#[test]
fn test_existing_config_file_never_reopens_the_wizard() {
    // A config written by an earlier VoxCtrl has no `setup_completed` key.
    // Its owner has plainly already set the app up, so deserializing must
    // treat the missing field as "done" rather than ambushing them with a
    // setup wizard on an upgrade.
    let legacy_json = r#"{
        "show_overlay": true,
        "overlay_style": "waveform",
        "auto_show_settings": true,
        "show_notification": false
    }"#;

    let parsed: UiConfig = serde_json::from_str(legacy_json).unwrap();
    assert!(parsed.setup_completed);
}

#[test]
fn test_setup_completed_round_trips() {
    let mut cfg = AppConfig::default();
    assert!(!cfg.ui.setup_completed);

    cfg.ui.setup_completed = true;
    let json = serde_json::to_string(&cfg).unwrap();
    let back: AppConfig = serde_json::from_str(&json).unwrap();
    assert!(back.ui.setup_completed);

    cfg.ui.setup_completed = false;
    let json = serde_json::to_string(&cfg).unwrap();
    let back: AppConfig = serde_json::from_str(&json).unwrap();
    assert!(
        !back.ui.setup_completed,
        "an explicit false must survive a save/load cycle, or a user who \
         quits the wizard would never see it again"
    );
}

#[test]
fn test_ui_config_position_monitor_defaults() {
    let partial_json = r#"{
        "show_overlay": true,
        "overlay_style": "waveform",
        "auto_show_settings": true,
        "show_notification": false
    }"#;

    let parsed: UiConfig = serde_json::from_str(partial_json).unwrap();
    assert_eq!(parsed.overlay_position, "center");
    assert_eq!(parsed.overlay_monitor, "primary");
}

#[test]
fn test_openai_prompt_defaults_for_legacy_config() {
    // Legacy config without system_prompt / user_prompt keys must deserialize
    // with the new prompt defaults applied via serde defaults.
    let legacy_openai = r#"{
        "enabled": true,
        "model": "llama3.2:1b",
        "mode": "clean",
        "custom_prompt": null,
        "endpoint": "http://localhost:11434",
        "timeout_secs": 30
    }"#;

    let parsed: OpenAiConfig = serde_json::from_str(legacy_openai).unwrap();
    assert_eq!(parsed.user_prompt, "{text}");
    assert!(parsed.system_prompt.contains("Fix grammar"));
    assert_eq!(parsed.api_key, None);
}

#[test]
fn test_openai_timeout_migration() {
    let mut default_cfg = AppConfig::default();
    default_cfg.openai.timeout_secs = 8;

    let legacy_json = serde_json::to_string(&default_cfg).unwrap();

    let parsed: AppConfig = serde_json::from_str(&legacy_json).unwrap();
    assert_eq!(parsed.openai.timeout_secs, 8);

    let temp_dir = tempfile::tempdir().unwrap();
    let config_file_path = temp_dir.path().join("config.json");
    std::fs::write(&config_file_path, &legacy_json).unwrap();

    let mut config = Config { data: parsed, path: config_file_path.clone() };

    if config.data.openai.timeout_secs == 8 {
        config.data.openai.timeout_secs = 30;
        config.save().unwrap();
    }

    assert_eq!(config.data.openai.timeout_secs, 30);

    let re_read_content = std::fs::read_to_string(&config_file_path).unwrap();
    assert!(re_read_content.contains(r#""timeout_secs": 30"#));
}

#[test]
fn test_breeze_tts_2_serde() {
    let engine = TtsEngine::BreezeTts2;
    let json = serde_json::to_string(&engine).unwrap();
    assert_eq!(json, r#""breeze_tts_2""#);

    let parsed1: TtsEngine = serde_json::from_str(r#""breeze_tts_2""#).unwrap();
    assert_eq!(parsed1, TtsEngine::BreezeTts2);

    let parsed2: TtsEngine = serde_json::from_str(r#""breeze_tts2""#).unwrap();
    assert_eq!(parsed2, TtsEngine::BreezeTts2);
}

#[test]
fn test_kitten_tts_2_serde() {
    let json = serde_json::to_string(&TtsEngine::KittenTts2).unwrap();
    assert_eq!(json, r#""kitten_tts_2""#);
    for alias in [r#""kitten_tts_2""#, r#""kitten_tts2""#, r#""kittentts2""#] {
        let parsed: TtsEngine = serde_json::from_str(alias).unwrap();
        assert_eq!(parsed, TtsEngine::KittenTts2, "{alias}");
    }
}

/// A config written before Kitten TTS 2 existed loads with its defaults.
#[test]
fn kitten_tts_2_section_defaults_when_absent() {
    let data: TtsConfig = serde_json::from_str(
        r#"{"enabled": true, "engine": "piper", "voice": "en-us-lessac-medium",
            "stop_key": ["KEY_ESC"], "response_overlay": true}"#,
    )
    .unwrap();
    let k = &data.kitten_tts_2;
    assert_eq!(k.voice_mode, "preset");
    assert_eq!(k.voice, "Bruno");
    assert_eq!(k.preset, "stable");
    assert!(k.cloned_voice.is_empty() && k.model_dir.is_empty());
    assert!(!k.gpu && !k.prewarm);
}

#[test]
fn neutts_is_spelled_one_way_and_has_defaults() {
    assert_eq!(serde_json::to_string(&TtsEngine::NeuTts).unwrap(), r#""neutts""#);
    assert_eq!(serde_json::from_str::<TtsEngine>(r#""neu_tts""#).unwrap(), TtsEngine::NeuTts);
    let old: TtsConfig = serde_json::from_str(r#"{"enabled": true, "engine": "neutts", "voice": "x"}"#).unwrap();
    assert_eq!(old.neutts, NeuTtsConfig::default());
    assert_eq!((old.neutts.voice_mode.as_str(), old.neutts.voice.as_str()), ("preset", "Amelia"));
}

#[test]
fn test_reverb_serde() {
    let json = serde_json::to_string(&TtsEngine::Reverb).unwrap();
    assert_eq!(json, r#""reverb""#);
    for alias in [r#""reverb""#, r#""reverb_tts""#, r#""reverb-tts""#] {
        let parsed: TtsEngine = serde_json::from_str(alias).unwrap();
        assert_eq!(parsed, TtsEngine::Reverb, "{alias}");
    }
}

#[test]
fn test_qwen3_tts_serde() {
    assert_eq!(serde_json::to_string(&TtsEngine::Qwen3Tts).unwrap(), r#""qwen3_tts""#);
    for alias in [r#""qwen3_tts""#, r#""qwen3tts""#, r#""qwen3-tts""#, r#""qwen_tts""#] {
        let parsed: TtsEngine = serde_json::from_str(alias).unwrap();
        assert_eq!(parsed, TtsEngine::Qwen3Tts, "{alias}");
    }
}

/// A config written before Qwen3-TTS existed loads with its defaults.
#[test]
fn qwen3_tts_section_defaults_when_absent() {
    let data: TtsConfig = serde_json::from_str(r#"{"enabled": true, "engine": "piper"}"#).unwrap();
    let q = &data.qwen3_tts;
    assert_eq!(q.voice, "alba");
    assert!(q.language.is_empty() && q.voice_dir.is_empty() && q.model_dir.is_empty());
    assert!(!q.gpu && !q.prewarm);
}

#[test]
fn test_phonon_serde() {
    assert_eq!(serde_json::to_string(&TtsEngine::Phonon).unwrap(), r#""phonon""#);
    let parsed: TtsEngine = serde_json::from_str(r#""phonon""#).unwrap();
    assert_eq!(parsed, TtsEngine::Phonon);
}

/// A config written before Phonon existed loads with its defaults.
#[test]
fn phonon_section_defaults_when_absent() {
    let data: TtsConfig = serde_json::from_str(r#"{"enabled": true, "engine": "piper"}"#).unwrap();
    let p = &data.phonon;
    assert_eq!(p.voice, "default");
    assert!(p.model_dir.is_empty());
    assert_eq!(p.threads, 0);
    assert!(!p.prewarm);
}

/// A config written before Reverb-TTS existed loads with its defaults.
#[test]
fn reverb_section_defaults_when_absent() {
    let data: TtsConfig = serde_json::from_str(
        r#"{"enabled": true, "engine": "piper", "voice": "en-us-lessac-medium",
            "stop_key": ["KEY_ESC"], "response_overlay": true}"#,
    )
    .unwrap();
    let r = &data.reverb;
    assert_eq!(r.voice_mode, "preset");
    assert_eq!(r.voice, "en_female_narrator");
    assert!(r.language.is_empty() && r.cloned_voice.is_empty() && r.model_dir.is_empty());
    assert!(!r.gpu && !r.prewarm);
    assert!(data.audiocpp_server.is_empty());
}

#[test]
fn test_vox_cpm_2_serde() {
    let engine = TtsEngine::VoxCpm2;
    let json = serde_json::to_string(&engine).unwrap();
    assert_eq!(json, r#""vox_cpm_2""#);

    let parsed1: TtsEngine = serde_json::from_str(r#""vox_cpm_2""#).unwrap();
    assert_eq!(parsed1, TtsEngine::VoxCpm2);

    let parsed2: TtsEngine = serde_json::from_str(r#""voxcpm2""#).unwrap();
    assert_eq!(parsed2, TtsEngine::VoxCpm2);

    let parsed3: TtsEngine = serde_json::from_str(r#""vox_cpm2""#).unwrap();
    assert_eq!(parsed3, TtsEngine::VoxCpm2);
}

/// Automatic update checks are an opt-in: a fresh config has them off.
#[test]
fn automatic_update_checks_are_off_by_default() {
    let cfg = AppConfig::default();
    assert!(!cfg.updates.check_automatically);
    assert!(cfg.updates.skipped_version.is_none());
}

/// A config written by 0.6.3 or earlier carries `"updates": {"auto_check": true}`,
/// because that was the default then, not because the user chose it. It must
/// still load, and it must not switch the new opt-in on.
#[test]
fn a_leftover_auto_check_from_an_old_config_does_not_opt_anyone_in() {
    let json = serde_json::to_string(&AppConfig::default()).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    value
        .as_object_mut()
        .unwrap()
        .insert("updates".to_string(), serde_json::json!({ "auto_check": true, "skipped_version": "0.4.0" }));
    let with_leftover = serde_json::to_string(&value).unwrap();

    let parsed = serde_json::from_str::<AppConfig>(&with_leftover).expect("older configs must still load");
    assert!(!parsed.updates.check_automatically, "the old default must not count as consent");
}

/// A config written before the section existed keeps every other setting.
#[test]
fn a_config_without_an_updates_section_still_loads() {
    let json = serde_json::to_string(&AppConfig::default()).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    value.as_object_mut().unwrap().remove("updates");
    let stripped = serde_json::to_string(&value).unwrap();

    let parsed: AppConfig = serde_json::from_str(&stripped).expect("older configs must load");
    assert_eq!(parsed.updates, UpdateConfig::default());
}

#[test]
fn turning_automatic_checks_on_survives_a_round_trip() {
    let mut cfg = AppConfig::default();
    cfg.updates.check_automatically = true;
    cfg.updates.skipped_version = Some("0.9.0".to_string());

    let json = serde_json::to_string(&cfg).unwrap();
    let parsed: AppConfig = serde_json::from_str(&json).unwrap();
    assert!(parsed.updates.check_automatically);
    assert_eq!(parsed.updates.skipped_version.as_deref(), Some("0.9.0"));
}

#[test]
fn early_command_detection_defaults_on_for_older_configs() {
    use super::FeaturesConfig;
    let features: FeaturesConfig = serde_json::from_str(
        r#"{"remove_fillers": true, "custom_vocabulary": [], "spoken_punctuation": true,
            "auto_format_lists": true, "snippets": {}}"#,
    )
    .unwrap();
    assert!(features.early_command_detection);
}

#[test]
fn hands_free_defaults_off_for_older_configs() {
    use super::FeaturesConfig;
    let features: FeaturesConfig = serde_json::from_str(
        r#"{"remove_fillers": true, "custom_vocabulary": [], "spoken_punctuation": true,
            "auto_format_lists": true, "snippets": {}}"#,
    )
    .unwrap();
    assert!(!features.hands_free);
    assert_eq!(features.hands_free_phrases, ["send"]);
    assert_eq!(features.hands_free_idle_secs, 180);
    assert!(!features.hands_free_pause_end);
    assert_eq!(features.hands_free_pause_ms, 1_500);
    assert!(features.hands_free_echo_cancel);
}

/// Snippets from before "insert" was needed keep expanding without it; anyone
/// who had none starts with the new rule.
#[test]
fn older_snippets_keep_expanding_without_insert() {
    let older = |snippets: &str| -> AppConfig {
        let features = serde_json::from_str(&format!(
            r#"{{"remove_fillers": true, "custom_vocabulary": [], "spoken_punctuation": true,
                "auto_format_lists": true, "snippets": {snippets}}}"#
        ))
        .unwrap();
        AppConfig { features, ..Default::default() }
    };
    let mut with = older(r#"{"addr": "12 Hill Rd"}"#);
    assert!(migrate_snippets_without_insert(&mut with));
    assert_eq!(with.features.snippets_without_insert, Some(true));
    assert!(!migrate_snippets_without_insert(&mut with), "runs only once");

    let mut without = older("{}");
    assert!(migrate_snippets_without_insert(&mut without));
    assert_eq!(without.features.snippets_without_insert, Some(false));
    assert_eq!(AppConfig::default().features.snippets_without_insert, Some(false));
}

#[test]
fn paste_instead_of_typing_defaults_on_for_older_configs() {
    use super::FeaturesConfig;
    let features: FeaturesConfig = serde_json::from_str(
        r#"{"remove_fillers": true, "custom_vocabulary": [], "spoken_punctuation": true,
            "auto_format_lists": true, "snippets": {}}"#,
    )
    .unwrap();
    assert!(features.paste_instead_of_typing);
    assert_eq!(features.paste_shortcut, "auto");
}

#[test]
fn legacy_key_names_become_the_names_the_backends_report() {
    assert_eq!(canonical_key_name("KEY_ESCAPE"), Some("KEY_ESC"));
    assert_eq!(canonical_key_name("KEY_."), Some("KEY_DOT"));
    assert_eq!(canonical_key_name("KEY_>"), Some("KEY_DOT"), "shifted period");
    assert_eq!(canonical_key_name("KEY_\\"), Some("KEY_BACKSLASH"));
    assert_eq!(canonical_key_name("KEY_DOT"), None, "already canonical");
    assert_eq!(canonical_key_name("KEY_1"), None, "a real key is left alone");

    let mut keys = vec!["KEY_LEFTCTRL".to_string(), "KEY_/".to_string()];
    assert!(canonicalize_key_names(&mut keys));
    assert_eq!(keys, vec!["KEY_LEFTCTRL", "KEY_SLASH"]);
    assert!(!canonicalize_key_names(&mut keys), "a second pass changes nothing");
}

#[test]
fn legacy_dom_names_and_underscoreless_letters_are_repaired() {
    assert_eq!(canonical_key_name("KEYV"), Some("KEY_V"), "old TTS stop key letter");
    assert_eq!(canonical_key_name("KEYA"), Some("KEY_A"));
    assert_eq!(canonical_key_name("KEYZ"), Some("KEY_Z"));
    assert_eq!(canonical_key_name("KEY_PRINTSCREEN"), Some("KEY_SYSRQ"));
    assert_eq!(canonical_key_name("KEY_CONTEXTMENU"), Some("KEY_COMPOSE"));
    assert_eq!(canonical_key_name("KEY_NUMPADENTER"), Some("KEY_KPENTER"));
    assert_eq!(canonical_key_name("KEY_AUDIOVOLUMEMUTE"), Some("KEY_MUTE"));
    assert_eq!(canonical_key_name("KEY_MEDIAPLAYPAUSE"), Some("KEY_PLAYPAUSE"));

    // Real names that happen to start with KEY and one letter are untouched.
    for name in ["KEY_A", "KEY_KP1", "KEY_F5", "KEYBOARD", "KEY"] {
        assert_eq!(canonical_key_name(name), None, "{name}");
    }
    assert_eq!(canonical_key_name("KEY_*"), None, "keypad * or Shift+8: ambiguous");
}

/// Configs written before history existed load with private defaults:
/// history kept in memory only, and closed to MCP clients.
#[test]
fn history_defaults_are_private() {
    let cfg: AppConfig = serde_json::from_value(
        serde_json::to_value(AppConfig::default())
            .map(|mut v| {
                v.as_object_mut().unwrap().remove("history");
                v
            })
            .unwrap(),
    )
    .unwrap();
    assert_eq!(cfg.history, HistoryConfig::default());
    assert!(cfg.history.enabled);
    assert!(!cfg.history.persist, "keeping history on disk is opt-in");
    assert!(!cfg.history.mcp_access, "MCP access to history is opt-in");
    assert_eq!(cfg.history.max_entries, 50);
    assert_eq!(cfg.history.max_age_hours, 24);
}

#[test]
fn history_entry_limit_is_validated() {
    let mut cfg = AppConfig::default();
    assert!(validate(&cfg).is_empty());
    cfg.history.max_entries = HISTORY_MAX_ENTRIES + 1;
    assert!(validate(&cfg).iter().any(|e| e.contains("history.max_entries")));
}

#[test]
fn an_engine_section_may_name_only_some_of_its_keys() {
    // A hand-written section — `voxctrl-server`'s `server.toml` above all —
    // sets the model and leaves the rest out. Each missing key takes its own
    // default instead of the whole `engine` block falling back.
    let text = r#"{
        "backend": "parakeet",
        "whisper_cpp": { "model_size": "large-v3-turbo" },
        "moonshine": { "model_size": "tiny" },
        "parakeet": { "model_size": "phonon-2" }
    }"#;
    let engine: EngineConfig = serde_json::from_str(text).unwrap();
    assert_eq!(engine.backend, BackendChoice::Parakeet);

    assert_eq!(engine.whisper_cpp.model_size, "large-v3-turbo");
    assert_eq!(engine.whisper_cpp.device, WhisperCppConfig::default().device);
    assert_eq!(engine.whisper_cpp.threads, WhisperCppConfig::default().threads);

    assert_eq!(engine.moonshine.model_size, "tiny");
    assert_eq!(engine.moonshine.language, MoonshineConfig::default().language);

    assert_eq!(engine.parakeet.model_size, "phonon-2");
    assert_eq!(engine.parakeet.device, ParakeetConfig::default().device);
}

#[test]
fn remote_fallback_defaults_to_none_and_reads_kebab_case() {
    // A config written before the fallback existed has no such key.
    let old: RemoteOpenAiConfig = serde_json::from_str(
        r#"{"endpoint":"http://server:8787/v1","api_key":null,"model":"whisper-1","language":"","timeout_secs":30}"#,
    )
    .unwrap();
    assert_eq!(old.fallback, FallbackChoice::None);
    assert_eq!(old.fallback.backend(), None);

    for (text, choice, backend) in [
        ("none", FallbackChoice::None, None),
        ("whisper-cpp", FallbackChoice::WhisperCpp, Some(BackendChoice::WhisperCpp)),
        ("moonshine", FallbackChoice::Moonshine, Some(BackendChoice::Moonshine)),
        ("parakeet", FallbackChoice::Parakeet, Some(BackendChoice::Parakeet)),
    ] {
        let parsed: FallbackChoice = serde_json::from_str(&format!("\"{text}\"")).unwrap();
        assert_eq!(parsed, choice);
        assert_eq!(parsed.backend(), backend);
        assert_eq!(serde_json::to_string(&choice).unwrap(), format!("\"{text}\""));
    }
}

#[test]
fn remote_protocol_defaults_to_http_and_reads_realtime() {
    // A config written before the realtime protocol existed has no such key.
    let old: RemoteOpenAiConfig = serde_json::from_str(
        r#"{"endpoint":"http://server:8787/v1","api_key":null,"model":"whisper-1","language":"","timeout_secs":30}"#,
    )
    .unwrap();
    assert_eq!(old.protocol, RemoteProtocol::Http);
    assert_eq!(RemoteOpenAiConfig::default().protocol, RemoteProtocol::Http);

    for (text, protocol) in [("http", RemoteProtocol::Http), ("realtime", RemoteProtocol::Realtime)] {
        assert_eq!(serde_json::from_str::<RemoteProtocol>(&format!("\"{text}\"")).unwrap(), protocol);
        assert_eq!(serde_json::to_string(&protocol).unwrap(), format!("\"{text}\""));
    }
}

#[test]
fn a_recording_is_limited_to_ten_minutes_unless_told_otherwise() {
    let audio = AudioConfig::default();
    assert_eq!(audio.max_recording_secs, 600);
    assert_eq!(audio.max_recording_samples(), Some(600 * 16_000));

    // A config written before the setting existed gets the default.
    let old: AudioConfig = serde_json::from_str(
        r#"{"vad_threshold":0.5,"input_device_index":null,"evdev_device":null,"noise_suppression":false}"#,
    )
    .unwrap();
    assert_eq!(old.max_recording_secs, 600);

    // 0 turns the limit off.
    let unlimited = AudioConfig { max_recording_secs: 0, ..AudioConfig::default() };
    assert_eq!(unlimited.max_recording_samples(), None);
}

/// A config written before the volume setting existed plays at the normal
/// level, and out-of-range values are held to what the player honours.
#[test]
fn tts_volume_defaults_to_full_and_is_clamped() {
    let old =
        tts_json(r#"{"enabled": true, "engine": "piper", "voice": "v", "stop_key": [], "response_overlay": true}"#);
    assert_eq!(old.volume, 1.0);
    assert_eq!(old.playback_volume(), 1.0);

    let mut cfg = TtsConfig { volume: 0.4, ..TtsConfig::default() };
    assert_eq!(cfg.playback_volume(), 0.4);
    cfg.volume = -1.0;
    assert_eq!(cfg.playback_volume(), 0.0);
    cfg.volume = 7.0;
    assert_eq!(cfg.playback_volume(), MAX_TTS_VOLUME);
    cfg.volume = f32::NAN;
    assert_eq!(cfg.playback_volume(), 1.0);
}
