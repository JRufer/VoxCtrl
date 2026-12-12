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

/// Settings → AI Agent → Usage, for a hosted agent: the plan's allowance,
/// used and left.
#[tauri::command]
pub async fn agent_usage(config: voxctrl_config::AppConfig) -> Result<voxctrl_agent::Usage, String> {
    crate::agent::usage(&config).await
}

/// Settings → AI Agent → soul.md, for a hosted agent: the text it uses now
/// (its default when the user has written none), to fill the editor.
#[tauri::command]
pub async fn agent_soul(config: voxctrl_config::AppConfig) -> Result<voxctrl_agent::Soul, String> {
    crate::agent::soul(&config).await
}

/// Settings → AI Agent → soul.md → Reload: save the edited text; the next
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
