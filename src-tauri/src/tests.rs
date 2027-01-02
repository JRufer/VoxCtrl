use crate::state::AppState;
use crate::window::setup_blocker;
use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::Arc;
use tokio::sync::Mutex;
use voxctrl_config::Config;
use voxctrl_routing::OutputTargetRouter;

#[test]
fn test_startup_error_layer_privacy_and_levels() {
    use std::io::Read;
    use tracing_subscriber::prelude::*;

    let temp_dir = tempfile::tempdir().unwrap();
    let log_path = temp_dir.path().join("test_startup_errors.log");

    let layer = crate::startup_log::StartupErrorLayer::new(log_path.clone()).unwrap();
    let subscriber = tracing_subscriber::registry().with(layer);

    crate::startup_log::STARTUP_COMPLETE.store(false, std::sync::atomic::Ordering::SeqCst);

    tracing::subscriber::with_default(subscriber, || {
        // 1. Startup INFO log (should be written)
        tracing::info!("System startup: device init");

        // 2. Transcription text (should be blocked by privacy filters)
        tracing::info!("Received transcription: Hello user");

        // 3. Spoken text warn (should be blocked by privacy filters)
        tracing::warn!("Failed to speak the text: Hello user");

        // 4. OpenAI payload error (should be blocked by privacy filters)
        tracing::error!("OpenAI request payload: test prompt");

        // Transition to post-startup
        crate::startup_log::STARTUP_COMPLETE.store(true, std::sync::atomic::Ordering::SeqCst);

        // 5. Post-startup INFO log (should be ignored by level filter)
        tracing::info!("Normal runtime info log");

        // 6. Post-startup ERROR log (should be written)
        tracing::error!("System audio device connection lost");
    });

    // Read file contents
    let mut file = std::fs::File::open(log_path).unwrap();
    let mut content = String::new();
    file.read_to_string(&mut content).unwrap();

    // Assertions
    assert!(content.contains("System startup: device init"));
    assert!(content.contains("System audio device connection lost"));

    assert!(!content.contains("Hello user"));
    assert!(!content.contains("Normal runtime info log"));
    assert!(!content.contains("OpenAI"));
}

pub(crate) fn make_test_state() -> AppState {
    let (audio_tx, _) = crossbeam_channel::bounded(1);
    let (audio_wake, _) = crossbeam_channel::bounded(1);
    let (overlay_tx, _) = crossbeam_channel::unbounded();
    let (inference_config_tx, _) = crossbeam_channel::unbounded();
    AppState {
        config: Arc::new(Mutex::new(Config::load())),
        router: Arc::new(OutputTargetRouter::new(Vec::new())),
        recording: Arc::new(AtomicBool::new(false)),
        processing: Arc::new(AtomicBool::new(false)),
        interim_in_flight: Arc::new(AtomicBool::new(false)),
        live_text_wanted: Arc::new(AtomicBool::new(false)),
        live_text_capable: Arc::new(AtomicBool::new(true)),
        live_session: Arc::new(std::sync::Mutex::new(crate::live_text::LiveSession::default())),
        last_interim_ms: Arc::new(std::sync::atomic::AtomicU32::new(0)),
        focused_app: Arc::new(std::sync::Mutex::new((0, None))),
        interim_for_commands: Arc::new(AtomicBool::new(false)),
        interim_from_start: Arc::new(AtomicBool::new(true)),
        speaking: Arc::new(AtomicBool::new(false)),
        overlay_enabled: Arc::new(AtomicBool::new(true)),
        mcp_recording: Arc::new(AtomicBool::new(false)),
        hands_free: Arc::new(crate::hands_free::Shared::default()),
        speech_feed: Arc::new(voxctrl_mcp::SpeechFeed::new()),
        speech_feed_on: Arc::new(AtomicBool::new(false)),
        mcp_enabled: Arc::new(AtomicBool::new(false)),
        command_overlay: Arc::new(std::sync::Mutex::new(None)),
        released_at: Arc::new(std::sync::Mutex::new(None)),
        hotkeys_inhibited: Arc::new(AtomicBool::new(false)),
        audio_ready: Arc::new(AtomicBool::new(false)),
        dynamic_stream: Arc::new(AtomicBool::new(false)),
        noise_suppression: Arc::new(AtomicBool::new(false)),
        monitoring: Arc::new(AtomicBool::new(false)),
        input_device_index: Arc::new(AtomicU32::new(u32::MAX)),
        gain: Arc::new(AtomicU32::new(1.0f32.to_bits())),
        word_count: Arc::new(AtomicU32::new(0)),
        last_text: Arc::new(Mutex::new(String::new())),
        last_text_version: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        active_target: Arc::new(Mutex::new("default".to_string())),
        active_binding_label: Arc::new(Mutex::new("Focused Window".to_string())),
        active_binding_id: Arc::new(Mutex::new(String::new())),
        targets: Arc::new(Mutex::new(Vec::new())),
        targets_version: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        bindings: Arc::new(Mutex::new(Vec::new())),
        audio_tx,
        audio_wake,
        inference_config_tx,
        overlay_tx,
        tts_handle: Arc::new(Mutex::new(None)),
        active_fifos: Arc::new(Mutex::new(std::collections::HashSet::new())),
        stop_key_held: Arc::new(AtomicBool::new(false)),
        speaking_tx: Arc::new(std::sync::OnceLock::new()),
        hotkey_reloader: Arc::new(Mutex::new(None)),
        hotkey_gesture_tx: Arc::new(Mutex::new(None)),
        hotkey_health: Arc::new(voxctrl_hotkeys::ListenerHealth::default()),
        pending_update: Arc::new(Mutex::new(None)),
        updating: Arc::new(AtomicBool::new(false)),
        history: Arc::new(crate::history::HistoryService::new(
            std::env::temp_dir().join("voxctrl-test-history-never-written.bin"),
            Box::new(voxctrl_history::keys::MemoryKeyStore::default()),
        )),
        agent: Arc::new(crate::agent::AgentService::default()),
        notes: Arc::new(crate::notes::NotesService::new(
            std::env::temp_dir().join("voxctrl-test-notes-never-written"),
            crossbeam_channel::unbounded().0,
        )),
    }
}

