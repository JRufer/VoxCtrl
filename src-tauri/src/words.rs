//! Keeps the custom dictionary the same on the user's devices through their
//! account (docs/synced-words.md), while "Sync with my account" is on.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::Emitter;
use voxctrl_agent::WordBase;
use voxctrl_config::AppConfig;

use crate::state::AppState;

const TICK: Duration = Duration::from_secs(2);
/// The list has to be left alone this long first, so that no half-typed word is sent.
const QUIET: Duration = Duration::from_secs(5);
/// How often another device's changes are asked for.
const EVERY: Duration = Duration::from_secs(5 * 60);
/// How soon a sync that failed is tried again.
const RETRY: Duration = Duration::from_secs(60);
/// How long a list written here has to stand before it counts as agreed. An
/// open Settings window may still save the list it had, without the new words;
/// taken as agreed, those words would then look like ones the user removed.
const SETTLE: Duration = Duration::from_millis(1500);

static PROBLEM: Mutex<Option<String>> = Mutex::new(None);

/// Why the last sync did not work.
#[tauri::command]
pub fn words_sync_problem() -> Option<String> {
    PROBLEM.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn set_problem(problem: Option<String>) {
    let mut now = PROBLEM.lock().unwrap_or_else(|e| e.into_inner());
    if *now != problem {
        *now = problem;
        if let Some(app) = crate::window::get_app_handle() {
            let _ = app.emit("words-sync-changed", now.clone());
        }
    }
}

/// The agreed list, and whose it is.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
struct Agreed {
    account: String,
    base: WordBase,
}

fn file() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("voxctrl").join("words.json")
}

/// The list agreed with `account`; none with another one, so nothing is removed on its word.
fn load(file: &Path, account: &str) -> WordBase {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str::<Agreed>(&text).ok())
        .filter(|agreed| agreed.account == account)
        .map(|agreed| agreed.base)
        .unwrap_or_default()
}

fn save(file: &Path, agreed: &Agreed) {
    let written = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(file, serde_json::to_string(agreed).unwrap_or_default()));
    if let Err(e) = written {
        tracing::warn!("Words: what was synced could not be saved: {e}");
    }
}

fn account(cfg: &AppConfig) -> String {
    format!("{}|{}", cfg.agent.url, cfg.account.username)
}

/// When to sync.
#[derive(Default)]
struct Pace {
    /// The list as last seen, and since when.
    seen: Option<(Vec<String>, Instant)>,
    /// The last try: when, and the list it left, if it worked.
    tried: Option<(Instant, Option<Vec<String>>)>,
}

impl Pace {
    fn due(&mut self, words: &[String], now: Instant) -> bool {
        if self.seen.as_ref().is_none_or(|(seen, _)| seen != words) {
            // The list VoxCtrl starts with has not just been typed.
            let since = if self.seen.is_some() { now } else { now.checked_sub(QUIET).unwrap_or(now) };
            self.seen = Some((words.to_vec(), since));
        }
        let quiet = self.seen.as_ref().is_some_and(|(_, since)| now.duration_since(*since) >= QUIET);
        quiet
            && match &self.tried {
                None => true,
                Some((at, Some(left))) => left != words || now.duration_since(*at) >= EVERY,
                Some((at, None)) => now.duration_since(*at) >= RETRY,
            }
    }
}

pub fn spawn(state: Arc<AppState>) {
    tokio::spawn(async move {
        let file = file();
        let mut pace = Pace::default();
        loop {
            let (on, words) = {
                let cfg = state.config.lock().await;
                (cfg.data.features.sync_vocabulary, cfg.data.features.custom_vocabulary.clone())
            };
            if !on {
                // Turned on again, the lists are combined as the first time.
                pace = Pace::default();
                set_problem(None);
                if file.exists() {
                    let _ = std::fs::remove_file(&file);
                }
            } else if state.notes.offers().words && crate::account::agent_unlocked() && pace.due(&words, Instant::now())
            {
                let left = match sync(&state, &file, &words).await {
                    Ok(left) => {
                        set_problem(None);
                        left
                    }
                    Err(problem) => {
                        tracing::warn!("Words: the list could not be synced");
                        set_problem(Some(problem));
                        None
                    }
                };
                pace.tried = Some((Instant::now(), left));
            }
            tokio::time::sleep(TICK).await;
        }
    });
}

