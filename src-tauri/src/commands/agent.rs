//! The AI agent conversation: what the overlay and Settings ask for.

use std::sync::Arc;

use tauri::State;

use crate::state::AppState;

/// The agent card now on the overlay, for an overlay window that has just
/// mounted and missed the event that put it there.
#[tauri::command]
pub fn agent_card(state: State<'_, Arc<AppState>>) -> Option<crate::agent::AgentCard> {
    state.agent.card()
}

/// Settings → Agent → Test connection, for the settings as they are on
/// screen (saved or not).
#[tauri::command]
pub async fn check_agent(config: voxctrl_config::AppConfig) -> Result<crate::agent::AgentCheck, String> {
    Ok(crate::agent::check(&config).await)
}

/// Settings → Vox AI Agent → Usage, for a hosted agent: the plan's allowance,
/// used and left.
#[tauri::command]
pub async fn agent_usage(config: voxctrl_config::AppConfig) -> Result<voxctrl_agent::Usage, String> {
    crate::agent::usage(&config).await
}

/// Settings → Account → Devices: Vox AI's encrypted data keys as this computer sees them.
#[tauri::command]
pub async fn agent_devices(config: voxctrl_config::AppConfig) -> Result<crate::agent::AgentDevices, String> {
    crate::agent::devices(&config).await
}

/// Settings → Account → Devices → Make a recovery code: shown once.
#[tauri::command]
pub async fn agent_new_recovery_code(config: voxctrl_config::AppConfig) -> Result<String, String> {
    crate::agent::new_recovery_code(&config).await
}

/// Settings → Account → Devices → Approve a new device, with the code it shows.
#[tauri::command]
pub async fn agent_approve_device(config: voxctrl_config::AppConfig, code: String) -> Result<(), String> {
    crate::agent::approve_device(&config, &code).await
}

/// Settings → Account → Devices → Use my recovery code, on a computer that has no copy yet.
#[tauri::command]
pub async fn agent_use_recovery_code(config: voxctrl_config::AppConfig, code: String) -> Result<(), String> {
    crate::agent::use_recovery_code(&config, &code).await
}

/// Settings → Vox AI Agent → soul.md, for a hosted agent: the text it uses now
/// (its default when the user has written none), to fill the editor.
#[tauri::command]
pub async fn agent_soul(config: voxctrl_config::AppConfig) -> Result<voxctrl_agent::Soul, String> {
    crate::agent::soul(&config).await
}

/// Settings → Vox AI Agent → soul.md → Reload: save the edited text; the next
/// question to the agent uses it.
#[tauri::command]
pub async fn save_agent_soul(
    config: voxctrl_config::AppConfig,
    text: String,
    max_chars: Option<usize>,
) -> Result<voxctrl_agent::Soul, String> {
    let max = max_chars.unwrap_or(voxctrl_agent::hosted::DEFAULT_MAX_SOUL_CHARS);
    crate::agent::save_soul(&config, &text, max).await
}

/// Settings → Vox AI Agent → Memory, for a hosted agent: the facts it keeps (the
/// user's memory file), to fill the editor.
#[tauri::command]
pub async fn agent_memory(config: voxctrl_config::AppConfig) -> Result<voxctrl_agent::MemoryFile, String> {
    crate::agent::memory(&config).await
}

/// Settings → Vox AI Agent → Memory → Save: replace the memory file; the next
/// question to the agent uses it.
#[tauri::command]
pub async fn save_agent_memory(
    config: voxctrl_config::AppConfig,
    text: String,
    max_chars: Option<usize>,
) -> Result<voxctrl_agent::MemoryFile, String> {
    let max = max_chars.unwrap_or(voxctrl_agent::hosted::DEFAULT_MAX_MEMORY_CHARS);
    crate::agent::save_memory(&config, &text, max).await
}

/// Settings → Vox AI Agent → Skills, for a hosted agent: the skills the user
/// taught it, and the plan's limit.
#[tauri::command]
pub async fn agent_skills(config: voxctrl_config::AppConfig) -> Result<voxctrl_agent::SkillList, String> {
    crate::agent::skills(&config).await
}

/// Settings → Vox AI Agent → Skills → Edit: one skill's `SKILL.md` text.
#[tauri::command]
pub async fn agent_skill(config: voxctrl_config::AppConfig, id: String) -> Result<voxctrl_agent::SkillText, String> {
    crate::agent::skill(&config, &id).await
}

/// Settings → Vox AI Agent → Skills → Save: a new skill (no `id`) or an edited
/// one, refused when it changed elsewhere since `expected_version`.
#[tauri::command]
pub async fn save_agent_skill(
    config: voxctrl_config::AppConfig,
    id: Option<String>,
    skill_md: String,
    expected_version: Option<i64>,
) -> Result<voxctrl_agent::SkillInfo, String> {
    crate::agent::save_skill(&config, id.as_deref(), &skill_md, expected_version).await
}

/// Settings → Vox AI Agent → Skills → Delete skill, once the user has confirmed:
/// the skill and its history are gone for good.
#[tauri::command]
pub async fn delete_agent_skill(config: voxctrl_config::AppConfig, id: String) -> Result<(), String> {
    crate::agent::delete_skill(&config, &id).await
}

/// Settings → Vox AI Agent → Skills → Browse skills: the ready-made ones.
/// Empty when the agent has none to offer, and the button is not shown.
#[tauri::command]
pub async fn agent_gallery(config: voxctrl_config::AppConfig) -> Result<Vec<voxctrl_agent::GallerySkill>, String> {
    crate::agent::gallery(&config).await
}

/// Browse skills → Add: copy a ready-made skill into the user's own.
#[tauri::command]
pub async fn add_gallery_skill(
    config: voxctrl_config::AppConfig,
    slug: String,
) -> Result<voxctrl_agent::SkillInfo, String> {
    crate::agent::add_gallery_skill(&config, &slug).await
}

/// Settings → AI Agent → Back up your agent → Export all: save everything
/// the hosted agent keeps (soul.md, memory, skills, to-dos, settings,
/// conversations) to the file the user picked.
#[tauri::command]
pub async fn export_agent(config: voxctrl_config::AppConfig, path: String) -> Result<String, String> {
    crate::agent::export_all(&config, std::path::Path::new(&path)).await
}

/// Settings → AI Agent → Back up your agent → Import: restore an export
/// file. Adds what is missing; never deletes.
#[tauri::command]
pub async fn import_agent(
    config: voxctrl_config::AppConfig,
    path: String,
) -> Result<voxctrl_agent::ImportReport, String> {
    crate::agent::import_all(&config, std::path::Path::new(&path)).await
}

/// Stop the reply being spoken; asked twice, stop the agent's run.
#[tauri::command]
pub async fn agent_stop(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    crate::agent::stop(state.inner()).await;
    Ok(())
}

/// End the conversation and close the reply window.
#[tauri::command]
pub async fn agent_end(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    crate::agent::end(state.inner()).await;
    Ok(())
}