#[tokio::test]
async fn starting_dictation_interrupts_a_spoken_response() {
    // Talking over a response means interrupting it, not being talked over —
    // and capturing while the speakers are still going feeds VoxCtrl's own
    // voice back into the microphone. Every path that starts dictation goes
    // through `begin_recording` for that reason; with no engine attached it
    // still has to start the capture rather than fail.
    let state = make_test_state();
    assert!(state.tts_handle.lock().await.is_none());

    state.begin_recording().await;

    assert!(state.is_recording());
}

#[tokio::test]
async fn test_app_state_initial_values() {
    let state = make_test_state();
    assert!(!state.is_recording());
    assert!(!state.is_speaking());
    assert_eq!(state.total_words(), 0);
    assert_eq!(*state.active_target.lock().await, "default");
}

/// Two "Update and restart" clicks must not start two downloads over the same
/// file. The guard is a compare-and-swap, so the second caller is turned away
/// rather than joining in.
#[tokio::test]
async fn only_one_update_can_run_at_a_time() {
    let state = make_test_state();
    assert!(!state.is_updating());

    assert!(state.begin_update(), "the first caller takes the update");
    assert!(state.is_updating());
    assert!(!state.begin_update(), "a second caller must be refused");

    state.end_update();
    assert!(!state.is_updating());
    assert!(state.begin_update(), "a finished update frees the guard");
}

#[tokio::test]
async fn test_app_state_words_increment() {
    let state = make_test_state();
    state.increment_words(15);
    assert_eq!(state.total_words(), 15);
    state.increment_words(10);
    assert_eq!(state.total_words(), 25);
}

#[tokio::test]
async fn test_sequential_multi_target_delivery() {
    use voxctrl_routing::models::{DeliveryType, OutputTarget};

    let temp_dir = std::env::temp_dir();
    let path_a = temp_dir.join("voxctrl_test_target_a.log").to_string_lossy().to_string();
    let path_b = temp_dir.join("voxctrl_test_target_b.log").to_string_lossy().to_string();

    let _ = std::fs::remove_file(&path_a);
    let _ = std::fs::remove_file(&path_b);

    let target_a = OutputTarget {
        id: "target_a".into(),
        label: "Target A".into(),
        delivery: DeliveryType::File,
        also_say: Vec::new(),
        words: voxctrl_routing::SpokenWords::default(),
        open: None,
        keys: None,
        system_action: None,
        question: None,
        answer_mode: "both".into(),
        steps: Vec::new(),
        command: None,
        pipe_path: None,
        socket_host: None,
        socket_port: None,
        socket_unix: None,
        file_path: Some(path_a.clone()),
        file_prefix: "".into(),
        file_timestamp_format: voxctrl_routing::default_file_timestamp_format(),
        file_timestamp: false,
        file_mode: "append".into(),
        dbus_signal: None,
        http_url: None,
        http_method: "POST".into(),
        http_headers: None,
        http_json_template: None,
        webhook_url: None,
        webhook_secret: None,
        webhook_json_template: None,
        mcp_path: None,
        mcp_tool: None,
        mcp_args: None,
        chat_provider: "openai".into(),
        chat_url: None,
        chat_model: None,
        chat_api_key: None,
        chat_system_prompt: None,
        chat_max_history: 20,
        chat_timeout_secs: 120,
        chat_reply_mode: "speak".into(),
        chat_reset_phrase: None,
        processing: Default::default(),
        response_pipe: None,
        strip_newlines: false,
        skip_history: false,
    };

    let target_b = OutputTarget {
        id: "target_b".into(),
        label: "Target B".into(),
        delivery: DeliveryType::File,
        also_say: Vec::new(),
        words: voxctrl_routing::SpokenWords::default(),
        open: None,
        keys: None,
        system_action: None,
        question: None,
        answer_mode: "both".into(),
        steps: Vec::new(),
        command: None,
        pipe_path: None,
        socket_host: None,
        socket_port: None,
        socket_unix: None,
        file_path: Some(path_b.clone()),
        file_prefix: "".into(),
        file_timestamp_format: voxctrl_routing::default_file_timestamp_format(),
        file_timestamp: false,
        file_mode: "append".into(),
        dbus_signal: None,
        http_url: None,
        http_method: "POST".into(),
        http_headers: None,
        http_json_template: None,
        webhook_url: None,
        webhook_secret: None,
        webhook_json_template: None,
        mcp_path: None,
        mcp_tool: None,
        mcp_args: None,
        chat_provider: "openai".into(),
        chat_url: None,
        chat_model: None,
        chat_api_key: None,
        chat_system_prompt: None,
        chat_max_history: 20,
        chat_timeout_secs: 120,
        chat_reply_mode: "speak".into(),
        chat_reset_phrase: None,
        processing: Default::default(),
        response_pipe: None,
        strip_newlines: false,
        skip_history: false,
    };

    let targets = vec![target_a, target_b];

    let router = Arc::new(OutputTargetRouter::new(targets));
    let text = "Sequential delivery text".to_string();
    let target_ids = vec!["target_a".to_string(), "target_b".to_string()];

    let mut results = Vec::new();
    for tid in target_ids {
        let res = router.deliver(&tid, &text).await;
        results.push(res);
    }

    assert_eq!(results.len(), 2);
    for res in results {
        assert!(res.success, "Delivery failed: {:?}", res.error);
    }

    // Sleep a tiny bit to let OS write flush
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let content_a = std::fs::read_to_string(&path_a).unwrap_or_default();
    let content_b = std::fs::read_to_string(&path_b).unwrap_or_default();
    assert!(content_a.contains("Sequential delivery text"));
    assert!(content_b.contains("Sequential delivery text"));

    let _ = std::fs::remove_file(&path_a);
    let _ = std::fs::remove_file(&path_b);
}

