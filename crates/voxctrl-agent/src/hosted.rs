//! What a hosted VoxCtrl agent (`kind = "voxagent"`) adds to the Runs API,
//! client side only: local actions on this device's targets, the plan's usage
//! meter, and what its capabilities say about privacy. The service itself,
//! with its accounts and plans, is not part of VoxCtrl; this is how VoxCtrl
//! talks to it, the same way it talks to a Hermes it runs itself.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::Check;

/// The agent kind of the hosted VoxCtrl agent.
pub const KIND: &str = "voxagent";

/// Longest output of a local action sent back to the agent, in bytes.
pub const MAX_TOOL_OUTPUT_BYTES: usize = 4096;
/// Most targets offered on one turn.
const MAX_TARGETS: usize = 32;
/// Longest target name and description passed on, in characters.
const MAX_NAME_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 200;

/// A target on this device that the agent may ask to use: its name and what
/// it is for. What it runs (a command, a file, a socket) never leaves the device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalTarget {
    pub name: String,
    #[serde(default)]
    pub description: String,
}

/// Targets fit to send: named, deduplicated, trimmed and capped.
pub(crate) fn clean_targets(targets: &[LocalTarget]) -> Vec<LocalTarget> {
    let mut clean: Vec<LocalTarget> = Vec::new();
    for t in targets {
        let name = t.name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME_CHARS || clean.iter().any(|c| c.name == name) {
            continue;
        }
        let description = t.description.split_whitespace().collect::<Vec<_>>().join(" ");
        let description = description.chars().take(MAX_DESCRIPTION_CHARS).collect();
        clean.push(LocalTarget { name: name.to_string(), description });
        if clean.len() == MAX_TARGETS {
            break;
        }
    }
    clean
}

/// The body of `POST /v1/runs/{id}/tool_result`.
pub(crate) fn tool_result_body(request_id: &str, ok: bool, output: &str) -> Result<Value, String> {
    let request_id = request_id.trim();
    if request_id.is_empty() || request_id.len() > 128 {
        return Err("That is not a request id.".into());
    }
    Ok(json!({ "request_id": request_id, "ok": ok, "output": cut_bytes(output, MAX_TOOL_OUTPUT_BYTES) }))
}

/// `text` cut to at most `max` bytes, on a character boundary.
fn cut_bytes(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// One allowance of the plan: how much is used, of how much.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageCounter {
    pub used: u64,
    /// `None` when the plan sets no limit.
    pub limit: Option<u64>,
    pub remaining: Option<u64>,
}

impl UsageCounter {
    fn from_json(value: Option<&Value>) -> Option<Self> {
        let value = value?.as_object()?;
        let number = |key: &str| value.get(key).and_then(Value::as_u64);
        let used = number("used").unwrap_or(0);
        let limit = number("limit");
        let remaining = number("remaining").or_else(|| limit.map(|l| l.saturating_sub(used)));
        Some(Self { used, limit, remaining })
    }
}

/// The hosted agent's usage meter (`GET /v1/me/usage`). Every field is
/// optional so a newer service's answer still reads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub plan: Option<String>,
    pub period_start: Option<String>,
    pub period_end: Option<String>,
    pub turns: Option<UsageCounter>,
    pub searches: Option<UsageCounter>,
    pub fetches: Option<UsageCounter>,
    pub skills_max: Option<u64>,
}

impl Usage {
    pub fn from_json(body: &Value) -> Self {
        let text = |key: &str| body.get(key).and_then(Value::as_str).map(str::to_string);
        Self {
            plan: text("plan"),
            period_start: text("period_start"),
            period_end: text("period_end"),
            turns: UsageCounter::from_json(body.get("turns")),
            searches: UsageCounter::from_json(body.get("searches")),
            fetches: UsageCounter::from_json(body.get("fetches")),
            skills_max: body.get("skills_max").and_then(Value::as_u64),
        }
    }
}

