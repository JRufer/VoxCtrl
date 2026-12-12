//! Reminders and timers the hosted agent set (docs/agents.md, "Reminders and
//! timers"). The agent keeps them as tasks with a due time; this device fetches
//! them (`GET /v1/tasks`, or a VoxCtrl server's `GET /v1/agent/reminders`) and
//! shows a notification when one is due. Nothing is pushed: the app asks.

use std::collections::HashSet;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A reminder that fires no later than this after its time is still shown; an
/// older one (the computer was off) is not.
pub const LATE_GRACE: Duration = Duration::from_secs(15 * 60);

/// One reminder or timer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reminder {
    /// The agent's task id.
    pub id: String,
    /// What to remind the person of ("Call mum", "Timer: pasta (10 minutes)").
    pub title: String,
    /// When.
    pub due_at: DateTime<Utc>,
    /// A countdown timer rather than a reminder.
    #[serde(default)]
    pub timer: bool,
}

impl Reminder {
    /// `(title, body)` of the notification.
    pub fn notification(&self, agent: &str) -> (String, String) {
        if self.timer {
            let what = self.title.strip_prefix("Timer: ").unwrap_or(&self.title);
            ("Timer done".to_string(), format!("{what} · {agent}"))
        } else {
            ("Reminder".to_string(), format!("{} · {agent}", self.title))
        }
    }
}

/// The open tasks with a due time still worth showing, from a hosted agent's
/// `GET /v1/tasks` answer (`{"tasks": [{id, title, status, due_at?, created_from}]}`),
/// soonest first.
pub fn from_tasks(body: &Value, now: DateTime<Utc>) -> Vec<Reminder> {
    let mut out: Vec<Reminder> = body
        .get("tasks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|t| t.get("status").and_then(Value::as_str).unwrap_or("open") == "open")
        .filter_map(|t| {
            let due = DateTime::parse_from_rfc3339(t.get("due_at")?.as_str()?).ok()?.with_timezone(&Utc);
            let title: String = t.get("title")?.as_str()?.chars().filter(|c| !c.is_control()).take(300).collect();
            Some(Reminder {
                id: t.get("id")?.as_str()?.to_string(),
                title: title.trim().to_string(),
                due_at: due,
                timer: t.get("created_from").and_then(Value::as_str) == Some("timer"),
            })
        })
        .filter(|r| r.due_at + LATE_GRACE > now && !r.title.is_empty())
        .collect();
    out.sort_by_key(|r| r.due_at);
    out
}

/// Which reminders are due, each once.
#[derive(Debug, Default)]
pub struct Alarm {
    known: Vec<Reminder>,
    shown: HashSet<(String, DateTime<Utc>)>,
}

impl Alarm {
    /// Replace the list with a fresh fetch. A reminder moved to a new time
    /// shows again at the new time.
    pub fn update(&mut self, reminders: Vec<Reminder>) {
        self.known = reminders;
    }

    /// The reminders due at `now` that have not been shown yet; each is
    /// returned once. One more than [`LATE_GRACE`] late is dropped.
    pub fn due(&mut self, now: DateTime<Utc>) -> Vec<Reminder> {
        let mut out = Vec::new();
        for r in &self.known {
            if r.due_at <= now && r.due_at + LATE_GRACE > now && self.shown.insert((r.id.clone(), r.due_at)) {
                out.push(r.clone());
            }
        }
        out
    }

    /// The next time something is due, to sleep until.
    pub fn next(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.known.iter().map(|r| r.due_at).filter(|d| *d > now).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn open_tasks_with_a_due_time_are_reminders() {
        let body = json!({"tasks": [
            {"id": "a", "title": "Call mum", "status": "open", "due_at": "2026-12-12T09:00:00-06:00", "created_from": "chat"},
            {"id": "b", "title": "Timer: pasta (10 minutes)", "status": "open", "due_at": "2026-12-12T15:10:00Z", "created_from": "timer"},
            {"id": "c", "title": "No time", "status": "open", "created_from": "chat"},
            {"id": "d", "title": "Done one", "status": "done", "due_at": "2026-12-12T16:00:00Z"},
            {"id": "e", "title": "Long gone", "status": "open", "due_at": "2026-12-11T09:00:00Z"},
            {"id": "f", "title": "Bad time", "status": "open", "due_at": "tomorrow"}
        ]});
        let now = at("2026-12-12T14:00:00Z");
        let r = from_tasks(&body, now);
        // Soonest first: 9:00 in Chicago is 15:00 UTC, before the timer at 15:10.
        assert_eq!(r.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(r[0].due_at, at("2026-12-12T15:00:00Z"));
        assert!(!r[0].timer && r[1].timer);
        assert_eq!(r[0].notification("Vox"), ("Reminder".into(), "Call mum · Vox".into()));
        assert_eq!(r[1].notification("Vox"), ("Timer done".into(), "pasta (10 minutes) · Vox".into()));
        assert!(from_tasks(&json!({"error": "x"}), now).is_empty());
    }

    #[test]
    fn each_reminder_goes_off_once_and_not_long_after() {
        let r = |id: &str, due: &str| Reminder { id: id.into(), title: id.into(), due_at: at(due), timer: false };
        let mut alarm = Alarm::default();
        alarm.update(vec![r("a", "2026-12-12T15:00:00Z"), r("b", "2026-12-12T16:00:00Z")]);
        assert!(alarm.due(at("2026-12-12T14:59:59Z")).is_empty());
        assert_eq!(alarm.next(at("2026-12-12T14:59:59Z")), Some(at("2026-12-12T15:00:00Z")));
        assert_eq!(alarm.due(at("2026-12-12T15:00:30Z")).len(), 1);
        assert!(alarm.due(at("2026-12-12T15:01:00Z")).is_empty());
        // A fresh fetch does not show it again; moved to a new time, it does.
        alarm.update(vec![r("a", "2026-12-12T15:00:00Z"), r("b", "2026-12-12T16:00:00Z")]);
        assert!(alarm.due(at("2026-12-12T15:02:00Z")).is_empty());
        alarm.update(vec![r("a", "2026-12-12T15:30:00Z"), r("b", "2026-12-12T16:00:00Z")]);
        assert_eq!(alarm.due(at("2026-12-12T15:30:00Z"))[0].id, "a");
        // Far too late (the computer was asleep): not shown.
        assert!(alarm.due(at("2026-12-12T16:20:00Z")).is_empty());
    }
}