#[test]
fn bare_modifier_shortcuts_are_refused_on_the_portal() {
    // The case the settings recorder has to catch. A lone Super reads as a
    // perfectly good hotkey to a user and no desktop can bind it, so the
    // rejection has to name the rule and say what to press instead.
    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);
    health.set_backend(voxctrl_hotkeys::Backend::Portal);

    let check = crate::commands::check_hotkey_keys_with(&["KEY_LEFTMETA".to_string()], &health);
    assert!(!check.accepted);
    assert!(check.enforced);
    assert_eq!(check.problem.as_deref(), Some("modifiers_only"));
    let message = check.message.expect("a rejection must explain itself");
    assert!(message.contains("regular key"), "{message}");
    assert!(
        message.contains("Super+Space") || message.contains("Ctrl+Alt"),
        "the user needs an example of what does work: {message}"
    );
}

#[test]
fn a_valid_combination_reports_what_the_desktop_will_bind() {
    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);
    health.set_backend(voxctrl_hotkeys::Backend::Portal);

    let check =
        crate::commands::check_hotkey_keys_with(&["KEY_LEFTMETA".to_string(), "KEY_SPACE".to_string()], &health);
    assert!(check.accepted);
    assert_eq!(check.accelerator.as_deref(), Some("LOGO+space"));
    assert!(check.problem.is_none());
}

#[test]
fn bare_modifiers_are_allowed_where_voxctrl_watches_the_keyboard() {
    // On the evdev fallback a lone Super genuinely works. Refusing it there
    // would break a working setup to satisfy a constraint that does not
    // apply — but it is still worth telling the user it is fragile.
    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);
    health.set_backend(voxctrl_hotkeys::Backend::Evdev);
    health.set_keyboards_open(1);

    let check = crate::commands::check_hotkey_keys_with(&["KEY_LEFTMETA".to_string()], &health);
    assert!(check.accepted, "this combination works on this machine");
    assert!(!check.enforced);
    assert_eq!(check.problem.as_deref(), Some("modifiers_only"));
    assert!(check.message.expect("an advisory still needs wording").contains("stop working"));
}

/// The stop-key arbiter, end to end: the grab is taken when playback starts and
/// given back once it stops.
///
/// Multi-threaded on purpose — the assertions block on the reloader channel,
/// which on a current-thread runtime would starve the very task under test.
#[tokio::test(flavor = "multi_thread")]
async fn the_stop_key_is_taken_for_playback_and_given_back_after() {
    use std::time::Duration;

    let state = Arc::new(make_test_state());
    // The desktop owns the grab here, so a standing Escape registration would
    // take the key from every other app: this is the case the arbiter exists for.
    state.hotkey_health.set_supported(true);
    state.hotkey_health.set_backend(voxctrl_hotkeys::Backend::Portal);
    {
        let mut cfg = state.config.lock().await;
        cfg.data.tts.stop_key = vec!["KEY_ESC".to_string()];
    }
    let (reloader_tx, reloader_rx) = crossbeam_channel::unbounded();
    {
        let mut reloader = state.hotkey_reloader.lock().await;
        *reloader = Some(reloader_tx);
    }

    crate::stop_key::spawn(state.clone());

    let has_stop_key =
        |bindings: &[voxctrl_routing::HotkeyBinding]| bindings.iter().any(|b| b.id == crate::stop_key::STOP_BINDING_ID);

    // Nothing is speaking, so nothing should be registered yet.
    assert!(
        reloader_rx.recv_timeout(Duration::from_millis(750)).is_err(),
        "the listener must not be reloaded while there is nothing to arm"
    );
    assert!(!state.stop_key_held.load(std::sync::atomic::Ordering::SeqCst));

    state.set_speaking(true);
    let armed = reloader_rx.recv_timeout(Duration::from_secs(3)).expect("playback must arm the stop key");
    assert!(has_stop_key(&armed), "Escape has to reach VoxCtrl while it speaks");
    assert!(state.stop_key_held.load(std::sync::atomic::Ordering::SeqCst));

    state.set_speaking(false);
    let released =
        reloader_rx.recv_timeout(Duration::from_secs(8)).expect("the key must be given back once playback ends");
    assert!(!has_stop_key(&released), "with playback over, Escape belongs to whatever the user is looking at");
    assert!(!state.stop_key_held.load(std::sync::atomic::Ordering::SeqCst));
}

#[test]
fn a_standing_binding_on_bare_escape_warns_what_it_costs() {
    // Bound as a dictation hotkey, Escape is registered for as long as VoxCtrl
    // runs, and where the compositor owns the grab that means no other app ever
    // sees it. The user may still want it, so this is advice rather than a
    // refusal — but it has to name the cost, and say that the TTS stop key does
    // not pay it.
    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);
    health.set_backend(voxctrl_hotkeys::Backend::Portal);

    let check = crate::commands::check_hotkey_keys_with(&["KEY_ESC".to_string()], &health);
    assert!(check.accepted, "it works; the user decides whether to pay for it");
    assert!(!check.enforced);
    assert_eq!(check.problem.as_deref(), Some("reserved_key"));
    assert_eq!(check.accelerator.as_deref(), Some("Escape"));
    let message = check.message.expect("an advisory needs wording");
    assert!(message.contains("Ctrl+Escape"), "{message}");
    assert!(
        message.contains("stop key"),
        "the stop key is the one place Escape is safe, and the user is looking at \
         exactly that question: {message}"
    );
}

#[test]
fn bare_escape_is_unremarkable_where_voxctrl_watches_the_keyboard() {
    // X11 raw events, evdev and the Windows hook grab nothing — every app still
    // receives Escape — so there is no cost to warn about on any of them.
    for backend in
        [voxctrl_hotkeys::Backend::X11, voxctrl_hotkeys::Backend::Evdev, voxctrl_hotkeys::Backend::WindowsHook]
    {
        let health = voxctrl_hotkeys::ListenerHealth::default();
        health.set_supported(true);
        health.set_backend(backend);
        health.set_keyboards_open(1);

        let check = crate::commands::check_hotkey_keys_with(&["KEY_ESC".to_string()], &health);
        assert!(check.accepted, "{backend:?}");
        assert!(check.problem.is_none(), "nothing is grabbed on {backend:?}");
        assert!(check.message.is_none(), "{backend:?}");
    }
}

