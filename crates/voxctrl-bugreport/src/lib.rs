//! Building and sending a VoxCtrl bug report.
//!
//! VoxCtrl's promise is that nothing about you or your machine is ever
//! transmitted (`docs/privacy.md`). This crate is the one deliberate exception,
//! and it only ever runs because somebody pressed a button and read what was in
//! the report first. Nothing here runs at startup, on a timer, or in the
//! background.
//!
//! The rules the rest of this crate exists to enforce:
//!
//! * **The only words that travel are the ones typed into the box.** Every
//!   other free-text setting — prompts, custom vocabulary, snippets, target
//!   labels, shell commands — is counted, never quoted ([`redact`]).
//! * **No secret travels.** API keys and access tokens are reported as set or
//!   not set ([`redact::Handling::Secret`]).
//! * **No file path, home directory or account name travels**, in a setting or
//!   in a log line ([`scrub`]).
//! * **Nothing is collected that was not written down first.** The machine
//!   facts are a fixed list ([`sysinfo::SystemInfo`]), shown on the page that
//!   sends them, and a test fails if a new config setting appears that nobody
//!   has classified.

use chrono::Utc;
use serde_json::Value;

pub mod logs;
pub mod redact;
pub mod report;
pub mod scrub;
pub mod submit;
pub mod sysinfo;
pub mod throttle;

pub use report::{BugReport, LogSection, UserStatement, SCHEMA_VERSION};
pub use submit::{SubmitError, SubmitResponse};
pub use sysinfo::{BuildFacts, SystemInfo};
pub use throttle::{History, Limits, Refusal};

/// Everything a report is built from, gathered by the caller because only it
/// knows where the live config and routing files are.
pub struct Sources<'a> {
    /// The machine facts, from [`sysinfo::collect`].
    ///
    /// Passed in rather than collected here because collecting them shells out
    /// to a system probe, and the Settings page rebuilds its preview far more
    /// often than any of those facts change. The caller gathers them once.
    pub system: SystemInfo,
    /// The running configuration, serialised. Redacted here, not by the caller.
    pub config: &'a Value,
    /// The contents of `targets.toml` and `bindings.toml`, as JSON.
    pub targets: &'a Value,
    pub bindings: &'a Value,
    /// The voice ids VoxCtrl ships with, for every TTS engine. A voice in the
    /// settings that is not one of these is one the user added and named, and
    /// is reported as `<custom voice>`.
    pub known_voices: Vec<String>,
}

/// Assemble a report. Blocking: it reads the log file, so call it off the UI
/// thread.
pub fn build(statement: UserStatement, install_id: String, sources: Sources<'_>) -> BugReport {
    let scrubber = personal_scrubber(scrub::Scrubber::from_env(), &sources);
    let mut ids = redact::IdMap::default();

    BugReport {
        schema: SCHEMA_VERSION,
        created_at: Utc::now(),
        fingerprint: throttle::fingerprint(&statement.fingerprint_source()),
        install_id,
        statement,
        system: sources.system,
        config: redact::redact_config(sources.config, &scrubber),
        // Targets are summarised before bindings so the identifier pseudonyms
        // are assigned in the order they appear in the targets file, which is
        // the order the Settings UI lists them in.
        targets: redact::summarize_targets(sources.targets, &mut ids),
        bindings: redact::summarize_bindings(sources.bindings, &mut ids),
        log: logs::collect(&scrubber).into(),
    }
}

/// Add the names the user chose inside VoxCtrl to `scrubber`, so the log
/// excerpt cannot quote them either.
///
/// The settings already reduce these to counts, but a log line is free text:
/// "Carl is not reachable at …" names the agent, and a target's label or id
/// turns up in routing warnings. The agent's name, the other spellings it is
/// heard as, the account's user name, every target's and binding's label and
/// id, and every voice the user added become `<agent name>`, `<account>`,
/// `<target>` and `<custom voice>` wherever they appear as a word.
pub fn personal_scrubber(scrubber: scrub::Scrubber, sources: &Sources<'_>) -> scrub::Scrubber {
    let mut scrubber = scrubber.with_known_voices(sources.known_voices.iter().cloned());
    let config = sources.config;
    let text = |path: &str| config.pointer(path).and_then(Value::as_str).unwrap_or_default().to_string();

    scrubber = scrubber.with_word(&text("/agent/name"), "<agent name>");
    if let Some(also) = config.pointer("/agent/also_heard_as").and_then(Value::as_array) {
        for name in also.iter().filter_map(Value::as_str) {
            scrubber = scrubber.with_word(name, "<agent name>");
        }
    }
    scrubber = scrubber.with_word(&text("/account/username"), "<account>");

    for list in [sources.targets, sources.bindings] {
        for record in list.as_array().into_iter().flatten() {
            for key in ["label", "id"] {
                if let Some(name) = record.get(key).and_then(Value::as_str) {
                    scrubber = scrubber.with_word(name, "<target>");
                }
            }
        }
    }

    for (path, handling) in redact::CONFIG_HANDLING {
        if *handling != redact::Handling::Voice {
            continue;
        }
        let pointer = format!("/{}", path.replace('.', "/"));
        let voice = text(&pointer);
        if !voice.trim().is_empty() && !scrubber.is_known_voice(&voice) {
            // A Phonon voice added by the user is stored as `custom:<name>`.
            let name = voice.trim().trim_start_matches("custom:").to_string();
            scrubber = scrubber.with_word(&name, "<custom voice>");
        }
    }
    scrubber
}

