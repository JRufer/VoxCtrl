//! The Notes window (tray → Notes): recording, reading and reusing notes.

use std::sync::Arc;

use tauri::State;
use voxctrl_notes::Note;

use crate::state::AppState;

const GONE: &str = "That note is gone.";

#[tauri::command]
pub async fn list_notes(state: State<'_, Arc<AppState>>) -> Result<crate::notes::View, String> {
    Ok(crate::notes::view(&state))
}

#[tauri::command]
pub async fn get_note(state: State<'_, Arc<AppState>>, id: String) -> Result<Note, String> {
    state.notes.store.find(&id).ok_or_else(|| GONE.into())
}

#[tauri::command]
pub async fn start_notes(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    crate::notes::start(state.inner()).await
}

#[tauri::command]
pub async fn stop_notes(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    crate::notes::stop(&state);
    Ok(())
}

/// Try again to have the notes written, after it failed. Answers at once; the
/// window follows `notes-changed`.
#[tauri::command]
pub async fn write_notes(state: State<'_, Arc<AppState>>, id: String) -> Result<(), String> {
    let state = state.inner().clone();
    tokio::spawn(async move { crate::notes::write(&state, &id).await });
    Ok(())
}

/// Put the ticked suggestions on the to-do list.
#[tauri::command]
pub async fn add_note_todos(state: State<'_, Arc<AppState>>, id: String, picked: Vec<usize>) -> Result<Note, String> {
    crate::notes::add_todos(state.inner(), &id, &picked).await
}

#[tauri::command]
pub async fn delete_note(state: State<'_, Arc<AppState>>, id: String) -> Result<(), String> {
    state.notes.store.delete(&id).map_err(|e| format!("{e:#}"))?;
    crate::notes::changed(&state);
    Ok(())
}

/// The whole note as Markdown, to copy. `title` is for one without its own.
#[tauri::command]
pub async fn note_markdown(state: State<'_, Arc<AppState>>, id: String, title: String) -> Result<String, String> {
    state.notes.store.find(&id).map(|n| n.markdown(&title)).ok_or_else(|| GONE.into())
}

/// Save as Markdown, to the file the user picked.
#[tauri::command]
pub async fn save_note(state: State<'_, Arc<AppState>>, id: String, title: String, path: String) -> Result<(), String> {
    let note = state.notes.store.find(&id).ok_or(GONE)?;
    std::fs::write(&path, note.markdown(&title)).map_err(|e| format!("The file could not be written: {e}"))
}

/// Open the Notes window.
#[tauri::command]
pub async fn open_notes(app: tauri::AppHandle) -> Result<(), String> {
    crate::window::open_notes_window(&app)
}