#[test]
fn escape_with_a_modifier_is_accepted_everywhere() {
    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);
    health.set_backend(voxctrl_hotkeys::Backend::Portal);

    let check = crate::commands::check_hotkey_keys_with(&["KEY_LEFTCTRL".to_string(), "KEY_ESC".to_string()], &health);
    assert!(check.accepted);
    assert_eq!(check.accelerator.as_deref(), Some("CTRL+Escape"));
    assert!(check.problem.is_none());
}

#[test]
fn two_regular_keys_are_refused_with_their_own_reason() {
    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);
    health.set_backend(voxctrl_hotkeys::Backend::Portal);

    let check = crate::commands::check_hotkey_keys_with(&["KEY_A".to_string(), "KEY_B".to_string()], &health);
    assert!(!check.accepted);
    assert_eq!(check.problem.as_deref(), Some("multiple_keys"));
}

#[test]
fn validation_is_enforced_before_the_backend_has_answered() {
    // The portal is the default path, so an unfinished handshake must not
    // be a window in which an unbindable shortcut can be saved.
    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);
    assert_eq!(health.backend(), voxctrl_hotkeys::Backend::Starting);

    let check = crate::commands::check_hotkey_keys_with(&["KEY_LEFTMETA".to_string()], &health);
    assert!(!check.accepted);
    assert!(check.enforced);
}

#[test]
fn hotkey_status_reports_the_portal_as_active_and_private() {
    let _lock = crate::test_utils::get_env_lock().lock().unwrap();
    // The state the app is built for: the compositor owns the keys and
    // VoxCtrl has no access to input devices at all.
    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);
    health.set_backend(voxctrl_hotkeys::Backend::Portal);

    let res = crate::commands::hotkey_status(&health);
    assert_eq!(res.backend, "portal");
    assert!(res.is_active);
    assert!(res.is_private);
    assert!(!res.needs_attention);
    assert_eq!(res.devices_readable, 0, "the portal path must not probe input devices at all");
    assert!(!res.detail.is_empty(), "every state needs an explanation");
}

#[test]
fn hotkey_status_marks_the_evdev_fallback_as_not_private() {
    let _lock = crate::test_utils::get_env_lock().lock().unwrap();
    // It works, but every keystroke on the machine passes through VoxCtrl,
    // and the user is entitled to know that.
    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);
    health.set_portal_error("no such interface".to_string());
    health.set_backend(voxctrl_hotkeys::Backend::Evdev);
    health.set_keyboards_open(1);

    let res = crate::commands::hotkey_status(&health);
    assert_eq!(res.backend, "evdev");
    assert!(res.is_active);
    assert!(!res.is_private);
    assert!(!res.needs_attention, "shortcuts do work in this state");
    assert!(res.portal_error.is_some());
}

#[test]
fn hotkey_status_flags_an_elevated_foreground_window() {
    // Task Manager, an elevated terminal, a UAC prompt: the hook stays
    // installed and healthy, but UIPI blinds it while such a window has
    // focus. Without this, the payload would say "active" the whole time.
    let _lock = crate::test_utils::get_env_lock().lock().unwrap();
    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);
    health.set_backend(voxctrl_hotkeys::Backend::WindowsHook);
    health.set_elevated_window_focused(true);

    let res = crate::commands::hotkey_status(&health);
    assert_eq!(res.backend, "windows_hook");
    assert!(res.elevated_window_focused);
    assert!(!res.is_active);
    assert!(res.needs_attention);
    assert!(res.detail.to_lowercase().contains("administrator"), "{}", res.detail);
}

#[test]
fn hotkey_status_flags_kde_for_the_manual_enable_bug() {
    // xdg-desktop-portal-kde registers shortcuts disabled and gives VoxCtrl
    // no way to see that — this is the standing warning that fills the gap,
    // scoped to the one desktop the bug is confirmed on (bugs.kde.org
    // #483639) so it does not cry wolf where binding really is instant.
    let _lock = crate::test_utils::get_env_lock().lock().unwrap();
    std::env::set_var("XDG_CURRENT_DESKTOP", "KDE");

    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);
    health.set_backend(voxctrl_hotkeys::Backend::Portal);

    let res = crate::commands::hotkey_status(&health);
    assert!(res.needs_manual_enable);
    let hint = res.manual_enable_hint.expect("must explain the fix");
    assert!(hint.contains("Apply"), "{hint}");
    assert!(hint.contains("483639"), "{hint}");

    std::env::remove_var("XDG_CURRENT_DESKTOP");
}

#[test]
fn hotkey_status_does_not_flag_desktops_without_the_bug() {
    let _lock = crate::test_utils::get_env_lock().lock().unwrap();
    std::env::set_var("XDG_CURRENT_DESKTOP", "GNOME");
    std::env::remove_var("KDE_FULL_SESSION");

    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);
    health.set_backend(voxctrl_hotkeys::Backend::Portal);

    let res = crate::commands::hotkey_status(&health);
    assert!(!res.needs_manual_enable);
    assert!(res.manual_enable_hint.is_none());

    std::env::remove_var("XDG_CURRENT_DESKTOP");
}

#[test]
fn hotkey_status_scopes_the_kde_warning_to_the_portal_backend() {
    // The bug is specifically in how xdg-desktop-portal-kde hands off
    // BindShortcuts; the evdev fallback never goes near it.
    let _lock = crate::test_utils::get_env_lock().lock().unwrap();
    std::env::set_var("XDG_CURRENT_DESKTOP", "KDE");

    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);
    health.set_portal_error("no such interface".to_string());
    health.set_backend(voxctrl_hotkeys::Backend::Evdev);
    health.set_keyboards_open(1);

    let res = crate::commands::hotkey_status(&health);
    assert!(!res.needs_manual_enable, "the evdev path never hits this bug");

    std::env::remove_var("XDG_CURRENT_DESKTOP");
}

