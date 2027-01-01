use crate::state::AppState;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tauri::{
    tray::{MouseButton, TrayIconBuilder, TrayIconEvent},
    Emitter, Manager,
};

/// The tray entry that doubles as the setup indicator.
static SETUP_MENU_ITEM: OnceLock<tauri::menu::MenuItem<tauri::Wry>> = OnceLock::new();

pub const TRAY_SETUP_OK: &str = "🩺  Setup & Diagnostics";
#[cfg(target_os = "linux")]
pub const TRAY_SETUP_BROKEN: &str = "⚠️  Global shortcuts unavailable";

/// The two things the tray tooltip reports, kept here so that either one
/// changing rewrites the tooltip without losing the other.
static SETUP_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static REMOTE_OFFLINE_REASON: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The tray tooltip: the app's name, then whatever is currently wrong.
pub fn tooltip_text(setup_ok: bool, remote_offline_reason: Option<&str>) -> String {
    let mut text = String::from("VoxCtrl");
    if !setup_ok {
        text.push_str(" — global shortcuts are unavailable");
    }
    if let Some(reason) = remote_offline_reason {
        text.push_str(" — speech server unreachable");
        if !reason.trim().is_empty() {
            text.push_str(&format!(" ({})", reason.trim()));
        }
    }
    text
}

fn current_tooltip() -> String {
    let reason = REMOTE_OFFLINE_REASON.lock().unwrap_or_else(|e| e.into_inner()).clone();
    tooltip_text(SETUP_OK.load(std::sync::atomic::Ordering::SeqCst), reason.as_deref())
}

/// Reflect setup state in the tray, which is the one piece of VoxCtrl UI that
/// is always on screen.
#[cfg(target_os = "linux")]
pub fn update_tray_for_setup(app: &tauri::AppHandle, ok: bool) {
    SETUP_OK.store(ok, std::sync::atomic::Ordering::SeqCst);
    let app = app.clone();
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(item) = SETUP_MENU_ITEM.get() {
            let _ = item.set_text(if ok { TRAY_SETUP_OK } else { TRAY_SETUP_BROKEN });
        }
        if let Some(tray) = handle.tray_by_id("main-tray") {
            let _ = tray.set_tooltip(Some(current_tooltip()));
        }
    });
}

/// Say in the tray tooltip why the remote speech server is unreachable, or
/// clear that once it is back (`None`). The icon itself is switched by
/// `spawn_status_ticker`, which owns every icon change.
pub fn update_tray_for_remote(app: &tauri::AppHandle, offline_reason: Option<String>) {
    *REMOTE_OFFLINE_REASON.lock().unwrap_or_else(|e| e.into_inner()) = offline_reason;
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(tray) = handle.tray_by_id("main-tray") {
            let _ = tray.set_tooltip(Some(current_tooltip()));
        }
    });
}

/// The tray entry that checks for updates, and names the new version once one
/// has been found.
static UPDATE_MENU_ITEM: OnceLock<tauri::menu::MenuItem<tauri::Wry>> = OnceLock::new();

pub const TRAY_CHECK_FOR_UPDATES: &str = "🔄  Check for updates";

/// The update item's text: the version on offer, or "Check for updates".
pub fn update_item_text(version: Option<&str>) -> String {
    match version {
        Some(v) => format!("⬆️  Update to {v}"),
        None => TRAY_CHECK_FOR_UPDATES.to_string(),
    }
}

/// Show (or clear) a found update on the tray, which is always on screen —
/// so a new release is there whenever the user is ready, without a window
/// landing on top of whatever they are doing.
pub fn show_pending_update(app: &tauri::AppHandle, version: Option<&str>) {
    let text = update_item_text(version);
    let app = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(item) = UPDATE_MENU_ITEM.get() {
            let _ = item.set_text(&text);
        }
    });
}

/// The tray entry that mirrors (and toggles) the TTS memory mode.
static TTS_MEMORY_MENU_ITEM: OnceLock<tauri::menu::CheckMenuItem<tauri::Wry>> = OnceLock::new();

pub const TRAY_TTS_MEMORY: &str = "🧠  Unload TTS model when idle";

/// Keep the tray checkbox in step with the setting, whichever side changed it
/// (the tray item itself, or the TTS settings tab).
pub fn update_tray_tts_memory(app: &tauri::AppHandle, on_demand: bool) {
    let app = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(item) = TTS_MEMORY_MENU_ITEM.get() {
            let _ = item.set_checked(on_demand);
        }
    });
}

