//! The To-dos and Conversations tabs of the Notes window, and when skills run
//! by themselves (docs/daily.md).

use std::sync::Arc;

use tauri::State;
use voxctrl_agent::{AgentLink, Offers, PastConversation, PastMessages, Retention, SkillInfo, Todo, TodoDraft};

use crate::state::AppState;

async fn link(state: &AppState) -> Result<AgentLink, String> {
    let cfg = state.config.lock().await.data.clone();
    if !cfg.agent.enabled {
        return Err("Turn on Agent commands under Settings → Vox AI Agent first.".into());
    }
    state.agent.link(&cfg).await
}

/// What the agent offers, so that nothing it cannot do is shown.
#[tauri::command]
pub async fn daily_offers(state: State<'_, Arc<AppState>>) -> Result<Offers, String> {
    Ok(state.notes.offers())
}

/// The conversation to show because its notification was clicked, once.
#[tauri::command]
pub fn opened_conversation() -> Option<String> {
    crate::schedules::take_opened()
}

#[tauri::command]
pub async fn list_todos(state: State<'_, Arc<AppState>>) -> Result<Vec<Todo>, String> {
    link(&state).await?.direct()?.todos().await
}

/// Add a to-do (no `id`), or save what was changed on one.
#[tauri::command]
pub async fn save_todo(state: State<'_, Arc<AppState>>, id: Option<String>, todo: TodoDraft) -> Result<(), String> {
    let link = link(&state).await?;
    match id {
        Some(id) => link.direct()?.edit_todo(&id, &todo).await?,
        None => link.direct()?.create_todo(&todo).await?,
    }
    crate::reminders::refresh();
    Ok(())
}

#[tauri::command]
pub async fn finish_todo(state: State<'_, Arc<AppState>>, id: String) -> Result<(), String> {
    link(&state).await?.direct()?.finish_todo(&id).await?;
    crate::reminders::refresh();
    Ok(())
}

#[tauri::command]
pub async fn delete_todo(state: State<'_, Arc<AppState>>, id: String) -> Result<(), String> {
    link(&state).await?.direct()?.delete_todo(&id).await?;
    crate::reminders::refresh();
    Ok(())
}

#[tauri::command]
pub async fn list_conversations(state: State<'_, Arc<AppState>>) -> Result<Vec<PastConversation>, String> {
    link(&state).await?.direct()?.conversations().await
}

#[tauri::command]
pub async fn get_conversation(
    state: State<'_, Arc<AppState>>,
    id: String,
    before: Option<i64>,
) -> Result<PastMessages, String> {
    link(&state).await?.direct()?.conversation_messages(&id, before).await
}

/// The next thing said to the agent goes on with this conversation.
#[tauri::command]
pub async fn continue_conversation(state: State<'_, Arc<AppState>>, id: String) -> Result<(), String> {
    link(&state).await?.direct()?.continue_conversation(&id)
}

#[tauri::command]
pub async fn delete_conversation(state: State<'_, Arc<AppState>>, id: String) -> Result<(), String> {
    link(&state).await?.direct()?.delete_conversation(&id).await
}

/// How long the service keeps messages.
#[tauri::command]
pub async fn message_retention(state: State<'_, Arc<AppState>>) -> Result<Retention, String> {
    link(&state).await?.direct()?.retention().await
}

#[tauri::command]
pub async fn set_message_retention(state: State<'_, Arc<AppState>>, days: u32) -> Result<Retention, String> {
    link(&state).await?.direct()?.set_retention(days).await
}

/// Settings → Vox AI Agent → Skills → Schedule: when the skill runs by itself
/// (a five-field cron line), or `None` for only when asked.
#[tauri::command]
pub async fn schedule_agent_skill(
    config: voxctrl_config::AppConfig,
    id: String,
    schedule: Option<String>,
) -> Result<SkillInfo, String> {
    let saved = crate::agent::schedule_skill(&config, &id, schedule.as_deref()).await?;
    crate::schedules::refresh();
    Ok(saved)
}