#[test]
fn hotkey_status_recognises_kde_via_the_legacy_full_session_variable() {
    // Some Plasma sessions do not populate XDG_CURRENT_DESKTOP as "KDE";
    // KDE_FULL_SESSION is the older, still-set fallback signal.
    let _lock = crate::test_utils::get_env_lock().lock().unwrap();
    std::env::remove_var("XDG_CURRENT_DESKTOP");
    std::env::set_var("KDE_FULL_SESSION", "true");

    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);
    health.set_backend(voxctrl_hotkeys::Backend::Portal);

    let res = crate::commands::hotkey_status(&health);
    assert!(res.needs_manual_enable);

    std::env::remove_var("KDE_FULL_SESSION");
}

#[test]
fn hotkey_status_honours_the_kde_manual_enable_test_override() {
    let _lock = crate::test_utils::get_env_lock().lock().unwrap();
    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);

    std::env::set_var("VOXCTRL_TEST_HOTKEY_STATUS", "kde_manual_enable");
    let res = crate::commands::hotkey_status(&health);
    assert!(res.needs_manual_enable);
    assert!(res.manual_enable_hint.is_some());

    std::env::remove_var("VOXCTRL_TEST_HOTKEY_STATUS");
}

#[tokio::test]
#[allow(clippy::await_holding_lock)] // see get_env_lock
async fn open_shortcut_settings_prefers_the_kde_module_when_available() {
    let _lock = crate::test_utils::get_env_lock().lock().unwrap();
    std::env::set_var("VOXCTRL_FAKE_COMMANDS", "kcmshell6,gnome-control-center");
    std::env::set_var("VOXCTRL_INSTALLER_TEST_MOCK", "1");

    let res = crate::commands::open_shortcut_settings().await;
    assert!(res.is_ok(), "{res:?}");

    std::env::remove_var("VOXCTRL_FAKE_COMMANDS");
    std::env::remove_var("VOXCTRL_INSTALLER_TEST_MOCK");
}

#[tokio::test]
#[allow(clippy::await_holding_lock)] // see get_env_lock
async fn open_shortcut_settings_falls_back_down_the_candidate_list() {
    // Only the last-resort GNOME panel is "installed" — the command must
    // still succeed by walking past every unavailable candidate first,
    // not give up at the first miss.
    let _lock = crate::test_utils::get_env_lock().lock().unwrap();
    std::env::set_var("VOXCTRL_FAKE_COMMANDS", "gnome-control-center");
    std::env::set_var("VOXCTRL_INSTALLER_TEST_MOCK", "1");

    let res = crate::commands::open_shortcut_settings().await;
    assert!(res.is_ok(), "{res:?}");

    std::env::remove_var("VOXCTRL_FAKE_COMMANDS");
    std::env::remove_var("VOXCTRL_INSTALLER_TEST_MOCK");
}

#[tokio::test]
#[allow(clippy::await_holding_lock)] // see get_env_lock
async fn open_shortcut_settings_explains_itself_when_nothing_is_installed() {
    let _lock = crate::test_utils::get_env_lock().lock().unwrap();
    std::env::set_var("VOXCTRL_FAKE_COMMANDS", "");
    std::env::set_var("VOXCTRL_INSTALLER_TEST_MOCK", "1");

    let err = crate::commands::open_shortcut_settings().await.unwrap_err();
    assert!(err.contains("System Settings"), "{err}");

    std::env::remove_var("VOXCTRL_FAKE_COMMANDS");
    std::env::remove_var("VOXCTRL_INSTALLER_TEST_MOCK");
}

#[test]
fn hotkey_status_asks_for_attention_when_nothing_can_deliver_shortcuts() {
    let _lock = crate::test_utils::get_env_lock().lock().unwrap();
    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);
    health.set_portal_error("no such interface".to_string());
    health.set_backend(voxctrl_hotkeys::Backend::None);

    let res = crate::commands::hotkey_status(&health);
    assert_eq!(res.backend, "none");
    assert!(!res.is_active);
    assert!(res.needs_attention);
    assert!(!res.detail.is_empty());
    assert!(
        res.devices_readable <= res.devices_total,
        "readable ({}) cannot exceed total ({})",
        res.devices_readable,
        res.devices_total
    );
}

#[test]
fn hotkey_status_does_not_flash_a_failure_during_startup() {
    let _lock = crate::test_utils::get_env_lock().lock().unwrap();
    // The portal handshake is async. Reporting "broken" for the few hundred
    // milliseconds before it answers would pop the setup window on every
    // launch of a perfectly working install.
    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);

    let res = crate::commands::hotkey_status(&health);
    assert_eq!(res.backend, "starting");
    assert!(res.is_active);
    assert!(!res.needs_attention);
}

#[test]
fn hotkey_status_honours_the_test_override() {
    let _lock = crate::test_utils::get_env_lock().lock().unwrap();
    let health = voxctrl_hotkeys::ListenerHealth::default();
    health.set_supported(true);

    std::env::set_var("VOXCTRL_TEST_HOTKEY_STATUS", "none");
    let res = crate::commands::hotkey_status(&health);
    assert_eq!(res.backend, "none");
    assert!(res.needs_attention);

    std::env::set_var("VOXCTRL_TEST_HOTKEY_STATUS", "portal");
    let res = crate::commands::hotkey_status(&health);
    assert_eq!(res.backend, "portal");
    assert!(res.is_private);

    std::env::remove_var("VOXCTRL_TEST_HOTKEY_STATUS");
}

#[tokio::test]
async fn test_setup_blocker_flags_a_missing_model_at_keypress() {
    // The hotkey fired, so permissions are fine — but the model is not
    // downloaded and dictation will silently produce nothing. That is
    // exactly the moment the user must be told.
    let state = Arc::new(make_test_state());
    {
        let mut cfg = state.config.lock().await;
        cfg.data.engine.backend = voxctrl_config::BackendChoice::WhisperCpp;
        cfg.data.engine.whisper_cpp.model_size = "large-v3".to_string();
        cfg.data.engine.whisper_cpp.model_dir = tempfile::tempdir().unwrap().path().to_string_lossy().to_string();
    }

    // The injection-tool check runs first and depends on the host, so only
    // assert that *something* is reported and that it names a real cause.
    let blocker = setup_blocker(&state).await.expect("unfinished setup must report");
    assert!(
        blocker.contains("large-v3") || blocker.contains("wtype") || blocker.contains("xdotool"),
        "message must name the actual cause: {blocker}"
    );
}