/// Flip the TTS memory mode from the tray: persist it, tell the running worker
/// (no restart — that would tear down the engine and its audio device), and
/// mirror the new state back into the settings window.
fn toggle_tts_memory_mode(app: &tauri::AppHandle) {
    use tauri::Manager;

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<Arc<AppState>>().inner().clone();

        let new_data = {
            let mut guard = state.config.lock().await;
            let on_demand = !guard.data.tts.unloads_when_idle();
            guard.data.tts.memory_mode = if on_demand {
                voxctrl_config::TtsMemoryMode::OnDemand
            } else {
                voxctrl_config::TtsMemoryMode::AlwaysLoaded
            };
            if let Err(e) = guard.save() {
                tracing::error!("Failed to save TTS memory mode from tray: {e}");
            }
            guard.data.clone()
        };

        let on_demand = new_data.tts.unloads_when_idle();
        if let Some(tts) = state.tts_handle.lock().await.as_ref() {
            tts.update_config(new_data.tts.clone());
        }

        update_tray_tts_memory(&app, on_demand);
        let _ = app.emit("config-changed", new_data.clone());

        voxctrl_inject::show_notification(
            "VoxCtrl",
            &if on_demand {
                format!(
                    "TTS model will unload after {} minutes idle to save memory.",
                    new_data.tts.idle_unload_duration().as_secs() / 60
                )
            } else {
                "TTS model will stay loaded in memory for the fastest response.".to_string()
            },
        );
    });
}

/// The tray's menu and its two entries for notes. They are in the menu only
/// while there is something behind them ([`update_tray_notes`]).
struct NotesItems {
    menu: tauri::menu::Menu<tauri::Wry>,
    record: tauri::menu::MenuItem<tauri::Wry>,
    window: tauri::menu::MenuItem<tauri::Wry>,
    /// Which of the two are in the menu.
    shown: std::sync::Mutex<(bool, bool)>,
}
static NOTES_ITEMS: OnceLock<NotesItems> = OnceLock::new();

pub const TRAY_RECORD_NOTES: &str = "🎙  Record notes";
pub const TRAY_STOP_NOTES: &str = "⏹  Stop recording notes";
/// The entries go below Settings and History.
const NOTES_POSITION: usize = 2;

/// Show "Notes" when `window`, "Record notes" when `record`, the latter as
/// "Stop recording notes" while `recording`.
pub fn update_tray_notes(app: &tauri::AppHandle, window: bool, record: bool, recording: bool) {
    let _ = app.run_on_main_thread(move || {
        let Some(items) = NOTES_ITEMS.get() else { return };
        let _ = items.record.set_text(if recording { TRAY_STOP_NOTES } else { TRAY_RECORD_NOTES });
        let mut shown = items.shown.lock().unwrap_or_else(|e| e.into_inner());
        let (window_shown, record_shown) = &mut *shown;
        for (item, wanted, is) in [(&items.window, window, window_shown), (&items.record, record, record_shown)] {
            if wanted != *is {
                let _ = if wanted { items.menu.insert(item, NOTES_POSITION) } else { items.menu.remove(item) };
                *is = wanted;
            }
        }
    });
}

/// Whether the tray icon sits on a light taskbar. Only Windows says so.
fn light_taskbar() -> bool {
    #[cfg(target_os = "windows")]
    return voxctrl_winput::computer::light_taskbar();
    #[cfg(not(target_os = "windows"))]
    false
}

