//! First-run setup: status, model download, wizard and tab routing.

use tauri::{Emitter, Manager};
use tracing::info;

use super::*;

/// The keystroke-injection helper this session needs, if it is not installed.
///
/// The package step of the setup script is deliberately best-effort (a stale
/// mirror must not block the permission fix), so it really can leave a system
/// with working hotkeys and no way to type the transcription anywhere. That
/// failure is otherwise invisible: dictation appears to do nothing at all.
pub fn missing_injection_tool() -> Option<&'static str> {
    #[cfg(not(target_os = "linux"))]
    {
        None
    }

    #[cfg(target_os = "linux")]
    {
        let have = |name: &str| voxctrl_config::find_in_path(name).is_some();
        if have("wtype") || have("xdotool") {
            return None;
        }
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            Some("wtype")
        } else {
            Some("xdotool")
        }
    }
}

/// Everything first-run setup depends on, in one call: how global shortcuts are
/// being delivered, whether text can be typed anywhere, and whether a speech
/// model is on disk.
#[derive(serde::Serialize)]
pub struct SetupStatusPayload {
    pub hotkeys: HotkeyStatusPayload,
    /// Shortcuts can fire right now. Mirrors `hotkeys.is_active` so the UI can
    /// gate on it without reaching into the nested payload.
    pub hotkeys_active: bool,
    pub model_ready: bool,
    pub model_size: String,
    /// The configured model downloads itself in the background at first launch.
    pub model_auto_downloads: bool,
    /// Name of the missing keystroke-injection helper, if any.
    pub missing_injection_tool: Option<String>,
    /// Graphical privilege escalation is available for the one-click install.
    pub pkexec_available: bool,
    /// Commands that install the host packages by hand, for machines with no
    /// polkit agent. Empty when the distro is unknown. On a package-managed
    /// install, just the one command for the missing helper.
    pub manual_package_commands: String,
    /// A package manager owns this install (a `.deb`, the AUR). The window then
    /// offers no one-click install: the package already brought its
    /// dependencies, and a helper still missing is an optional one (for
    /// example `xdotool` on X11) the user adds with their package manager.
    pub package_managed: bool,
    pub is_complete: bool,
}

#[tauri::command]
pub async fn get_setup_status(
    state: tauri::State<'_, std::sync::Arc<crate::state::AppState>>,
) -> Result<SetupStatusPayload, String> {
    let hotkeys = hotkey_status(&state.hotkey_health);
    let hotkeys_active = hotkeys.is_active;

    let (model_size, model_dir, uses_whisper_model) = {
        let cfg = state.config.lock().await;
        let eng = &cfg.data.engine;
        (
            eng.whisper_cpp.model_size.clone(),
            eng.whisper_cpp.model_dir.clone(),
            eng.backend != voxctrl_config::BackendChoice::RemoteOpenAi
                && (eng.backend != voxctrl_config::BackendChoice::Moonshine || !voxctrl_inference::MOONSHINE_COMPILED)
                && (eng.backend != voxctrl_config::BackendChoice::Parakeet || !voxctrl_inference::PARAKEET_COMPILED)
                && (eng.backend != voxctrl_config::BackendChoice::Cohere || !voxctrl_inference::cohere_available()),
        )
    };

    let model_ready =
        !uses_whisper_model || voxctrl_inference::whisper_cpp::is_model_downloaded(&model_size, &model_dir);
    let model_auto_downloads =
        uses_whisper_model && voxctrl_inference::whisper_cpp::is_small_auto_downloadable(&model_size);

    let missing_tool = missing_injection_tool();
    let package_managed = voxctrl_update::install::is_package_managed();
    let pkg_mgr = crate::installer::detect_pkg_manager();
    let manual_package_commands = if package_managed {
        missing_tool.and_then(|tool| crate::installer::single_package_command(pkg_mgr, tool)).unwrap_or_default()
    } else {
        crate::installer::manual_setup_commands(pkg_mgr)
    };

    Ok(SetupStatusPayload {
        is_complete: hotkeys_active && model_ready && missing_tool.is_none(),
        hotkeys,
        hotkeys_active,
        model_ready,
        model_size,
        model_auto_downloads,
        missing_injection_tool: missing_tool.map(str::to_string),
        pkexec_available: !package_managed && crate::installer::command_exists("pkexec"),
        manual_package_commands,
        package_managed,
    })
}

/// Download whichever speech model the config currently selects.
///
/// The setup window has no business knowing the model directory layout, and
/// asking the user to pick a model before they have used the app once is the
/// step this whole flow is trying to remove.
#[tauri::command]
pub async fn download_configured_model(
    state: tauri::State<'_, std::sync::Arc<crate::state::AppState>>,
) -> Result<(), String> {
    let (model_size, model_dir) = {
        let cfg = state.config.lock().await;
        (cfg.data.engine.whisper_cpp.model_size.clone(), cfg.data.engine.whisper_cpp.model_dir.clone())
    };
    voxctrl_inference::whisper_cpp::download_model(&model_size, &model_dir).await.map_err(|e| format!("{e:#}"))
}