#[tokio::test]
async fn test_setup_blocker_stays_quiet_for_the_auto_downloading_default() {
    // "tiny" downloads itself in the background with its own notifications;
    // a second "go to Settings" toast mid-download is pure noise.
    if crate::commands::missing_injection_tool().is_some() {
        return; // host lacks wtype/xdotool; that blocker legitimately wins
    }
    let state = Arc::new(make_test_state());
    {
        let mut cfg = state.config.lock().await;
        cfg.data.engine.backend = voxctrl_config::BackendChoice::WhisperCpp;
        cfg.data.engine.whisper_cpp.model_size = "tiny".to_string();
        cfg.data.engine.whisper_cpp.model_dir = tempfile::tempdir().unwrap().path().to_string_lossy().to_string();
    }
    assert!(setup_blocker(&state).await.is_none());
}

#[tokio::test]
async fn test_speak_target_delivery() {
    use std::sync::{Arc, Mutex};
    use voxctrl_routing::models::{DeliveryType, OutputTarget};
    use voxctrl_routing::targets::build_target;

    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Speak;

    let spoken = Arc::new(Mutex::new(String::new()));
    let spoken_clone = spoken.clone();
    voxctrl_routing::targets::set_speak_callback(Arc::new(move |text| {
        *spoken_clone.lock().unwrap() = text.to_string();
    }));

    let target = build_target(config);
    let res = target.deliver("Test Speak Target from Tauri").await;

    assert!(res.success);

    let spoken_text = spoken.lock().unwrap();
    if !spoken_text.is_empty() {
        assert_eq!(*spoken_text, "Test Speak Target from Tauri");
    }
}

// ── Setup wizard re-entry ────────────────────────────────────────────────────

#[test]
fn test_setup_flag_recognised_in_its_common_spellings() {
    // The flag exists so someone whose app is already configured can see the
    // wizard again. Making them guess the exact word would defeat that, so
    // every spelling anyone would reasonably reach for is accepted.
    for flag in ["--setup", "--wizard", "--setup-wizard", "--first-run"] {
        let args = vec!["voxctrl".to_string(), flag.to_string()];
        assert!(crate::wants_setup_wizard(&args), "expected {flag} to open the setup wizard");
    }
}

#[test]
fn test_setup_flag_found_after_other_arguments() {
    let args = vec!["voxctrl".to_string(), "--some-other-flag".to_string(), "--setup".to_string()];
    assert!(crate::wants_setup_wizard(&args));
}

#[test]
fn test_normal_launch_does_not_open_the_wizard() {
    // A plain launch, and the installer path, must both leave the wizard alone
    // — otherwise every start would reopen setup on a configured machine.
    assert!(!crate::wants_setup_wizard(&["voxctrl".to_string()]));
    assert!(!crate::wants_setup_wizard(&["voxctrl".to_string(), "--install".to_string()]));
    assert!(!crate::wants_setup_wizard(&[]));
}

#[test]
fn test_setup_flag_is_not_matched_by_lookalike_arguments() {
    // Substring matching here would turn unrelated flags into a surprise
    // wizard on startup.
    for flag in ["--setup-something", "setup", "--no-setup", "--wizardry"] {
        let args = vec!["voxctrl".to_string(), flag.to_string()];
        assert!(!crate::wants_setup_wizard(&args), "{flag} must not be mistaken for the setup flag");
    }
}

/// The tray caches the target label and re-derives it only when its inputs
/// change; a label renamed in Settings must count as a change.
#[tokio::test]
async fn replacing_targets_marks_them_changed() {
    let state = make_test_state();
    let before = state.targets_version();
    let target: voxctrl_routing::OutputTarget = serde_json::from_value(serde_json::json!({
        "id": "notes", "label": "Renamed", "delivery": "inject",
    }))
    .unwrap();

    state.set_targets(vec![target]).await;

    assert_ne!(state.targets_version(), before, "a targets save did not invalidate cached labels");
    assert_eq!(voxctrl_routing::targets_display_label("notes", &state.targets.lock().await), "Renamed");
}

/// The dictation path resolves a hotkey's per-binding settings from the
/// in-memory cache that `save_bindings` keeps, not from `bindings.toml`.
#[test]
fn bindings_resolve_from_the_cache() {
    let state = make_test_state();
    let binding: voxctrl_routing::HotkeyBinding = serde_json::from_value(serde_json::json!({
        "id": "rewrite", "keys": ["KEY_F9"], "gesture": "hold", "target_id": "default",
        "openai_enabled": true,
    }))
    .unwrap();
    *state.bindings.blocking_lock() = vec![binding];

    assert_eq!(state.binding("rewrite").and_then(|b| b.openai_enabled), Some(true));
    assert!(state.binding("missing").is_none());
    assert!(state.binding("").is_none(), "no hotkey must not match a binding");
}

/// A target marked "Don't keep in history" never reaches the history, and a
/// dictation broadcast to several targets is kept once if any allows it.
#[test]
fn history_respects_targets_that_opt_out() {
    use voxctrl_routing::models::OutputTarget;
    let state = make_test_state();
    state.history.apply_config(&voxctrl_config::HistoryConfig::default());

    let open = OutputTarget::default_inject();
    let private = OutputTarget {
        id: "vault".into(),
        label: "Password Manager".into(),
        skip_history: true,
        ..OutputTarget::default_inject()
    };
    let targets = vec![open, private];

    crate::pipeline::record_history(&state, &targets, "vault", "hunter2");
    assert!(state.history.search("", 10).is_empty(), "opted-out target was recorded");

    crate::pipeline::record_history(&state, &targets, "default", "hello");
    crate::pipeline::record_history(&state, &targets, "vault, default", "both");
    let kept = state.history.search("", 10);
    let texts: Vec<_> = kept.iter().map(|e| e.text.as_str()).collect();
    assert_eq!(texts, vec!["both", "hello"]);
    assert_eq!(kept[0].target_label, "Focused Window", "only the targets that allow it are named");
}

