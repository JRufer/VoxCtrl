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
/// Most targets offered at once. An agent says how many it takes
/// (`features.local_targets_max`).
pub const MAX_TARGETS: usize = 512;
/// What an agent or account server that doesn't say takes; a longer list is
/// refused whole.
pub const OLD_MAX_TARGETS: usize = 32;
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

/// How many targets the agent with these capabilities takes on a turn.
pub(crate) fn target_limit(capabilities: &Value) -> usize {
    capabilities
        .pointer("/features/local_targets_max")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .map_or(OLD_MAX_TARGETS, |n| n.min(MAX_TARGETS))
}

/// Whether an answer with this status may mean that the list was too long:
/// refused for its length (400), or for the size of the request (413).
pub fn may_be_too_many(status: u16, targets: usize) -> bool {
    targets > OLD_MAX_TARGETS && matches!(status, 400 | 413)
}

/// Targets fit to send: named, deduplicated, trimmed and capped.
pub fn clean_targets(targets: &[LocalTarget]) -> Vec<LocalTarget> {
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

/// Longest soul.md a hosted agent takes when its answer does not say.
pub const DEFAULT_MAX_SOUL_CHARS: usize = 4000;

/// The user's soul.md on a hosted agent (`GET/PUT /v1/me/soul`): how they
/// want it to sound. One per account, shared by all their devices; the
/// agent reads it on every turn, so a saved change shapes the next reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Soul {
    /// The text the agent uses now: the service's default when `is_default`.
    pub text: String,
    /// The user has not written one.
    pub is_default: bool,
    /// When it was last saved (RFC 3339).
    pub updated_at: Option<String>,
    /// The longest text the agent takes, in characters.
    pub max_chars: usize,
}

impl Soul {
    /// Read the agent's answer; `None` when it holds no soul.md.
    pub fn from_json(body: &Value) -> Option<Self> {
        Some(Self {
            text: body.get("soul")?.as_str()?.to_string(),
            is_default: body.get("default").and_then(Value::as_bool).unwrap_or(false),
            updated_at: body.get("updated_at").and_then(Value::as_str).map(str::to_string),
            max_chars: body
                .get("max_chars")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(DEFAULT_MAX_SOUL_CHARS),
        })
    }

    /// The same shape the agent answers with, for a VoxCtrl server to pass on.
    pub fn to_json(&self) -> Value {
        json!({
            "soul": self.text,
            "default": self.is_default,
            "updated_at": self.updated_at,
            "max_chars": self.max_chars,
        })
    }
}

/// Longest memory file a hosted agent takes when its answer does not say.
pub const DEFAULT_MAX_MEMORY_CHARS: usize = 6000;

/// The user's memory file on a hosted agent (`GET/PUT /v1/me/memory`): the
/// facts they told it to keep (about them, places, important dates). One per
/// account, shared by all their devices; the agent sees all of it on every
/// turn and adds to it when told something worth keeping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryFile {
    /// The Markdown text; empty when nothing is saved.
    pub text: String,
    /// When it was last saved (RFC 3339); `None` when never.
    pub updated_at: Option<String>,
    /// The longest text the agent takes, in characters.
    pub max_chars: usize,
}

impl MemoryFile {
    /// Read the agent's answer; `None` when it holds no memory file.
    pub fn from_json(body: &Value) -> Option<Self> {
        Some(Self {
            text: body.get("memory")?.as_str()?.to_string(),
            updated_at: body.get("updated_at").and_then(Value::as_str).map(str::to_string),
            max_chars: body
                .get("max_chars")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(DEFAULT_MAX_MEMORY_CHARS),
        })
    }

    /// The same shape the agent answers with, for a VoxCtrl server to pass on.
    pub fn to_json(&self) -> Value {
        json!({
            "memory": self.text,
            "updated_at": self.updated_at,
            "max_chars": self.max_chars,
        })
    }
}

/// The body of `PUT /v1/me/memory`, refused here when the text is too long.
pub fn memory_body(text: &str, max_chars: usize) -> Result<Value, String> {
    let n = text.trim().chars().count();
    if n > max_chars {
        return Err(format!("The memory file is {n} characters; the most is {max_chars}."));
    }
    Ok(json!({ "memory": text }))
}

