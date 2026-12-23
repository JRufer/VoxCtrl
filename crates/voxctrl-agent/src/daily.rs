//! The to-do list and the past conversations a hosted agent keeps
//! (docs/daily.md): `/v1/tasks`, `/v1/conversations` and how long messages are
//! kept (`/v1/me/settings`).

use chrono::{DateTime, Utc};
use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{Agent, Clock};

/// One to-do, as the agent keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Todo {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub notes: Option<String>,
    /// When; for a repeating one, the next time.
    #[serde(default)]
    pub due_at: Option<DateTime<Utc>>,
    /// `daily`, `weekdays`, `weekly` or `monthly`.
    #[serde(default)]
    pub repeat: Option<String>,
    /// `timer` for a countdown, which is not a to-do.
    #[serde(default, skip_serializing)]
    created_from: String,
}

/// What the person entered for a to-do.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct TodoDraft {
    pub title: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub due_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub repeat: Option<String>,
}

/// A past conversation, to tell it from the others.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PastConversation {
    pub session_id: String,
    /// How its first message starts.
    #[serde(default)]
    pub preview: Option<String>,
    pub last_used_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PastMessage {
    pub seq: i64,
    /// `user` or `assistant`.
    pub role: String,
    pub content: String,
}

/// Messages of a conversation, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PastMessages {
    pub messages: Vec<PastMessage>,
    /// Ask for the ones before this for more; `None` when these are the first.
    pub before: Option<i64>,
}

/// How many days messages are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retention {
    #[serde(rename = "message_retention_days")]
    pub days: u32,
    #[serde(rename = "max_message_retention_days")]
    pub max: u32,
}

/// An id that goes into a path: nothing that could change which path it is.
fn plain_id(id: &str) -> Result<&str, String> {
    let ok = (1..=128).contains(&id.len())
        && id.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.:".contains(&c))
        && !id.contains("..")
        && id != ".";
    ok.then_some(id).ok_or_else(|| "That is not an id.".to_string())
}

impl Agent {
    /// The open to-dos: with a due time first, soonest first. Timers are not among them.
    pub async fn todos(&self) -> Result<Vec<Todo>, String> {
        let body = self.daily(Method::GET, "/v1/tasks?status=open", None).await?;
        let mut todos: Vec<Todo> = self.part(&body, "tasks")?;
        todos.retain(|t| t.created_from != "timer");
        todos.sort_by_key(|t| (t.due_at.is_none(), t.due_at));
        Ok(todos)
    }

    pub async fn create_todo(&self, todo: &TodoDraft) -> Result<(), String> {
        let mut body = self.todo_body(todo)?;
        if todo.repeat.is_none() {
            body.as_object_mut().map(|b| b.remove("repeat"));
        }
        self.daily(Method::POST, "/v1/tasks", Some(&body)).await.map(|_| ())
    }

    /// Save what the person changed. A due time cannot be taken away again:
    /// the service keeps the one it has.
    pub async fn edit_todo(&self, id: &str, todo: &TodoDraft) -> Result<(), String> {
        let body = self.todo_body(todo)?;
        self.daily(Method::PATCH, &format!("/v1/tasks/{}", plain_id(id)?), Some(&body)).await.map(|_| ())
    }

    fn todo_body(&self, todo: &TodoDraft) -> Result<Value, String> {
        let title = todo.title.trim();
        if title.is_empty() {
            return Err("Write what there is to do.".into());
        }
        if todo.repeat.is_some() && todo.due_at.is_none() {
            return Err("A to-do that repeats needs a date and time.".into());
        }
        let mut body = json!({ "title": title, "notes": todo.notes.trim(), "repeat": todo.repeat });
        if let Some(due) = todo.due_at {
            body["due_at"] = json!(due);
        }
        // A repeat keeps its time of day when the clocks change.
        if let (Some(_), Some(zone)) = (&todo.repeat, Clock::local().time_zone) {
            body["time_zone"] = json!(zone);
        }
        Ok(body)
    }

    /// Tick a to-do. One that repeats moves to its next time.
    pub async fn finish_todo(&self, id: &str) -> Result<(), String> {
        let path = format!("/v1/tasks/{}", plain_id(id)?);
        self.daily(Method::PATCH, &path, Some(&json!({ "status": "done" }))).await.map(|_| ())
    }

    pub async fn delete_todo(&self, id: &str) -> Result<(), String> {
        self.forget(&format!("/v1/tasks/{}", plain_id(id)?)).await
    }

    /// The past conversations, newest first.
    pub async fn conversations(&self) -> Result<Vec<PastConversation>, String> {
        let body = self.daily(Method::GET, "/v1/conversations", None).await?;
        self.part(&body, "conversations")
    }

    /// The newest messages of a conversation, or the ones `before` a message.
    pub async fn conversation_messages(&self, session_id: &str, before: Option<i64>) -> Result<PastMessages, String> {
        let mut path = format!("/v1/conversations/{}/messages", plain_id(session_id)?);
        if let Some(before) = before {
            path.push_str(&format!("?before={before}"));
        }
        self.read(self.daily(Method::GET, &path, None).await?)
    }

    pub async fn delete_conversation(&self, session_id: &str) -> Result<(), String> {
        self.forget(&format!("/v1/conversations/{}", plain_id(session_id)?)).await?;
        let mut current = self.conversation.lock().unwrap();
        if current.as_ref().is_some_and(|c| c.session_id == session_id) {
            *current = None;
        }
        Ok(())
    }