/// The tray item names the version on offer, and reads as a plain
/// "Check for updates" otherwise — so it is never a dead entry.
#[test]
fn the_tray_update_item_names_the_found_version() {
    assert_eq!(crate::tray::update_item_text(None), crate::tray::TRAY_CHECK_FOR_UPDATES);
    assert!(crate::tray::update_item_text(Some("0.9.0")).contains("Update to 0.9.0"));
}

// ── Remote speech server: fallback and offline indicator ──────────────────────

fn remote_cfg(fallback: voxctrl_config::FallbackChoice) -> voxctrl_config::AppConfig {
    let mut cfg = voxctrl_config::AppConfig::default();
    cfg.engine.backend = voxctrl_config::BackendChoice::RemoteOpenAi;
    cfg.engine.remote_openai.fallback = fallback;
    cfg
}

#[test]
fn a_failed_remote_dictation_goes_to_the_fallback_or_is_reported() {
    use crate::pipeline::{remote_failure_action, RemoteFailure};
    use voxctrl_config::FallbackChoice;
    assert_eq!(remote_failure_action(&remote_cfg(FallbackChoice::Parakeet)), RemoteFailure::UseFallback);
    assert_eq!(remote_failure_action(&remote_cfg(FallbackChoice::None)), RemoteFailure::Report);
}

#[test]
fn the_server_is_skipped_only_when_known_offline_and_a_fallback_exists() {
    use crate::pipeline::skip_server_for;
    use voxctrl_config::FallbackChoice;
    let backed = remote_cfg(FallbackChoice::WhisperCpp);
    let bare = remote_cfg(FallbackChoice::None);
    assert!(skip_server_for(&backed, true));
    // Reachable, or not yet known to be down: the server gets the dictation.
    assert!(!skip_server_for(&backed, false));
    // No fallback: the server is the only way to get a transcript, so it is
    // always tried, and its failure is what the user is told about.
    assert!(!skip_server_for(&bare, true));
    // A local backend has no server to skip.
    assert!(!skip_server_for(&voxctrl_config::AppConfig::default(), true));
}

#[test]
fn the_tray_tooltip_reports_whatever_is_wrong() {
    use crate::tray::tooltip_text;
    assert_eq!(tooltip_text(true, None), "VoxCtrl");
    assert_eq!(tooltip_text(false, None), "VoxCtrl — global shortcuts are unavailable");
    assert_eq!(
        tooltip_text(true, Some("Could not connect to the server")),
        "VoxCtrl — speech server unreachable (Could not connect to the server)"
    );
    assert_eq!(tooltip_text(true, Some("")), "VoxCtrl — speech server unreachable");
    // Both problems at once: neither hides the other.
    let both = tooltip_text(false, Some("down"));
    assert!(both.contains("global shortcuts are unavailable") && both.contains("speech server unreachable (down)"));
}

#[test]
fn the_resting_tray_icon_shows_offline_unless_recording() {
    use crate::tray::idle_icon;
    use crate::tray_icon::Look;
    assert_eq!(idle_icon(false, false), Look::Ready);
    assert_eq!(idle_icon(false, true), Look::Offline);
    assert_eq!(idle_icon(true, false), Look::Recording);
    assert_eq!(idle_icon(true, true), Look::Recording);
}

#[test]
fn losing_the_server_notifies_once_and_says_what_happens_next() {
    use crate::remote_monitor::{offline_notification, should_notify};
    use voxctrl_inference::remote_status::RemoteState::*;

    assert!(should_notify(Online, Offline));
    assert!(should_notify(Unknown, Offline), "down when the app started");
    assert!(should_notify(NotInUse, Offline));
    assert!(!should_notify(Offline, Offline), "still down is not news");
    assert!(!should_notify(Offline, Online));
    assert!(!should_notify(Online, NotInUse));

    let (title, body) = offline_notification(Some("Could not connect to the server"), Some("Parakeet tdt-0.6b-v3"));
    assert!(title.contains("speech server unreachable"));
    assert_eq!(
        body,
        "Could not connect to the server. Dictation will use the fallback engine (Parakeet tdt-0.6b-v3) until it is back."
    );

    let (_, body) = offline_notification(None, None);
    assert!(body.starts_with("The server could not be reached. Dictation will fail"), "{body}");
    assert!(body.contains("no fallback engine is set"));
}

#[test]
fn one_failed_check_of_a_working_server_is_not_an_outage() {
    use crate::remote_monitor::check_failure_counts;

    // The server was answering: one lost check gets a second look.
    assert!(!check_failure_counts(1, true));
    assert!(check_failure_counts(2, true));
    // It was not known to be working (startup, or already unreachable): a
    // server that is down is reported at the first failure.
    assert!(check_failure_counts(1, false));
    assert!(check_failure_counts(5, false));
}

#[test]
fn a_recording_that_hits_its_limit_says_how_long_it_was_and_where_the_limit_is() {
    let ten_minutes = crate::pipeline::recording_limit_notice(600 * 16_000);
    assert!(ten_minutes.starts_with("Recording stopped at its 10 minutes limit."), "{ten_minutes}");
    assert!(ten_minutes.contains("is being transcribed"));
    assert!(ten_minutes.contains("Settings → Audio → Longest recording"));
    assert!(crate::pipeline::recording_limit_notice(90 * 16_000).contains("90 seconds limit"));
}

#[test]
fn the_status_payload_names_the_fallback_engine_and_its_model() {
    use crate::remote_monitor::{fallback_label, RemoteStatusPayload};
    use voxctrl_config::FallbackChoice;
    use voxctrl_inference::remote_status::{RemoteState, RemoteStatus};

    let mut cfg = remote_cfg(FallbackChoice::Parakeet);
    cfg.engine.parakeet.model_size = "tdt-0.6b-v3".into();
    cfg.engine.whisper_cpp.model_size = "small".into();
    assert_eq!(fallback_label(FallbackChoice::Parakeet, &cfg).as_deref(), Some("Parakeet tdt-0.6b-v3"));
    assert_eq!(fallback_label(FallbackChoice::WhisperCpp, &cfg).as_deref(), Some("Whisper.cpp small"));
    assert_eq!(fallback_label(FallbackChoice::None, &cfg), None);

    let payload = RemoteStatusPayload::new(
        RemoteStatus { state: RemoteState::Offline, reason: Some("down".into()), notice: None },
        &cfg,
    );
    assert_eq!(
        serde_json::to_value(&payload).unwrap(),
        serde_json::json!({ "state": "offline", "reason": "down", "notice": null, "fallback": "Parakeet tdt-0.6b-v3" })
    );
}