/// The body of `PUT /v1/me/soul`, refused here when the text is too long so
/// the user hears why without a round trip.
pub fn soul_body(text: &str, max_chars: usize) -> Result<Value, String> {
    let n = text.trim().chars().count();
    if n > max_chars {
        return Err(format!("Your soul.md is {n} characters; the most is {max_chars}."));
    }
    Ok(json!({ "soul": text }))
}

/// Largest body a hosted agent takes on `POST /v1/me/import`.
pub const MAX_IMPORT_BYTES: usize = 1024 * 1024;

/// What `POST /v1/me/import` restored, and why it left anything out (each
/// reason is a sentence for the person).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    #[serde(default)]
    pub soul: bool,
    #[serde(default)]
    pub settings: bool,
    #[serde(default)]
    pub memory: bool,
    #[serde(default)]
    pub memories: u64,
    #[serde(default)]
    pub tasks: u64,
    #[serde(default)]
    pub skills_added: u64,
    #[serde(default)]
    pub skills_updated: u64,
    #[serde(default)]
    pub skipped: Vec<String>,
}

impl ImportReport {
    /// Read the agent's answer; `None` when it is not an import report.
    pub fn from_json(body: &Value) -> Option<Self> {
        let imported = body.get("imported")?.as_object()?;
        let flag = |k: &str| imported.get(k).and_then(Value::as_bool).unwrap_or(false);
        let count = |k: &str| imported.get(k).and_then(Value::as_u64).unwrap_or(0);
        Some(Self {
            soul: flag("soul"),
            settings: flag("settings"),
            memory: flag("memory"),
            memories: count("memories"),
            tasks: count("tasks"),
            skills_added: count("skills_added"),
            skills_updated: count("skills_updated"),
            skipped: body
                .get("skipped")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default(),
        })
    }

    /// The same shape the agent answers with, for a VoxCtrl server to pass on.
    pub fn to_json(&self) -> Value {
        json!({
            "imported": {
                "soul": self.soul,
                "settings": self.settings,
                "memory": self.memory,
                "memories": self.memories,
                "tasks": self.tasks,
                "skills_added": self.skills_added,
                "skills_updated": self.skills_updated,
            },
            "skipped": self.skipped,
        })
    }
}

/// Whether `body` is an agent export (`POST /v1/me/export`).
pub fn is_export(body: &Value) -> bool {
    body.get("format").and_then(Value::as_str).is_some_and(|f| f.starts_with("voxagent-export-"))
}

/// The body of `POST /v1/me/import` from an export file's text: the export
/// without its conversations, which the agent does not restore and which
/// would make the body too large. Refused here when it is not an export.
pub fn import_body(file_text: &str) -> Result<Value, String> {
    let not_export = "That file is not an agent export. Choose a file made by Export all.";
    let mut body: Value = serde_json::from_str(file_text).map_err(|_| not_export.to_string())?;
    if !is_export(&body) {
        return Err(not_export.into());
    }
    if let Some(o) = body.as_object_mut() {
        o.remove("conversations");
    }
    let n = serde_json::to_vec(&body).map(|v| v.len()).unwrap_or(usize::MAX);
    if n > MAX_IMPORT_BYTES {
        return Err(format!(
            "That export is {} KB without its conversations; the agent takes at most {} KB.",
            n / 1024,
            MAX_IMPORT_BYTES / 1024
        ));
    }
    Ok(body)
}

/// Longest `SKILL.md` a hosted agent takes, in bytes.
pub const MAX_SKILL_BYTES: usize = 16 * 1024;

/// One of the skills the user taught a hosted agent (`GET /v1/skills`): what
/// Settings lists. The text itself comes with [`SkillText`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Offered to the model; a skill turned off is kept but not used.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Store version, from 1; saving with it refuses a change made elsewhere since.
    #[serde(default)]
    pub version: i64,
    /// Set when it was copied from the gallery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gallery_slug: Option<String>,
    /// When it runs by itself (five-field cron); the user's devices run it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