/// The icon as it should look on this taskbar. The artwork is white, for a dark
/// one, and all but disappears on a light one.
fn for_taskbar(icon: tauri::image::Image<'static>, light: bool) -> tauri::image::Image<'static> {
    if !light {
        return icon;
    }
    let (width, height) = (icon.width(), icon.height());
    let mut rgba = icon.rgba().to_vec();
    for pixel in rgba.chunks_exact_mut(4) {
        let dark = dark_on_light([pixel[0], pixel[1], pixel[2]]);
        pixel[..3].copy_from_slice(&dark);
    }
    tauri::image::Image::new_owned(rgba, width, height)
}

/// Flips a colour's lightness and keeps its hue: white becomes black, red stays
/// red. A little darker overall, or the cyan would be faint on light grey.
fn dark_on_light(rgb: [u8; 3]) -> [u8; 3] {
    let (max, min) = (rgb.iter().max().copied().unwrap_or(0), rgb.iter().min().copied().unwrap_or(0));
    let shift = 255 - i32::from(max) - i32::from(min);
    rgb.map(|c| ((i32::from(c) + shift) * 4 / 5) as u8)
}

pub fn create_tray(app: &tauri::App) -> Result<tauri::tray::TrayIcon, tauri::Error> {
    let record_off_icon = tauri::image::Image::from_bytes(include_bytes!("../../assets/record_off.png"))
        .expect("Failed to load record_off icon");
    let tray_icon = for_taskbar(record_off_icon, light_taskbar());

    let settings_i = tauri::menu::MenuItem::with_id(app, "settings", "⚙  Settings", true, None::<&str>)?;
    let history_i = tauri::menu::MenuItem::with_id(app, "history", "🕘  History", true, None::<&str>)?;
    let commands_i = tauri::menu::MenuItem::with_id(app, "commands", "💬  What you can say", true, None::<&str>)?;
    let setup_i = tauri::menu::MenuItem::with_id(app, "setup", TRAY_SETUP_OK, true, None::<&str>)?;
    let update_i = tauri::menu::MenuItem::with_id(app, "update", TRAY_CHECK_FOR_UPDATES, true, None::<&str>)?;
    let tts_memory_i = tauri::menu::CheckMenuItem::with_id(
        app,
        "tts_memory",
        TRAY_TTS_MEMORY,
        true,
        // The real value is applied right after the tray is built (see
        // `sync_tts_memory_item`); a `try_lock` here can miss at startup.
        false,
        None::<&str>,
    )?;
    let separator = tauri::menu::PredefinedMenuItem::separator(app)?;
    let quit_i = tauri::menu::MenuItem::with_id(app, "quit", "Quit VoxCtrl", true, None::<&str>)?;
    let menu = tauri::menu::Menu::with_items(
        app,
        &[&settings_i, &history_i, &commands_i, &setup_i, &tts_memory_i, &update_i, &separator, &quit_i],
    )?;
    let _ = NOTES_ITEMS.set(NotesItems {
        menu: menu.clone(),
        record: tauri::menu::MenuItem::with_id(app, "record_notes", TRAY_RECORD_NOTES, true, None::<&str>)?,
        window: tauri::menu::MenuItem::with_id(app, "notes", "📝  Notes and to-dos", true, None::<&str>)?,
        shown: std::sync::Mutex::new((false, false)),
    });
    let _ = SETUP_MENU_ITEM.set(setup_i);
    let _ = UPDATE_MENU_ITEM.set(update_i);
    let _ = TTS_MEMORY_MENU_ITEM.set(tts_memory_i);

    TrayIconBuilder::with_id("main-tray")
        .icon(tray_icon)
        .tooltip("VoxCtrl")
        .menu(&menu)
        .on_menu_event(|app, event| {
            match event.id().as_ref() {
                "settings" => {
                    crate::window::open_from_main_thread(app, |app| {
                        if let Err(e) = crate::window::open_settings_window(app) {
                            tracing::error!("Could not open Settings: {e}");
                        }
                    });
                }
                "history" => {
                    crate::window::open_from_main_thread(app, |app| {
                        if let Err(e) = crate::window::open_history_window(app) {
                            tracing::error!("Could not open History: {e}");
                        }
                    });
                }
                "commands" => {
                    crate::window::open_from_main_thread(app, |app| {
                        if let Err(e) = crate::window::open_commands_window(app) {
                            tracing::error!("{e}");
                        }
                    });
                }
                "notes" => {
                    crate::window::open_from_main_thread(app, |app| {
                        if let Err(e) = crate::window::open_notes_window(app) {
                            tracing::error!("Could not open Notes: {e}");
                        }
                    });
                }
                "record_notes" => {
                    let state = app.state::<Arc<AppState>>().inner().clone();
                    tauri::async_runtime::spawn(async move { crate::notes::toggle(&state).await });
                }
                "setup" => {
                    crate::window::open_from_main_thread(app, |_| crate::window::show_setup_window());
                }
                "tts_memory" => {
                    toggle_tts_memory_mode(app);
                }
                "update" => {
                    // The window shows what the last check found, or asks
                    // GitHub itself when nothing has been found yet — so this
                    // is also the tray's "Check for updates".
                    crate::window::open_from_main_thread(app, |app| {
                        if let Err(e) = crate::window::open_update_window(app) {
                            tracing::error!("Could not open the update window: {e}");
                        }
                    });
                }
                "quit" => {
                    // Best-effort: lets the TTS worker stop playback and shut
                    // down its resident audio.cpp session promptly rather
                    // than leaving that to `PR_SET_PDEATHSIG` alone (which
                    // still catches it if this doesn't finish in time).
                    use tauri::Manager;
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let state = app.state::<Arc<AppState>>().inner().clone();
                        if let Some(tts) = state.tts_handle.lock().await.as_ref() {
                            tts.shutdown();
                        }
                        app.exit(0);
                    });
                }
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, .. } = event {
                crate::window::open_from_main_thread(tray.app_handle(), |app| {
                    if let Err(e) = crate::window::open_settings_window(app) {
                        tracing::error!("Could not open Settings: {e}");
                    }
                });
            }
        })
        .build(app)
}

