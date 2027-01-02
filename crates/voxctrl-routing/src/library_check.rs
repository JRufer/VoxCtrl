//! The rules every command in the Output Command Library (`library/commands`,
//! docs/routing.md "The command library") has to meet.
//!
//! The app shows these as safe to add, so a file that breaks a rule fails here
//! rather than on someone's computer.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use serde::Deserialize;
use voxctrl_commands::{
    parse_agent_command, parse_field_command_after_wake_word, parse_plain_target_command, parse_target_command,
    WakeWords,
};

use crate::exec_line::{fill_web_address, has_placeholder, CommandLine};
use crate::models::{DeliveryType, OutputTarget, SpokenWords};
use crate::targets::target_names;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    title: String,
    about: String,
    say: Vec<String>,
    sample: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    tags: Vec<String>,
    #[serde(default = "both")]
    platforms: Vec<String>,
    #[serde(default)]
    needs: HashMap<String, Vec<Vec<String>>>,
    #[serde(default)]
    settings: Vec<Setting>,
    target: serde_json::Map<String, serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Setting {
    key: String,
    label: String,
    value: Option<String>,
    example: Option<String>,
    #[allow(dead_code)]
    hint: Option<String>,
    kind: Option<String>,
    /// Where the app takes the first value from, if the person has set it up.
    from: Option<String>,
    #[serde(default)]
    options: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    value: String,
}

fn both() -> Vec<String> {
    vec!["linux".into(), "windows".into()]
}

/// Programs a library command may start. A shell, or anything that runs its
/// arguments as code, never belongs here.
const PROGRAMS: &[&str] = &["notify-send", "systemd-run"];
/// Windows programs an Open command may start. Pages of the Settings app are
/// fine too.
const WINDOWS_APPS: &[&str] = &["calc.exe", "mspaint.exe", "notepad.exe", "taskmgr.exe"];

/// Every library command as the app would add it, with its settings filled in.
fn library() -> BTreeMap<String, (Entry, OutputTarget)> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../library/commands");
    let mut all = BTreeMap::new();
    for category in std::fs::read_dir(root).unwrap() {
        for file in std::fs::read_dir(category.unwrap().path()).unwrap() {
            let path = file.unwrap().path();
            let id = path.file_stem().unwrap().to_str().unwrap().to_string();
            let entry: Entry = serde_json::from_str(&std::fs::read_to_string(&path).unwrap())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let mut json = serde_json::to_string(&entry.target).unwrap();
            for s in &entry.settings {
                let value =
                    s.value.as_ref().or(s.example.as_ref()).unwrap_or_else(|| panic!("{id}: {} is empty", s.key));
                assert!(json.contains(&format!("{{{{{}}}}}", s.key)), "{id}: the setting {} is not used", s.key);
                json = json.replace(&format!("{{{{{}}}}}", s.key), value);
            }
            let mut fields: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&json).unwrap();
            fields.insert("id".into(), id.clone().into());
            fields.insert("label".into(), entry.say[0].clone().into());
            fields.insert("also_say".into(), entry.say[1..].to_vec().into());
            let target: OutputTarget =
                serde_json::from_value(fields.into()).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert!(all.insert(id.clone(), (entry, target)).is_none(), "two commands are called {id}");
        }
    }
    assert!(all.len() >= 40, "the library was not found");
    all
}

#[test]
fn every_command_is_complete() {
    for (id, (entry, target)) in library() {
        assert!(!entry.title.is_empty() && entry.about.ends_with('.'), "{id}: title and a full sentence about it");
        assert!(entry.platforms.iter().all(|p| p == "linux" || p == "windows"), "{id}: platforms");
        assert!(entry.needs.iter().all(|(os, programs)| entry.platforms.contains(os) && !programs.is_empty()), "{id}");
        assert_eq!(entry.sample.is_some(), target.words != SpokenWords::None, "{id}: sample words go with words");
        assert!(!serde_json::to_string(&target).unwrap().contains("{{"), "{id}: a setting is missing");
        for s in &entry.settings {
            assert!(!s.label.is_empty(), "{id}");
            if let (false, Some(v)) = (s.options.is_empty(), &s.value) {
                assert!(s.options.iter().any(|o| o.value == *v), "{id}: {} is not one of its options", s.key);
            }
        }
    }
}