/// Where VoxCtrl keeps its files, for the hints in Settings.
#[derive(Debug, serde::Serialize)]
pub struct SystemPaths {
    pub windows: bool,
    pub config_dir: String,
    pub data_dir: String,
}

#[tauri::command]
pub fn system_paths() -> SystemPaths {
    let windows = cfg!(target_os = "windows");
    // `~` is how the folder is written everywhere but on Windows.
    let home = if windows { None } else { dirs::home_dir() };
    let show = |dir: Option<std::path::PathBuf>| {
        let dir = dir.unwrap_or_else(|| std::path::PathBuf::from(".")).join("voxctrl");
        tilde(&dir, home.as_deref())
    };
    SystemPaths { windows, config_dir: show(dirs::config_dir()), data_dir: show(dirs::data_local_dir()) }
}

fn tilde(path: &std::path::Path, home: Option<&std::path::Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// Whether eSpeak-NG is installed, which the eSpeak voice and Inflect Micro
/// both need, and whether VoxCtrl can install it here.
#[tauri::command]
pub async fn espeak_status() -> crate::installer::EspeakStatus {
    crate::installer::espeak_status()
}

/// Install eSpeak-NG. The desktop asks for the administrator password.
#[tauri::command]
pub async fn install_espeak() -> Result<(), String> {
    crate::installer::install_espeak().await
}

/// Re-open the first-run wizard on demand.
///
/// Setup is not a one-time event in practice: a user changes microphone, moves
/// to a machine with a GPU, or wants to redo a hotkey they regret — and, more
/// immediately, whoever is developing the wizard needs to see it without
/// hand-editing `setup_completed` out of their config file.
#[tauri::command]
pub async fn open_setup_wizard(app: tauri::AppHandle) -> Result<(), String> {
    crate::window::open_wizard_window(&app)
}

/// Mark the first-run wizard finished and get out of the way.
///
/// The flag is written here rather than through `save_config` so that closing
/// the wizard is one atomic step: the config the wizard has been editing all
/// along is already persisted, and this only flips the bit that decides
/// whether the wizard opens again on the next launch.
#[tauri::command]
pub async fn finish_setup_wizard(
    app: tauri::AppHandle,
    state: tauri::State<'_, std::sync::Arc<crate::state::AppState>>,
    open_settings: bool,
) -> Result<(), String> {
    let updated = {
        let mut guard = state.config.lock().await;
        guard.data.ui.setup_completed = true;
        guard.save().map_err(|e| e.to_string())?;
        guard.data.clone()
    };
    let _ = app.emit("config-changed", updated);
    info!("First-run setup wizard completed");
    // The wizard's shortcut recorder silences every hotkey while it listens.
    // Whatever state it was left in, a finished wizard is not recording.
    state.set_hotkeys_inhibited(false);

    if let Some(window) = app.get_webview_window(crate::window::WIZARD_WINDOW) {
        let _ = window.hide();
        let _ = window.close();
    }
    if open_settings {
        if let Err(e) = crate::window::open_settings_window(&app) {
            tracing::error!("Could not open Settings after setup: {e}");
        }
    }
    Ok(())
}

/// Open the settings window on a specific tab. Used by the setup window so
/// "choose a different model" lands the user on the right screen instead of
/// making them find it.
#[tauri::command]
pub async fn open_settings_tab(app: tauri::AppHandle, tab: String) -> Result<(), String> {
    let existed = app.get_webview_window("settings").is_some();
    let window = crate::window::open_settings_window(&app)?;
    let _ = window.emit("focus-settings-tab", tab.clone());

    // A window built just now has no listener registered yet, so the first
    // emit lands before anything is listening. Repeating it once the frontend
    // has had a moment to mount costs nothing — selecting the same tab twice
    // is idempotent — and is the difference between landing on the right tab
    // and landing on the default one.
    if !existed {
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(700)).await;
            let _ = window.emit("focus-settings-tab", tab);
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::tilde;
    use std::path::Path;

    #[test]
    fn folders_in_the_home_folder_are_shortened() {
        let home = Some(Path::new("/home/me"));
        assert_eq!(tilde(Path::new("/home/me/.config/voxctrl"), home), "~/.config/voxctrl");
        assert_eq!(tilde(Path::new("/data/voxctrl"), home), "/data/voxctrl");
        assert_eq!(tilde(Path::new("/home/me/.config/voxctrl"), None), "/home/me/.config/voxctrl");
    }
}