/// Show the stored TTS memory mode on the freshly built tray item.
pub fn sync_tts_memory_item(app: tauri::AppHandle, state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        let on_demand = state.config.lock().await.data.tts.unloads_when_idle();
        update_tray_tts_memory(&app, on_demand);
    });
}

/// Emits `status-tick`, animates the tray icon, and builds the dictation
/// overlay window.
///
/// The overlay window is normally built during startup (`lib.rs`) and kept
/// for the rest of the session; this loop builds it on the first activation
/// only if that failed. What is on screen is decided inside it by
/// `Overlay.svelte`, which renders nothing while idle.
///
/// It was, for a while, created fresh on every activation and destroyed once
/// idle. That was a workaround: on some systems (confirmed: KDE, XWayland)
/// WebKitGTK never repainted this window's buffer back to blank once its
/// content was removed, so the last frame stayed stuck on screen — and
/// destroying the window sidesteps that, since a new one has never had
/// anything painted into it. The cause turned out to be the WebKitGTK
/// bundled into the AppImage from ubuntu-22.04, the same one that rendered
/// the overlay's closing animation without its alpha channel; releases now
/// prefer the host's WebKitGTK (see
/// `scripts/appimage-hooks/host-first-fallback.sh`) and neither symptom
/// survives that.
///
/// Rebuilding the window per activation had a visible cost of its own: a
/// fresh webview is mapped well before it has loaded `/overlay` and painted,
/// which showed as a black box flashing over the overlay's bounds on every
/// keybind press, and the page load delayed the overlay itself. Building it
/// once pays both of those exactly once, at startup.
///
/// This lives here rather than in `Overlay.svelte` because the frontend
/// cannot own a window whose destruction would take the deciding code with
/// it. This ticker already polls every piece of state that decides overlay
/// visibility (recording, speaking, MCP recording) for the tray icon and
/// `status-tick`, and it is a plain sequential loop, so it can own the
/// window without any locking of its own: it is the only thing that ever
/// creates the overlay window, by construction.
/// Which still icon the tray shows when nothing is being processed.
#[derive(Debug, PartialEq, Eq)]
pub enum IdleIcon {
    Recording,
    Offline,
    Ready,
}

/// Recording wins over the offline badge: while the key is held, the icon's
/// job is to say the microphone is live.
pub fn idle_icon(is_recording: bool, is_offline: bool) -> IdleIcon {
    if is_recording {
        IdleIcon::Recording
    } else if is_offline {
        IdleIcon::Offline
    } else {
        IdleIcon::Ready
    }
}