/// One sync. The list it left, or `None` when the user changed it meanwhile.
async fn sync(state: &Arc<AppState>, file: &Path, words: &[String]) -> Result<Option<Vec<String>>, String> {
    let cfg = state.config.lock().await.data.clone();
    if !cfg.agent.enabled {
        return Err("Turn on Agent commands under Settings → Vox AI Agent first.".into());
    }
    let account = account(&cfg);
    let link = state.agent.link(&cfg).await?;
    let synced = link.direct()?.sync_words(words, &load(file, &account)).await?;
    if !write(state, words, &synced.words).await? {
        return Ok(None);
    }
    if synced.words != words {
        tokio::time::sleep(SETTLE).await;
        if state.config.lock().await.data.features.custom_vocabulary != synced.words {
            return Ok(None);
        }
    }
    save(file, &Agreed { account, base: synced.base });
    Ok(Some(synced.words))
}

/// Put `new` in the settings if the list there is still `old`.
async fn write(state: &Arc<AppState>, old: &[String], new: &[String]) -> Result<bool, String> {
    let mut guard = state.config.lock().await;
    if guard.data.features.custom_vocabulary != old || !guard.data.features.sync_vocabulary {
        return Ok(false);
    }
    if old == new {
        return Ok(true);
    }
    guard.data.features.custom_vocabulary = new.to_vec();
    guard.save().map_err(|e| e.to_string())?;
    let cfg = guard.data.clone();
    drop(guard);
    let _ = state.inference_config_tx.send(Arc::new(cfg.clone()));
    if let Some(app) = crate::window::get_app_handle() {
        let _ = app.emit("config-changed", cfg);
    }
    tracing::info!("Words: {} words after a sync", new.len());
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn syncs_at_start_after_a_change_and_now_and_then() {
        let start = Instant::now() + Duration::from_secs(3600);
        let at = |secs| start + Duration::from_secs(secs);
        let mut pace = Pace::default();
        assert!(pace.due(&words(&["Kenz"]), at(0)));
        pace.tried = Some((at(0), Some(words(&["Kenz"]))));
        assert!(!pace.due(&words(&["Kenz"]), at(60)));
        // Being typed: only once it has been left alone.
        assert!(!pace.due(&words(&["Kenz", "Way"]), at(62)));
        assert!(!pace.due(&words(&["Kenz", "Waylin"]), at(66)));
        assert!(!pace.due(&words(&["Kenz", "Waylin"]), at(70)));
        assert!(pace.due(&words(&["Kenz", "Waylin"]), at(71)));
        // It failed: not at every tick.
        pace.tried = Some((at(71), None));
        assert!(!pace.due(&words(&["Kenz", "Waylin"]), at(100)));
        assert!(pace.due(&words(&["Kenz", "Waylin"]), at(131)));
        pace.tried = Some((at(131), Some(words(&["Kenz", "Waylin"]))));
        assert!(!pace.due(&words(&["Kenz", "Waylin"]), at(400)));
        assert!(pace.due(&words(&["Kenz", "Waylin"]), at(431)));
    }

    #[test]
    fn another_account_starts_with_nothing_agreed() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("voxctrl").join("words.json");
        assert_eq!(load(&file, "a"), WordBase::default());
        let base = WordBase { words: words(&["Kenz"]), version: 3 };
        save(&file, &Agreed { account: "a".into(), base: base.clone() });
        assert_eq!(load(&file, "a"), base);
        assert_eq!(load(&file, "b"), WordBase::default());
        std::fs::write(&file, "broken").unwrap();
        assert_eq!(load(&file, "a"), WordBase::default());
    }
}