#[test]
fn only_windows_with_a_keybind_recorder_release_the_hotkeys_on_close() {
    use crate::window::{hosts_keybind_recorder, WIZARD_WINDOW};
    assert!(hosts_keybind_recorder("settings"));
    assert!(hosts_keybind_recorder(WIZARD_WINDOW));
    // The overlay and history windows come and go while a recorder may be
    // open in Settings; they must not end its hold on the hotkeys.
    assert!(!hosts_keybind_recorder(crate::window::OVERLAY_WINDOW));
    assert!(!hosts_keybind_recorder(crate::window::HISTORY_WINDOW));
}

// ── Live text with a remote speech engine ─────────────────────────────────────

#[test]
fn live_text_follows_the_remote_server() {
    use crate::pipeline::live_text_capable_with;
    use voxctrl_config::FallbackChoice;

    // While the server answers, live passes go to it.
    assert!(live_text_capable_with(&remote_cfg(FallbackChoice::None), false));
    assert!(live_text_capable_with(&remote_cfg(FallbackChoice::Parakeet), false));

    // Server lost, nothing to run a live pass on: overlays must drop back to
    // their layout without the text area.
    assert!(!live_text_capable_with(&remote_cfg(FallbackChoice::None), true));

    // Server lost, but a fallback that is quick enough carries on.
    assert!(live_text_capable_with(&remote_cfg(FallbackChoice::Parakeet), true));
    assert!(live_text_capable_with(&remote_cfg(FallbackChoice::Moonshine), true));
}

#[test]
fn the_realtime_protocol_is_used_only_while_the_server_is_used() {
    use crate::pipeline::realtime_for;
    use voxctrl_config::{BackendChoice, FallbackChoice, RemoteProtocol};

    let mut cfg = remote_cfg(FallbackChoice::Parakeet);
    // Uploads unless the setting says otherwise.
    assert!(!realtime_for(&cfg, false));

    cfg.engine.remote_openai.protocol = RemoteProtocol::Realtime;
    assert!(realtime_for(&cfg, false));
    // Server known to be down, with a fallback: the dictation skips the server.
    assert!(!realtime_for(&cfg, true));
    // Without a fallback the server is still tried.
    assert!(realtime_for(&remote_cfg_realtime(FallbackChoice::None), true));

    // A local engine never streams anywhere.
    cfg.engine.backend = BackendChoice::Parakeet;
    assert!(!realtime_for(&cfg, false));
}

fn remote_cfg_realtime(fallback: voxctrl_config::FallbackChoice) -> voxctrl_config::AppConfig {
    let mut cfg = remote_cfg(fallback);
    cfg.engine.remote_openai.protocol = voxctrl_config::RemoteProtocol::Realtime;
    cfg
}

#[test]
fn a_heavy_cpu_whisper_fallback_cannot_do_live_text() {
    use crate::pipeline::live_text_capable_with;
    use voxctrl_config::FallbackChoice;

    let mut cfg = remote_cfg(FallbackChoice::WhisperCpp);
    cfg.engine.whisper_cpp.model_size = "large-v3".into();
    // Only a build with no GPU path for whisper.cpp makes the big models too
    // slow; a GPU build can keep up.
    let cpu_only = voxctrl_inference::whisper_gpu_backend().is_none();
    assert_eq!(live_text_capable_with(&cfg, true), !cpu_only);
    // Its size is irrelevant while the server is doing the work.
    assert!(live_text_capable_with(&cfg, false));

    cfg.engine.whisper_cpp.model_size = "base".into();
    assert!(live_text_capable_with(&cfg, true));
}

#[test]
fn a_local_engine_ignores_the_remote_servers_state() {
    use crate::pipeline::live_text_capable_with;
    let cfg = voxctrl_config::AppConfig::default();
    assert_eq!(live_text_capable_with(&cfg, true), live_text_capable_with(&cfg, false));
    assert!(live_text_capable_with(&cfg, true), "the default tiny model can do live text");
}

/// The speech feed is off until the user turns it on, and then carries only
/// what the agent says: not text read aloud from History, by `speak_text` or
/// by a `speak` target, and not the warm-up utterance.
#[test]
fn speech_feed_carries_only_the_agent_and_only_when_on() {
    use voxctrl_tts::Utterance;
    let state = make_test_state();
    let agent = Utterance { text: "It is sunny.".into(), voice: None, source_label: Some("Vox".into()) };
    let other = Utterance { text: "Read aloud.".into(), voice: None, source_label: None };
    let prewarm = Utterance { text: " ".into(), voice: None, source_label: Some("prewarm".into()) };

    state.speech_started(&agent, None);
    state.speech_ended();
    assert_eq!(state.speech_feed.last_seq(), 0, "the feed is off by default");

    state.set_speech_feed_on(true);
    state.speech_started(&other, None);
    state.speech_started(&prewarm, None);
    assert_eq!(state.speech_feed.last_seq(), 0, "only the agent's speech is mirrored");

    state.speech_started(&agent, Some(std::time::Duration::from_millis(1500)));
    state.speech_ended();
    let batch = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(state.speech_feed.wait(Some(0), std::time::Duration::from_millis(10)));
    assert_eq!(batch.events.len(), 2);
    assert_eq!(batch.events[0].text, "It is sunny.");
    assert_eq!(batch.events[0].source, "Vox");
    assert_eq!(batch.events[0].duration_seconds, Some(1.5));
    assert_eq!(batch.events[1].kind, voxctrl_mcp::SpeechKind::End);
}