pub fn spawn_status_ticker(
    handle: tauri::AppHandle,
    state_for_ticker: Arc<AppState>,
    record_on_icon: tauri::image::Image<'static>,
    record_off_icon: tauri::image::Image<'static>,
    record_offline_icon: tauri::image::Image<'static>,
    processing_frames: [tauri::image::Image<'static>; 6],
) {
    tokio::spawn(async move {
        // The tray animation frame rate, and the ceiling on how quickly a
        // state change reaches the UI.
        let mut interval = tokio::time::interval(Duration::from_millis(150));
        // The status window falls back to polling when ticks stop arriving,
        // so an idle app still sends one of these — just not seven a second.
        const HEARTBEAT: Duration = Duration::from_millis(900);

        let mut last_mic_live = false;
        let mut last_offline = false;
        // As `create_tray` left it; a change of theme changes the icon.
        let mut last_light = light_taskbar();
        let mut was_animating = false;
        let mut frame_idx = 0;
        let mut last_pos: Option<(String, String, String)> = None;
        let mut startup_tick_count: u32 = 0;
        // Whether the overlay window has been built yet — see this
        // function's doc comment for why this loop owns creating it.
        let mut overlay_built = false;
        // Whether this loop last left the overlay window mapped. Only ever
        // false without a compositor, where an idle mapped overlay is a black
        // rectangle (#181) — see `window::overlay_mapping_change`.
        let mut overlay_mapped = false;
        // Guards against a SIGFPE in the bundled WebKitGTK's vblank thread
        // when the compositor briefly has zero outputs — see
        // `window::suspend_overlay_without_outputs`.
        #[cfg(target_os = "linux")]
        let mut overlay_suspended_no_outputs = false;
        #[cfg(target_os = "linux")]
        let mut last_output_check = tokio::time::Instant::now() - crate::window::NO_OUTPUTS_POLL_INTERVAL;
        // Whether the overlay had something to show on the previous tick —
        // see the transition check below, `window::nudge_overlay_repaint`.
        #[cfg(target_os = "linux")]
        let mut was_showing_overlay = false;
        // What the last emitted payload said, so a tick that changes nothing
        // costs a few atomic loads instead of building a payload, two JSON
        // encodes, a webview event and a message to the overlay process.
        #[allow(clippy::type_complexity)] // a snapshot to compare, named by the code that builds it
        let mut last_flags: Option<(bool, bool, bool, bool, bool, u32, bool, bool, Option<u32>)> = None;
        let mut last_emit = tokio::time::Instant::now() - HEARTBEAT;
        // The label is derived from three rarely-changing strings and the
        // targets (tracked by their version, so a renamed label shows at once);
        // caching it keeps the common tick from rebuilding and re-joining it.
        let mut label_inputs: Option<(String, String, bool, u64)> = None;
        let mut cached_label = String::new();

        loop {
            interval.tick().await;
            startup_tick_count = startup_tick_count.saturating_add(1);
            let is_recording = state_for_ticker.is_recording();
            // Notes keep the microphone live too, without being a dictation.
            let notes_secs = state_for_ticker.notes.seconds();
            let mic_live = is_recording || notes_secs.is_some();
            let is_processing = state_for_ticker.is_processing();
            // A remote speech engine is selected and its server cannot be
            // reached: the resting icon carries an offline badge until it can.
            let is_offline = voxctrl_inference::remote_status::is_offline();

            // Decide whether the tray icon needs updating this tick and,
            // if so, which frame to show. The actual `set_icon` call must
            // happen on the GTK main thread: on Linux the tray is backed by
            // ayatana-appindicator/GTK, which is not thread-safe. Calling it
            // from this Tokio worker thread makes icon updates unreliable —
            // the animated icon flickers or disappears entirely on
            // appindicator-based desktops (e.g. GNOME). `run_on_main_thread`
            // marshals the update onto the loop that owns the tray.
            let light = light_taskbar();
            let next_icon: Option<tauri::image::Image<'static>> = if is_processing {
                let icon = processing_frames[frame_idx].clone();
                frame_idx = (frame_idx + 1) % 6;
                was_animating = true;
                Some(icon)
            } else if was_animating || mic_live != last_mic_live || is_offline != last_offline || light != last_light {
                was_animating = false;
                Some(match idle_icon(mic_live, is_offline) {
                    IdleIcon::Recording => record_on_icon.clone(),
                    IdleIcon::Offline => record_offline_icon.clone(),
                    IdleIcon::Ready => record_off_icon.clone(),
                })
            } else {
                None
            };

            if let Some(icon) = next_icon.map(|icon| for_taskbar(icon, light)) {
                let handle_for_icon = handle.clone();
                let _ = handle.run_on_main_thread(move || {
                    if let Some(tray) = handle_for_icon.tray_by_id("main-tray") {
                        let _ = tray.set_icon(Some(icon));
                    }
                });
            }

            last_mic_live = mic_live;
            last_offline = is_offline;
            last_light = light;

            // Overlay placement follows the user's config, which is compared
            // under the lock so an unchanged setting costs no allocation.
            let mut position_changed = false;
            {
                let cfg = state_for_ticker.config.lock().await;
                let ui = &cfg.data.ui;
                let unchanged = last_pos.as_ref().is_some_and(|(pos, mon, style)| {
                    pos == &ui.overlay_position && mon == &ui.overlay_monitor && style == &ui.overlay_style
                });
                if !unchanged {
                    last_pos =
                        Some((ui.overlay_position.clone(), ui.overlay_monitor.clone(), ui.overlay_style.clone()));
                    position_changed = true;
                }
            }
            if position_changed || startup_tick_count < 40 {
                // Send the anchor + monitor; the overlay computes pixel
                // coordinates itself using its own display scale.
                let (position, monitor) =
                    last_pos.as_ref().map(|(pos, mon, _)| (pos.as_str(), mon.as_str())).expect("set above");
                let pos_msg = serde_json::json!({
                    "type": "position",
                    "position": position,
                    "monitor": monitor,
                });
                if let Ok(json_str) = serde_json::to_string(&pos_msg) {
                    let _ = state_for_ticker.overlay_tx.send(json_str);
                }
            }

            // Build the overlay window the first time there is anything to
            // show, then keep it — see this function's doc comment. What is
            // on screen is decided inside the window by Overlay.svelte, which
            // renders nothing at all while idle; this only makes sure the
            // window exists for it to render into.
            let should_show_overlay = {
                let cfg = state_for_ticker.config.lock().await;
                (mic_live && cfg.data.ui.show_overlay)
                    || (state_for_ticker.is_speaking() && cfg.data.tts.enabled && cfg.data.tts.response_overlay)
                    || (state_for_ticker.is_mcp_recording() && cfg.data.mcp.visual_feedback)
                    || state_for_ticker.is_command_overlay_active()
                    || state_for_ticker.agent.card_active()
            };
            // Built at startup when the desktop composites (see lib.rs).
            if !overlay_built && crate::window::overlay_exists(&handle) {
                overlay_built = true;
                overlay_mapped = true;
            }
            let (position, monitor) =
                last_pos.as_ref().map(|(pos, mon, _)| (pos.as_str(), mon.as_str())).unwrap_or(("center", "primary"));
            // Whether the overlay window went from "not there for an event"
            // to "there" on this tick, which is when a command pill that was
            // announced too early has to be replayed into it (#187).
            let mut overlay_just_appeared = false;
            if should_show_overlay && !overlay_built {
                match crate::window::open_overlay_window(&handle, position, monitor) {
                    Ok(_) => {
                        overlay_built = true;
                        overlay_mapped = true;
                        overlay_just_appeared = true;
                    }
                    Err(e) => tracing::error!("Failed to open the dictation overlay: {e}"),
                }
            }

            // Without a compositor, map the overlay only while it has
            // something to show (#181). With one this never does anything
            // once the window is up. Left alone while the overlay is
            // suspended for having no outputs; that restores it itself.
            #[cfg(target_os = "linux")]
            let suspended = overlay_suspended_no_outputs;
            #[cfg(not(target_os = "linux"))]
            let suspended = false;
            if overlay_built && !suspended {
                match crate::window::overlay_mapping_change(
                    crate::window::desktop_composites(),
                    should_show_overlay,
                    overlay_mapped,
                ) {
                    Some(true) => match crate::window::open_overlay_window(&handle, position, monitor) {
                        Ok(_) => {
                            overlay_mapped = true;
                            overlay_just_appeared = true;
                        }
                        Err(e) => tracing::error!("Failed to show the dictation overlay: {e}"),
                    },
                    Some(false) => {
                        if let Some(window) = handle.get_webview_window(crate::window::OVERLAY_WINDOW) {
                            let _ = window.hide();
                        }
                        overlay_mapped = false;
                    }
                    None => {}
                }
            }

            // A command pill is announced by a one-shot `command-executed`
            // event the moment the command fires, which is up to a tick
            // before this loop can build or map the overlay window — so
            // without a compositor the window that finally appears never saw
            // it and shows nothing (#187). Replay it here, with whatever is
            // left of its duration, now that there is a window to receive it.
            // Only ever fires on the no-compositor path: with a compositor
            // the window is mapped for the whole session and neither
            // transition above ever happens.
            // This is the fix for a window that already existed and was only
            // unmapped: it has been listening all along. A window built from
            // scratch on this tick is not listening yet — its webview still
            // has to load `/overlay` and mount — and catches up by asking,
            // via `commands::display::active_command_overlay`, once its own
            // listener is registered.
            if overlay_just_appeared {
                crate::services::replay_command_overlay(&handle, &state_for_ticker);
            }

            // On some WebKitGTK/compositor combinations the overlay's client
            // buffer never repaints back to blank on its own once the last
            // dictation's content is gone — see `window::nudge_overlay_repaint`
            // for the confirmed repro and workaround (#129). Nudging twice,
            // at 1s and 3s after the transition to idle, mirrors the delay
            // the reporter found necessary by hand; harmless when nothing was
            // ever stuck, since it is just a 2px resize and back.
            #[cfg(target_os = "linux")]
            if overlay_built && was_showing_overlay && !should_show_overlay {
                let nudge_handle = handle.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    crate::window::nudge_overlay_repaint(&nudge_handle).await;
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    crate::window::nudge_overlay_repaint(&nudge_handle).await;
                });
            }
            #[cfg(target_os = "linux")]
            {
                was_showing_overlay = should_show_overlay;
            }

            #[cfg(target_os = "linux")]
            if overlay_built && last_output_check.elapsed() >= crate::window::NO_OUTPUTS_POLL_INTERVAL {
                last_output_check = tokio::time::Instant::now();
                crate::window::suspend_overlay_without_outputs(
                    &handle,
                    &mut overlay_suspended_no_outputs,
                    overlay_mapped,
                );
            }

            let active_target_id = state_for_ticker.active_target.lock().await.clone();
            let binding_label = state_for_ticker.active_binding_label.lock().await.clone();
            let use_binding_label = (is_recording || is_processing) && !binding_label.is_empty();
            let targets_version = state_for_ticker.targets_version();
            let label_changed = match &label_inputs {
                Some((target, binding, from_binding, version)) => {
                    target != &active_target_id
                        || binding != &binding_label
                        || *from_binding != use_binding_label
                        || *version != targets_version
                }
                None => true,
            };
            if label_changed {
                label_inputs =
                    Some((active_target_id.clone(), binding_label.clone(), use_binding_label, targets_version));
                cached_label = if use_binding_label {
                    binding_label
                } else {
                    voxctrl_routing::targets_display_label(&active_target_id, &state_for_ticker.targets.lock().await)
                };
            }

            // Everything the payload carries, compared before one is built:
            // the label and target id are the cached strings above, so an
            // unchanged tick allocates nothing at all.
            let flags = (
                is_recording,
                is_processing,
                state_for_ticker.is_speaking(),
                state_for_ticker.is_mcp_recording(),
                state_for_ticker.is_audio_ready(),
                state_for_ticker.total_words(),
                state_for_ticker.is_live_text_capable(),
                is_offline,
                notes_secs,
            );
            let now = tokio::time::Instant::now();
            let unchanged = last_flags == Some(flags) && !label_changed;
            if unchanged && now.duration_since(last_emit) < HEARTBEAT {
                continue;
            }
            last_flags = Some(flags);
            last_emit = now;

            let payload = serde_json::json!({
                "recording": flags.0,
                "processing": flags.1,
                "speaking": flags.2,
                "mcp_recording": flags.3,
                "audio_ready": flags.4,
                "word_count": flags.5,
                "active_target_id": &active_target_id,
                "active_target_label": &cached_label,
                "live_text_capable": flags.6,
                "remote_offline": flags.7,
                "notes_secs": flags.8,
            });

            let _ = handle.emit("status-tick", &payload);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_light_taskbar_gets_dark_icons_that_keep_their_colours() {
        assert_eq!(dark_on_light([255, 255, 255]), [0, 0, 0]);
        assert_eq!(dark_on_light([0, 0, 0]), [204, 204, 204]);
        let [r, g, b] = dark_on_light([224, 0, 0]);
        assert!(r > 180 && g < 40 && b < 40, "recording must still be red");

        let icon = || tauri::image::Image::new_owned(vec![255, 255, 255, 128], 1, 1);
        assert_eq!(for_taskbar(icon(), true).rgba(), [0, 0, 0, 128]);
        assert_eq!(for_taskbar(icon(), false).rgba(), [255, 255, 255, 128]);
    }
}
