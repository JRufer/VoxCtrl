//! What a hosted agent offers beyond conversation: notes on a recording
//! (`POST /v1/notes`) and adding a to-do without a turn (`POST /v1/tasks`).
//! See docs/recording-notes.md.

use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};
use voxctrl_notes::Summary;

use crate::{error_message, hosted, Agent};

/// The service gives the model 90 seconds; a little more for the way there and back.
const NOTES_TIMEOUT: Duration = Duration::from_secs(100);

/// What the agent says it offers (`features` of `GET /v1/capabilities`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Offers {
    /// Notes on a recording's transcript.
    pub recording_notes: bool,
    /// To-dos added from an app.
    pub task_create: bool,
    /// To-dos that come back daily, on weekdays, weekly or monthly.
    pub task_repeat: bool,
    /// Past conversations can be read.
    pub conversation_messages: bool,
    /// Skills that run by themselves, on this device.
    pub skill_schedules: bool,
    /// One word list for all the user's devices.
    pub words: bool,
}

impl Agent {
    /// Ask what this agent offers. Anything but a hosted agent offers none of it.
    pub async fn offers(&self) -> Result<Offers, String> {
        if self.kind != hosted::KIND {
            return Ok(Offers::default());
        }
        let body = self.hosted_call(self.api(reqwest::Method::GET, "/v1/capabilities", &[], None).await?)?;
        let feature = |key: &str| body.pointer(&format!("/features/{key}")).and_then(Value::as_bool) == Some(true);
        Ok(Offers {
            recording_notes: feature("recording_notes"),
            task_create: feature("task_create"),
            task_repeat: feature("task_repeat"),
            conversation_messages: feature("conversation_messages"),
            skill_schedules: feature("skill_schedules"),
            words: feature("words_api"),
        })
    }

    /// Notes on (a piece of) a transcript. Costs a turn of the plan.
    pub async fn recording_notes(&self, transcript: &str) -> Result<Summary, String> {
        self.notes_call(json!({ "transcript": transcript })).await
    }

    /// One set of notes from the notes on a long transcript's pieces. Costs a turn too.
    pub async fn combine_notes(&self, pieces: &[Summary]) -> Result<Summary, String> {
        self.notes_call(json!({ "notes": pieces })).await
    }

    async fn notes_call(&self, body: Value) -> Result<Summary, String> {
        let answer = self.api_within(NOTES_TIMEOUT, reqwest::Method::POST, "/v1/notes", &[], Some(&body)).await?;
        let notes: Summary = serde_json::from_value(self.hosted_call(answer)?)
            .map_err(|_| format!("{} gave an answer without notes.", self.name))?;
        if notes.summary.trim().is_empty() {
            return Err(format!("{} gave empty notes.", self.name));
        }
        Ok(notes)
    }

    /// Put `title` on the user's to-do list.
    pub async fn add_task(&self, title: &str) -> Result<(), String> {
        let body = json!({ "title": title });
        self.hosted_call(self.api(reqwest::Method::POST, "/v1/tasks", &[], Some(&body)).await?).map(|_| ())
    }

    pub(crate) fn hosted_call(&self, (status, answer): (u16, Value)) -> Result<Value, String> {
        if !(200..300).contains(&status) {
            return Err(format!("{}: {}", self.name, error_message(&answer, status)));
        }
        Ok(answer)
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::{fake_hermes, fake_voxagent, KEY, OVER_LIMIT, SIMPLE_REPLY};
    use crate::{hosted, Agent, AgentConfig};

    async fn agent(url: &str, kind: &str) -> Agent {
        Agent::prepare(&AgentConfig {
            kind: kind.into(),
            name: "Vox".into(),
            url: url.into(),
            api_key: KEY.into(),
            ..AgentConfig::default()
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn notes_and_todos_go_to_the_hosted_agent() {
        let (url, seen) = fake_voxagent(SIMPLE_REPLY).await;
        let agent = agent(&url, hosted::KIND).await;
        let offers = agent.offers().await.unwrap();
        assert!(offers.recording_notes && offers.task_create && offers.conversation_messages);
        let notes = agent.recording_notes("We ship on Friday.").await.unwrap();
        assert_eq!(notes.todos, vec!["Write the notes"]);
        agent.combine_notes(&[notes.clone(), notes.clone()]).await.unwrap();
        let bodies = seen.notes.lock().unwrap().clone();
        assert_eq!(bodies[0], serde_json::json!({"transcript": "We ship on Friday."}));
        assert_eq!(bodies[1]["notes"][1]["title"], "Release");
        agent.add_task(&notes.todos[0]).await.unwrap();
        assert_eq!(seen.tasks.lock().unwrap()[0]["title"], "Write the notes");
        // Out of turns: the service's own words.
        assert!(agent.recording_notes(OVER_LIMIT).await.unwrap_err().contains("Upgrade to Plus"));
    }

    #[tokio::test]
    async fn another_agent_offers_none_of_it() {
        let (url, _) = fake_hermes(SIMPLE_REPLY).await;
        assert_eq!(agent(&url, "hermes").await.offers().await.unwrap(), crate::Offers::default());
    }
}