#[test]
fn every_command_is_safe() {
    let all = library();
    for (id, (entry, target)) in &all {
        match &target.delivery {
            DeliveryType::File | DeliveryType::Clipboard | DeliveryType::System => {
                assert!(target.delivery != DeliveryType::System || target.system_action.is_some(), "{id}");
            }
            DeliveryType::Answer => assert!(target.question.is_some(), "{id}"),
            DeliveryType::Routine => {
                assert!(target.steps.len() > 1 && entry.settings.is_empty(), "{id}");
                for step in &target.steps {
                    let (part, does) = all.get(&step.target).unwrap_or_else(|| panic!("{id}: no {}", step.target));
                    assert!(does.delivery != DeliveryType::Routine, "{id}: a routine in a routine");
                    assert!(entry.platforms.iter().all(|p| part.platforms.contains(p)), "{id}: {}", step.target);
                    // Its commands are added with it, as they come.
                    assert!(part.settings.iter().all(|s| s.value.is_some()), "{id}: {} asks something", step.target);
                    assert!(step.text.is_empty() == (does.words == SpokenWords::None), "{id}: {}", step.target);
                }
            }
            DeliveryType::Chat => {
                // The person's own server and model, and a reply that is only text.
                assert_eq!(target.chat_provider, "openai", "{id}");
                assert!(entry.settings.iter().any(|s| s.from.as_deref() == Some("ai_server")), "{id}: the server");
                assert!(entry.settings.iter().any(|s| s.from.as_deref() == Some("ai_model")), "{id}: the model");
                assert!(target.chat_api_key.is_none() && target.chat_system_prompt.is_some(), "{id}");
                assert!(["speak", "inject", "clipboard"].contains(&target.chat_reply_mode.as_str()), "{id}");
            }
            DeliveryType::Keys => {
                let choices = entry.settings.iter().flat_map(|s| &s.options).map(|o| o.value.as_str());
                for keys in choices.chain(target.keys.as_deref()) {
                    voxctrl_inject::Chord::parse_sequence(keys).unwrap_or_else(|e| panic!("{id}: {e}"));
                }
                assert!(entry.settings.iter().all(|s| !s.options.is_empty()), "{id}: shortcuts are chosen, not typed");
            }
            DeliveryType::Open => {
                let what = target.open.as_deref().unwrap();
                if has_placeholder(what) {
                    assert!(what.starts_with("https://"), "{id}");
                    assert!(fill_web_address(what, "a b").is_some(), "{id}: words choose more than a search");
                } else if entry.platforms == ["windows"] {
                    let page = what.strip_prefix("ms-settings:");
                    let page = page.is_some_and(|p| p.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'));
                    assert!(page || WINDOWS_APPS.contains(&what), "{id}: {what}");
                } else {
                    assert!(
                        what.starts_with("https://") || what.starts_with("http://localhost:") || what.starts_with("~/"),
                        "{id}: {what}"
                    );
                }
            }
            DeliveryType::Http => {
                assert!(!has_placeholder(target.http_url.as_deref().unwrap()), "{id}: words in the address");
            }
            DeliveryType::Exec => {
                let raw = entry.target["command"].as_str().unwrap();
                let line = CommandLine::parse(raw);
                assert!(PROGRAMS.contains(&line.program()), "{id}: {} is not on the list", line.program());
                assert!(!line.puts_words_in_a_script(), "{id}");
                if has_placeholder(raw) {
                    assert!(raw.contains(" -- "), "{id}: words that begin with a dash could be read as an option");
                }
                // What is typed into a command line must not be able to add arguments.
                for s in &entry.settings {
                    assert_eq!(s.kind.as_deref(), Some("number"), "{id}: {}", s.key);
                }
                assert!(entry.needs.contains_key("linux"), "{id}: name the program it needs");
            }
            other => panic!("{id}: {other:?} is not reviewed for the library"),
        }
        assert!(entry.settings.iter().all(|s| s.from.is_none()) || target.delivery == DeliveryType::Chat, "{id}");
    }
}

#[test]
fn every_phrase_runs_its_own_command() {
    let all = library();
    for os in ["linux", "windows"] {
        // With everything added at once, which is the hardest case.
        let here: Vec<&(Entry, OutputTarget)> =
            all.values().filter(|(e, _)| e.platforms.iter().any(|p| p == os)).collect();
        let targets: Vec<OutputTarget> = here.iter().map(|(_, t)| t.clone()).collect();
        let names = target_names(&targets);
        let mut said = HashSet::new();
        for (entry, target) in here {
            for phrase in &entry.say {
                assert!(said.insert(phrase.to_lowercase()), "{phrase:?} names two commands");
                for (wake, hey) in [(WakeWords::default(), "Hey Vox"), (WakeWords::named("Carl"), "Hey Carl")] {
                    let words = entry.sample.as_deref().unwrap_or("");
                    let spoken = format!("{hey}, {} {words}", phrase);
                    let got = parse_target_command(&spoken, &wake, &names).unwrap_or_else(|| panic!("{spoken:?}"));
                    assert_eq!(
                        (got.target_id.as_str(), got.payload.as_str()),
                        (target.id.as_str(), words),
                        "{spoken:?}"
                    );
                    // It is found without the wake phrase too, where the agent
                    // is listening.
                    let plain = format!("{phrase} {words}");
                    let got = parse_plain_target_command(&plain, &names).unwrap_or_else(|| panic!("{plain:?}"));
                    assert_eq!(
                        (got.target_id.as_str(), got.payload.as_str()),
                        (target.id.as_str(), words),
                        "{plain:?}"
                    );
                    // Nor does the agent take it for something said to it.
                    assert_eq!(parse_field_command_after_wake_word(&spoken, &wake), None, "{spoken:?}");
                    assert_eq!(parse_agent_command(&spoken, &wake, &names), None, "{spoken:?}");
                }
            }
        }
    }
}