fn yes() -> bool {
    true
}

/// The user's skills and the plan's limit on how many they may keep.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillList {
    pub skills: Vec<SkillInfo>,
    pub limit: Option<i64>,
    /// How many may run on a schedule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_limit: Option<i64>,
}

impl SkillList {
    /// Read `GET /v1/skills`; `None` when the answer holds no list.
    pub fn from_json(body: &Value) -> Option<Self> {
        let skills = body.get("skills")?.as_array()?;
        Some(Self {
            skills: skills.iter().filter_map(|s| serde_json::from_value(s.clone()).ok()).collect(),
            limit: body.get("limit").and_then(Value::as_i64),
            scheduled_limit: body.get("scheduled_limit").and_then(Value::as_i64),
        })
    }
}

/// One skill with its `SKILL.md` text (`GET /v1/skills/{id}`), to edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillText {
    pub skill: SkillInfo,
    pub skill_md: String,
}

/// A skill id as the agent gives them (a UUID): nothing else goes into a path.
pub fn valid_skill_id(id: &str) -> bool {
    id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// A ready-made skill the user can add (`GET /v1/gallery`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GallerySkill {
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
}

impl GallerySkill {
    /// The skills in the answer, without any whose slug could not be asked for.
    pub fn list(body: &Value) -> Vec<Self> {
        let skills = body.get("skills").and_then(Value::as_array);
        skills
            .into_iter()
            .flatten()
            .filter_map(|s| serde_json::from_value::<Self>(s.clone()).ok())
            .filter(|s| valid_slug(&s.slug))
            .collect()
    }
}

