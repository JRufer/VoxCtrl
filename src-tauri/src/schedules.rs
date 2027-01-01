//! Skills that run by themselves, such as a morning briefing
//! (docs/daily.md). The service keeps each skill's
//! schedule but runs nothing: this computer does, when the user turned on
//! "Run on this computer". The reply is a notification; clicking it opens the
//! conversation and reads it aloud.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use tauri::Emitter;
use tokio::sync::Notify;
use voxctrl_agent::schedule::Planner;

use crate::state::AppState;

/// How often the skills are fetched when nothing else asks for it.
const FETCH_EVERY: Duration = Duration::from_secs(5 * 60);
/// The longest sleep between looks at the clock.
const TICK: Duration = Duration::from_secs(20);
/// The most of a reply a notification shows.
const SHOWN_CHARS: usize = 240;

static REFRESH: Notify = Notify::const_new();
/// The conversation the Notes window is to show when it opens.
static OPENED: Mutex<Option<String>> = Mutex::new(None);

/// Fetch the skills again now: one may have a new schedule.
pub fn refresh() {
    REFRESH.notify_one();
}

/// The conversation a clicked notification was about, once.
pub fn take_opened() -> Option<String> {
    OPENED.lock().unwrap_or_else(|e| e.into_inner()).take()
}

fn file() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("voxctrl").join("schedules.json")
}

/// The time each skill last ran for.
fn load(file: &Path) -> HashMap<String, DateTime<Utc>> {
    std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn save(file: &Path, ran: &HashMap<String, DateTime<Utc>>) {
    let written = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(file, serde_json::to_string(ran).unwrap_or_default()));
    if let Err(e) = written {
        tracing::warn!("Schedules: what has run could not be saved: {e}");
    }
}

pub fn spawn(state: Arc<AppState>) {
    tokio::spawn(async move {
        let file = file();
        let mut planner = Planner::new(load(&file));
        let mut fetched: Option<Instant> = None;
        loop {
            let cfg = state.config.lock().await.data.clone();
            if !cfg.agent.run_schedules {
                planner.off(Utc::now());
            } else if cfg.agent.enabled && crate::account::agent_unlocked() && state.notes.offers().skill_schedules {
                if fetched.is_none_or(|at| at.elapsed() >= FETCH_EVERY) {
                    fetched = Some(Instant::now());
                    if let Ok(link) = state.agent.link(&cfg).await {
                        if let Ok(list) = link.skills().await {
                            planner.update(list.skills, Utc::now());
                        }
                    }
                }
                run_due(&state, &mut planner, &file).await;
            }
            tokio::select! {
                _ = tokio::time::sleep(TICK) => {}
                _ = REFRESH.notified() => fetched = None,
            }
        }
    });
}

/// Run every skill whose time has come, one after the other.
async fn run_due(state: &Arc<AppState>, planner: &mut Planner, file: &Path) {
    for (skill, at) in planner.due(&chrono::Local::now()) {
        // Written down first: whatever happens, it does not run twice.
        planner.started(&skill.id, at);
        save(file, planner.ran());
        if let Some(app) = crate::window::get_app_handle() {
            // After a night's sleep the account's token may have run out.
            crate::account::renew_if_due(&app).await;
        }
        let cfg = state.config.lock().await.data.clone();
        let ran = match state.agent.link(&cfg).await {
            Ok(link) => link.run_scheduled(&skill.name).await.map(|ran| (ran, link.name().to_string())),
            Err(e) => Err(e),
        };
        let title = title(&skill.name);
        let (started, reply) = match ran {
            Ok((ran, agent)) => (ran.started, ran.reply.map(|reply| (ran.session_id, agent, reply))),
            Err(problem) => (false, Err(problem)),
        };
        match reply {
            Ok((session_id, agent, reply)) => {
                tracing::info!("Schedules: a skill ran, {} characters back", reply.chars().count());
                crate::reminders::refresh();
                show(state, &title, session_id, agent, reply);
            }
            Err(problem) if started || planner.refused(&skill.id, at, Utc::now()) => {
                tracing::warn!("Schedules: a skill did not run");
                voxctrl_inject::show_notification(&title, &format!("It did not run this time. {problem}"));
            }
            Err(_) => {
                save(file, planner.ran());
                tracing::info!("Schedules: a skill could not start; trying again shortly");
            }
        }
    }
}

/// "morning-briefing" as a notification's title.
fn title(name: &str) -> String {
    let words = name.replace(['-', '_'], " ");
    let mut chars = words.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn show(state: &Arc<AppState>, title: &str, session_id: String, agent: String, reply: String) {
    let spoken = voxctrl_agent::speakable(&reply);
    let mut body: String = spoken.chars().take(SHOWN_CHARS).collect();
    if body.len() < spoken.len() {
        body.push('…');
    }
    let (state, rt) = (state.clone(), tokio::runtime::Handle::current());
    voxctrl_inject::show_opening_notification(title, &body, move || {
        *OPENED.lock().unwrap_or_else(|e| e.into_inner()) = Some(session_id);
        if let Some(app) = crate::window::get_app_handle() {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                crate::window::open_from_main_thread(&handle, |app| {
                    if let Err(e) = crate::window::open_notes_window(app) {
                        tracing::error!("Could not open Notes: {e}");
                    }
                    // For a window that was open already.
                    let _ = app.emit("show-conversation", ());
                });
            });
        }
        rt.spawn(async move {
            if state.config.lock().await.data.agent.speak_replies {
                crate::agent::say(&state, &agent, &spoken).await;
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skills_name_reads_as_a_title() {
        assert_eq!(title("morning-briefing"), "Morning briefing");
        assert_eq!(title(""), "");
    }

    #[test]
    fn what_has_run_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("voxctrl").join("schedules.json");
        assert!(load(&file).is_empty());
        let ran = HashMap::from([("a".to_string(), Utc::now())]);
        save(&file, &ran);
        assert_eq!(load(&file), ran);
        std::fs::write(&file, "broken").unwrap();
        assert!(load(&file).is_empty());
    }
}