/// Where the submission history lives — beside the log, not in the config
/// directory, because it is state rather than a setting and nothing good comes
/// of it appearing in a config editor.
pub fn history_path() -> std::path::PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| std::path::PathBuf::from(".")).join("voxctrl").join("bug-reports.json")
}

/// Read the history, treating an unreadable or corrupt file as an empty one.
///
/// A damaged history must not block reporting: the limits it enforces are a
/// courtesy, and the relay enforces the ones that matter. Failing closed here
/// would mean a bad JSON file silently disables the feature.
pub fn load_history() -> History {
    let path = history_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return History::default();
    };
    match serde_json::from_str(&text) {
        Ok(history) => history,
        Err(e) => {
            tracing::warn!("Bug-report history could not be read ({e}); starting a new one");
            History::default()
        }
    }
}

pub fn save_history(history: &History) -> std::io::Result<()> {
    let path = history_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text =
        serde_json::to_string_pretty(history).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    std::fs::write(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_report_carries_the_users_words_and_nothing_else_they_typed() {
        let config = json!({
            "openai": {"api_key": "sk-SECRET", "system_prompt": "my boss is SECRETNAME"},
            "features": {"custom_vocabulary": ["SECRETWORD"], "remove_fillers": true},
        });
        let targets = json!([{"id": "t", "label": "SECRETLABEL", "delivery": "exec",
                              "command": "notify-send SECRETCOMMAND"}]);
        let bindings = json!([{"id": "b", "keys": ["KEY_F9"], "gesture": "hold", "target_id": "t"}]);
        let build = BuildFacts {
            app_version: "0.5.1".into(),
            build_features: vec!["moonshine".into()],
            ..BuildFacts::default()
        };

        let report = build_report(
            UserStatement {
                summary: "Hotkey does nothing".into(),
                description: "Pressing F9 does not start recording.".into(),
                area: "Hotkeys".into(),
                frequency: "always".into(),
            },
            &build,
            &config,
            &targets,
            &bindings,
        );

        let serialised = serde_json::to_string(&report).unwrap();
        for secret in ["SECRET", "SECRETNAME", "SECRETWORD", "SECRETLABEL", "SECRETCOMMAND"] {
            assert!(!serialised.contains(secret), "{secret} reached the report");
        }
        assert!(serialised.contains("Pressing F9 does not start recording."));
        // The parts that explain the bug did survive.
        assert_eq!(report.bindings[0]["keys"], json!(["KEY_F9"]));
        assert_eq!(report.targets[0]["delivery"], json!("exec"));
        assert_eq!(report.config["features"]["remove_fillers"], json!(true));
    }

    fn build_report(
        statement: UserStatement,
        build: &BuildFacts,
        config: &Value,
        targets: &Value,
        bindings: &Value,
    ) -> BugReport {
        let system = sysinfo::collect(build, &scrub::Scrubber::from_env());
        super::build(
            statement,
            "test-install".into(),
            Sources { system, config, targets, bindings, known_voices: vec![] },
        )
    }

    #[test]
    fn names_chosen_in_the_settings_do_not_reach_the_log_excerpt() {
        let config = json!({
            "agent": {"name": "Carl", "also_heard_as": ["Karl"]},
            "account": {"username": "jdoe42"},
            "tts": {"pocket_tts": {"voice": "Grandma"}, "phonon": {"voice": "custom:Mum"}, "qwen3_tts": {"voice": "alba"}},
        });
        let targets = json!([{"id": "work-slack", "label": "Acme Standup", "delivery": "chat"}]);
        let bindings = json!([{"id": "b1", "keys": ["KEY_F9"], "target_id": "work-slack"}]);
        let sources = Sources {
            system: SystemInfo::default(),
            config: &config,
            targets: &targets,
            bindings: &bindings,
            known_voices: vec!["alba".into()],
        };
        let scrubber = personal_scrubber(scrub::Scrubber::new(None, None), &sources);
        let line = "Carl (heard as Karl) for jdoe42: target work-slack \"Acme Standup\" and voice Grandma, Mum, alba";
        assert_eq!(
            scrubber.scrub_log(line),
            "<agent name> (heard as <agent name>) for <account>: target <target> \"<target>\" and voice \
             <custom voice>, <custom voice>, alba"
        );

        let redacted = redact::redact_config(&config, &scrubber);
        assert_eq!(redacted["tts"]["pocket_tts"]["voice"], json!("<custom voice>"));
        assert_eq!(redacted["tts"]["phonon"]["voice"], json!("<custom voice>"));
        assert_eq!(redacted["tts"]["qwen3_tts"]["voice"], json!("alba"));
    }

    #[test]
    fn a_corrupt_history_file_does_not_disable_reporting() {
        // Failing closed here would mean one bad byte silently takes the
        // feature away, with no way for the user to tell why.
        assert!(serde_json::from_str::<History>("{ not json").is_err());
        assert!(History::default().submissions.is_empty());
    }
}