/// A gallery skill's slug: nothing else goes into a path.
pub fn valid_slug(slug: &str) -> bool {
    (1..=64).contains(&slug.len()) && slug.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// The body that saves a `SKILL.md` (`POST /v1/skills`, or `PUT
/// /v1/skills/{id}` with the version it was loaded at), refused here when it
/// is empty or too long so the user hears why without a round trip.
pub fn skill_body(skill_md: &str, expected_version: Option<i64>) -> Result<Value, String> {
    if skill_md.trim().is_empty() {
        return Err("The skill is empty. Write its name, description and instructions.".into());
    }
    let n = skill_md.len();
    if n > MAX_SKILL_BYTES {
        return Err(format!("The skill is {n} bytes; the most is {MAX_SKILL_BYTES}."));
    }
    let mut body = json!({ "skill_md": skill_md });
    if let Some(v) = expected_version {
        body["expected_version"] = json!(v);
    }
    Ok(body)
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
    fn a_soul_reads_from_the_agent_and_back() {
        let body =
            json!({"soul": "Be brief.", "default": false, "updated_at": "2026-12-11T10:00:00Z", "max_chars": 4000});
        let soul = Soul::from_json(&body).unwrap();
        assert_eq!(soul.text, "Be brief.");
        assert!(!soul.is_default);
        assert_eq!(soul.updated_at.as_deref(), Some("2026-12-11T10:00:00Z"));
        assert_eq!(soul.to_json(), body);
        // An older or odd answer still reads; none at all is None.
        let soul = Soul::from_json(&json!({"soul": "x"})).unwrap();
        assert_eq!(soul.max_chars, DEFAULT_MAX_SOUL_CHARS);
        assert!(Soul::from_json(&json!({"error": "nope"})).is_none());
    }

    #[test]
    fn a_memory_file_reads_from_the_agent_and_back() {
        let body =
            json!({"memory": "## Places\n- Home: Huntsville", "updated_at": "2026-12-17T10:00:00Z", "max_chars": 6000});
        let m = MemoryFile::from_json(&body).unwrap();
        assert_eq!(m.text, "## Places\n- Home: Huntsville");
        assert_eq!(m.to_json(), body);
        let m = MemoryFile::from_json(&json!({"memory": "", "updated_at": null})).unwrap();
        assert_eq!((m.max_chars, m.updated_at), (DEFAULT_MAX_MEMORY_CHARS, None));
        assert!(MemoryFile::from_json(&json!({"soul": "x"})).is_none());
        assert_eq!(memory_body("hi", 10).unwrap(), json!({"memory": "hi"}));
        assert!(memory_body(&"x".repeat(11), 10).unwrap_err().contains("11 characters; the most is 10"));
    }

    #[test]
    fn a_soul_over_the_limit_is_refused_before_sending() {
        assert_eq!(soul_body("  hi  ", 10).unwrap(), json!({"soul": "  hi  "}));
        assert!(soul_body(&"x".repeat(11), 10).unwrap_err().contains("11 characters; the most is 10"));
    }

    #[test]
    fn skills_read_from_the_agent_and_a_save_is_checked_first() {
        let body = json!({"limit": 20, "skills": [
            {"id": "6f1c2a9e-0000-4000-8000-000000000001", "name": "standup", "description": "Morning summary",
             "enabled": false, "version": 3, "gallery_slug": "standup", "created_at": "2026-12-01T00:00:00Z",
             "updated_at": "2026-12-02T00:00:00Z"},
            {"id": "6f1c2a9e-0000-4000-8000-000000000002", "name": "groceries"}]});
        let list = SkillList::from_json(&body).unwrap();
        assert_eq!(list.limit, Some(20));
        assert_eq!(list.skills.len(), 2);
        assert!(!list.skills[0].enabled);
        assert_eq!(list.skills[0].version, 3);
        assert_eq!(list.skills[0].gallery_slug.as_deref(), Some("standup"));
        assert!(list.skills[1].enabled);
        assert!(SkillList::from_json(&json!({"error": "nope"})).is_none());

        assert!(valid_skill_id("6f1c2a9e-0000-4000-8000-000000000001"));
        assert!(!valid_skill_id("../me/soul"));
        assert!(!valid_skill_id(""));

        assert_eq!(skill_body("---\nname: a\n---\nx", None).unwrap(), json!({"skill_md": "---\nname: a\n---\nx"}));
        assert_eq!(skill_body("x", Some(2)).unwrap()["expected_version"], 2);
        assert!(skill_body("  \n", None).unwrap_err().contains("empty"));
        assert!(skill_body(&"x".repeat(MAX_SKILL_BYTES + 1), None).unwrap_err().contains("the most is 16384"));
    }

    #[test]
    fn targets_are_names_and_descriptions_only_and_capped() {
        let many: Vec<LocalTarget> = (0..MAX_TARGETS + 8)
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

    #[test]
    fn an_import_leaves_out_conversations_and_refuses_other_files() {
        let file =
            r#"{"format":"voxagent-export-v2","soul":"Be brief.","conversations":[{"session_id":"s"}],"skills":[]}"#;
        let body = import_body(file).unwrap();
        assert_eq!(body["soul"], "Be brief.");
        assert!(body.get("conversations").is_none());
        assert!(import_body("{\"soul\":\"x\"}").unwrap_err().contains("not an agent export"));
        assert!(import_body("not json").unwrap_err().contains("not an agent export"));
        let big = format!(r#"{{"format":"voxagent-export-v2","soul":"{}"}}"#, "x".repeat(MAX_IMPORT_BYTES));
        assert!(import_body(&big).unwrap_err().contains("at most 1024 KB"));
    }

    #[test]
    fn an_import_report_reads_and_writes_the_agents_shape() {
        let body = json!({"imported": {"soul": true, "memories": 2, "tasks": 1, "skills_added": 3,
                          "skills_updated": 1, "settings": false}, "skipped": ["Skill x: bad."]});
        let r = ImportReport::from_json(&body).unwrap();
        assert!(r.soul && !r.settings && !r.memory);
        assert_eq!((r.memories, r.tasks, r.skills_added, r.skills_updated), (2, 1, 3, 1));
        assert_eq!(r.skipped, vec!["Skill x: bad.".to_string()]);
        assert_eq!(ImportReport::from_json(&r.to_json()), Some(r));
        assert!(ImportReport::from_json(&json!({"error": {}})).is_none());
    }
}