/// Read what a hosted agent's capabilities say into `check`: its platform,
/// whether it offers local actions, and whether this VoxCtrl can talk to it.
pub(crate) fn read_capabilities(body: &Value, name: &str, sealed: bool, check: &mut Check) {
    let feature = |key: &str| body.pointer(&format!("/features/{key}")).and_then(Value::as_bool) == Some(true);
    check.platform = body.get("platform").and_then(Value::as_str).map(str::to_string);
    check.local_actions = feature("local_actions");
    if check.platform.as_deref() != Some(KIND) {
        return;
    }
    check.sealed = sealed;
    let note = match (body.get("privacy_mode").and_then(Value::as_str), sealed) {
        // Reaching here sealed means the test attestation was trusted: it
        // proves nothing about what the service runs.
        (_, true) => Some(format!(
            "{name} is end-to-end encrypted, but its attestation is a development test quote that proves nothing \
             about what it runs. Use it only for testing."
        )),
        (Some("dev"), false) => Some(format!(
            "{name} runs in developer mode: what you say is protected in transit by https only, not end-to-end \
             encrypted, and is stored unencrypted. Use it only for testing."
        )),
        _ => None,
    };
    if let Some(note) = note {
        check.warning = Some(match check.warning.take() {
            Some(w) => format!("{w} {note}"),
            None => note,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_are_names_and_descriptions_only_and_capped() {
        let many: Vec<LocalTarget> = (0..40)
            .map(|i| LocalTarget { name: format!("t{i}"), description: "  my   journal ".into() })
            .chain([LocalTarget { name: "t1".into(), description: "duplicate".into() }])
            .chain([LocalTarget { name: " ".into(), description: "nameless".into() }])
            .collect();
        let clean = clean_targets(&many);
        assert_eq!(clean.len(), MAX_TARGETS);
        assert_eq!(clean[1], LocalTarget { name: "t1".into(), description: "my journal".into() });
        let json = serde_json::to_value(&clean[0]).unwrap();
        assert_eq!(json, json!({"name": "t0", "description": "my journal"}));
    }

    #[test]
    fn tool_output_is_cut_on_a_character_boundary() {
        let long = "é".repeat(3000);
        let body = tool_result_body("la_1", true, &long).unwrap();
        let output = body["output"].as_str().unwrap();
        assert!(output.len() <= MAX_TOOL_OUTPUT_BYTES && output.len() >= MAX_TOOL_OUTPUT_BYTES - 1);
        assert!(tool_result_body(" ", true, "x").is_err());
    }

    #[test]
    fn usage_reads_whatever_the_service_sends() {
        let usage = Usage::from_json(&json!({
            "plan": "basic", "period_start": "2026-12-01", "period_end": "2027-01-01",
            "turns": {"used": 120, "limit": 2000}, "searches": {"used": 3, "limit": 300, "remaining": 297},
            "fetches": {"used": 0, "limit": 0}, "skills_max": 20, "something_new": true
        }));
        assert_eq!(usage.plan.as_deref(), Some("basic"));
        assert_eq!(usage.turns, Some(UsageCounter { used: 120, limit: Some(2000), remaining: Some(1880) }));
        assert_eq!(usage.searches.unwrap().remaining, Some(297));
        assert_eq!(usage.fetches.unwrap().remaining, Some(0));
        assert_eq!(usage.skills_max, Some(20));
        assert_eq!(Usage::from_json(&Value::Null), Usage::default());
    }

    #[test]
    fn capabilities_say_how_far_to_trust_the_service() {
        let mut dev = Check::default();
        read_capabilities(
            &json!({"platform": "voxagent", "privacy_mode": "dev", "features": {"local_actions": true}}),
            "Vox",
            false,
            &mut dev,
        );
        assert!(dev.local_actions && dev.problem.is_none() && !dev.sealed);
        assert!(dev.warning.unwrap().contains("developer mode"));

        let mut sealed = Check::default();
        read_capabilities(
            &json!({"platform": "voxagent", "privacy_mode": "prod", "features": {"sealed_transport": true}}),
            "Vox",
            true,
            &mut sealed,
        );
        assert!(sealed.sealed && sealed.problem.is_none());
        assert!(sealed.warning.unwrap().contains("test quote"));

        let mut hermes = Check::default();
        read_capabilities(&json!({"platform": "hermes-agent", "privacy_mode": "dev"}), "Hermes", false, &mut hermes);
        assert_eq!((hermes.problem, hermes.warning), (None, None));
    }
}
