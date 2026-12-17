//! Reminders and timers the hosted agent set ("remind me at 5 to call mum",
//! "set a 10 minute timer"): fetched from the agent, or through the VoxCtrl
//! server, after every turn and every few minutes, and shown as a desktop
//! notification when due (docs/agents.md, "Reminders and timers").

use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::Notify;
use voxctrl_agent::Alarm;

use crate::state::AppState;

/// How often the list is fetched when nothing else asks for it.
const FETCH_EVERY: Duration = Duration::from_secs(5 * 60);
/// The longest sleep between looks at the clock.
const TICK: Duration = Duration::from_secs(30);

static REFRESH: Notify = Notify::const_new();

/// Fetch the list again now: a turn may have set or changed a reminder.
pub fn refresh() {
    REFRESH.notify_one();
}

pub fn spawn(state: Arc<AppState>) {
    tokio::spawn(async move {
        let mut alarm = Alarm::default();
        let mut fetched: Option<Instant> = None;
        let mut warned = false;
        let mut name = String::new();
        loop {
            let cfg = state.config.lock().await.data.clone();
            if !cfg.agent.enabled || !crate::account::agent_unlocked() {
                alarm.update(Vec::new());
            } else if fetched.is_none_or(|at| at.elapsed() >= FETCH_EVERY) {
                fetched = Some(Instant::now());
                // An agent that cannot be reached is the Settings page's to report.
                if let Ok(link) = state.agent.link(&cfg).await {
                    match link.reminders().await {
                        Ok(list) => {
                            if !list.is_empty() {
                                tracing::info!("Agent: {} reminder(s) and timer(s) to come", list.len());
                            }
                            name = link.name().to_string();
                            alarm.update(list);
                            warned = false;
                        }
                        // Hermes sets none, and an old server cannot pass them
                        // on: said once, not every five minutes.
                        Err(e) => {
                            if !warned {
                                tracing::info!("Agent: no reminders from the agent: {e}");
                            }
                            warned = true;
                        }
                    }
                }
            }
            let now = chrono::Utc::now();
            for reminder in alarm.due(now) {
                let (title, body) = reminder.notification(&name);
                tracing::info!("Agent: a {} is due", if reminder.timer { "timer" } else { "reminder" });
                voxctrl_inject::show_lasting_notification(&title, &body);
            }
            let until_next = alarm.next(now).and_then(|at| (at - now).to_std().ok()).map_or(TICK, |d| d.min(TICK));
            tokio::select! {
                _ = tokio::time::sleep(until_next) => {}
                _ = REFRESH.notified() => fetched = None,
            }
        }
    });
}