    /// Make the next turn go on with a past conversation.
    pub fn continue_conversation(&self, session_id: &str) -> Result<(), String> {
        let session_id = plain_id(session_id)?.to_string();
        *self.conversation.lock().unwrap() =
            Some(crate::Conversation { session_id, last_used: std::time::Instant::now() });
        Ok(())
    }

    pub async fn retention(&self) -> Result<Retention, String> {
        self.read(self.daily(Method::GET, "/v1/me/settings", None).await?)
    }

    /// Keep messages for `days`; older ones are deleted by the service.
    pub async fn set_retention(&self, days: u32) -> Result<Retention, String> {
        let body = json!({ "message_retention_days": days });
        self.read(self.daily(Method::PUT, "/v1/me/settings", Some(&body)).await?)
    }

    async fn daily(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value, String> {
        self.hosted_call(self.api(method, path, &[], body).await?)
    }

    /// Delete something; already gone is what was wanted.
    async fn forget(&self, path: &str) -> Result<(), String> {
        match self.api(Method::DELETE, path, &[], None).await? {
            (404, _) => Ok(()),
            answer => self.hosted_call(answer).map(|_| ()),
        }
    }

    fn read<T: DeserializeOwned>(&self, body: Value) -> Result<T, String> {
        serde_json::from_value(body).map_err(|_| format!("{} gave an answer that could not be read.", self.name))
    }

    fn part<T: DeserializeOwned>(&self, body: &Value, key: &str) -> Result<T, String> {
        self.read(body.get(key).cloned().unwrap_or(Value::Null))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fake_voxagent, KEY, SIMPLE_REPLY};
    use crate::{hosted, AgentConfig};
    use std::sync::Arc;

    async fn agent() -> (Arc<Agent>, Arc<crate::testing::Seen>) {
        let (url, seen) = fake_voxagent(SIMPLE_REPLY).await;
        let config = AgentConfig { kind: hosted::KIND.into(), url, api_key: KEY.into(), ..AgentConfig::default() };
        (Arc::new(Agent::prepare(&config).await.unwrap()), seen)
    }

    #[tokio::test]
    async fn todos_are_listed_without_timers_and_changed() {
        let (agent, seen) = agent().await;
        let todos = agent.todos().await.unwrap();
        assert_eq!(todos.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["t1", "t3"], "due ones first");
        let due = todos[0].due_at;
        let draft = |title: &str, repeat: Option<&str>| TodoDraft {
            title: title.into(),
            due_at: due,
            repeat: repeat.map(Into::into),
            ..TodoDraft::default()
        };
        agent.create_todo(&draft(" Water the plants ", Some("weekly"))).await.unwrap();
        agent.create_todo(&draft("Once", None)).await.unwrap();
        agent.edit_todo("t1", &draft("Call dad", None)).await.unwrap();
        agent.finish_todo("t1").await.unwrap();
        agent.delete_todo("t3").await.unwrap();
        let sent = seen.tasks.lock().unwrap().clone();
        assert_eq!(sent[0]["title"], "Water the plants");
        assert_eq!(sent[0]["repeat"], "weekly");
        assert!(sent[1].get("repeat").is_none() && sent[1].get("time_zone").is_none());
        let changed = seen.changed.lock().unwrap().clone();
        assert_eq!(changed[0].0, "PATCH /v1/tasks/t1");
        assert!(changed[0].1["repeat"].is_null() && changed[0].1.get("repeat").is_some(), "stops a repeat");
        assert_eq!(changed[1].1, json!({"status": "done"}));
        assert_eq!(changed[2].0, "DELETE /v1/tasks/t3");
        // Refused before it is sent.
        assert!(agent.create_todo(&draft("  ", None)).await.is_err());
        let undated = TodoDraft { title: "x".into(), repeat: Some("daily".into()), ..TodoDraft::default() };
        assert!(agent.create_todo(&undated).await.unwrap_err().contains("date"));
        assert!(agent.delete_todo("../me").await.is_err());
    }

    #[tokio::test]
    async fn a_past_conversation_is_read_continued_and_deleted() {
        let (agent, seen) = agent().await;
        let past = agent.conversations().await.unwrap();
        assert_eq!(past[0].session_id, "s1");
        let page = agent.conversation_messages("s1", None).await.unwrap();
        assert_eq!((page.messages[1].role.as_str(), page.before), ("assistant", Some(3)));
        assert_eq!(agent.conversation_messages("s1", page.before).await.unwrap().before, None);
        agent.continue_conversation("s1").unwrap();
        let mut events = agent.start_turn("And then?".into(), false);
        while events.recv().await.is_some() {}
        assert_eq!(seen.runs.lock().unwrap()[0]["session_id"], "s1");
        agent.delete_conversation("s1").await.unwrap();
        assert!(!agent.end_conversation(), "a deleted conversation is not gone on with");
    }

    #[tokio::test]
    async fn how_long_messages_are_kept_can_be_shortened() {
        let (agent, _) = agent().await;
        assert_eq!(agent.retention().await.unwrap(), Retention { days: 90, max: 90 });
        assert_eq!(agent.set_retention(7).await.unwrap().days, 7);
    }
}
