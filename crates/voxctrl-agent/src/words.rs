//! The word list a hosted agent keeps for the user's devices
//! (`/v1/me/words`, docs/synced-words.md): names and jargon entered on one
//! device are listened for on the others. The agent's model never sees it.

use std::collections::HashMap;

use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::Agent;

/// The longest word or phrase the service takes. A longer one stays on this device.
const MAX_WORD_CHARS: usize = 60;
/// The most words it takes, when it does not say.
const MAX_WORDS: usize = 500;
/// How often another device may save first before this one gives up for now.
const TRIES: usize = 4;

/// The list as it was when this device last agreed with the service.
/// What changed on each side since is told from it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordBase {
    pub words: Vec<String>,
    pub version: i64,
}

/// What a sync came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncedWords {
    /// The list for this device.
    pub words: Vec<String>,
    pub base: WordBase,
}

#[derive(Deserialize)]
struct Remote {
    words: Vec<String>,
    version: i64,
    #[serde(default)]
    max_words: Option<usize>,
}

/// Spaces tidied, split where a comma is, and each word once whatever its capitals.
fn tidy<S: AsRef<str>>(words: &[S]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    words
        .iter()
        .flat_map(|w| w.as_ref().split([',', '\n']))
        .map(|w| w.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|w| !w.is_empty() && seen.insert(w.to_lowercase()))
        .collect()
}

/// Combine what changed here and on the service since `base`. The keyboard
/// does the same (`WordSync.merge`); both are tested with
/// `testdata/word-merge.json`.
pub fn merge(base: &[String], local: &[String], remote: &[String]) -> Vec<String> {
    let (base, local, remote) = (tidy(base), tidy(local), tidy(remote));
    if remote == base {
        return local;
    }
    if local == base {
        return remote;
    }
    let by_key =
        |words: &[String]| -> HashMap<String, String> { words.iter().map(|w| (w.to_lowercase(), w.clone())).collect() };
    let (was, here, there) = (by_key(&base), by_key(&local), by_key(&remote));
    let mut merged = Vec::new();
    for word in remote {
        let key = word.to_lowercase();
        match (was.get(&key), here.get(&key)) {
            // Removed here.
            (Some(_), None) => {}
            // Respelled here.
            (Some(old), Some(new)) if old != new => merged.push(new.clone()),
            _ => merged.push(word),
        }
    }
    // Added here. One that was in `base` was removed on the service.
    merged.extend(local.into_iter().filter(|w| {
        let key = w.to_lowercase();
        !there.contains_key(&key) && !was.contains_key(&key)
    }));
    merged
}

impl Agent {
    /// Bring this device's list and the service's together.
    pub async fn sync_words(&self, local: &[String], base: &WordBase) -> Result<SyncedWords, String> {
        let (local, too_long): (Vec<String>, Vec<String>) =
            tidy(local).into_iter().partition(|w| w.chars().count() <= MAX_WORD_CHARS);
        for _ in 0..TRIES {
            let remote = self.words_call(Method::GET, None).await?.ok_or("The word list could not be read.")?;
            // An older version than this device has seen is another list: the
            // account was emptied or restored. Nothing was removed then.
            let known: &[String] = if remote.version == 0 || remote.version < base.version { &[] } else { &base.words };
            let merged = merge(known, &local, &remote.words);
            let max = remote.max_words.unwrap_or(MAX_WORDS);
            if merged.len() > max {
                return Err(format!(
                    "Your devices have {} different words together, and at most {max} can be synced. Remove some to go on.",
                    merged.len()
                ));
            }
            let saved = if merged == remote.words {
                Some(remote)
            } else {
                let body = json!({ "words": merged, "expected_version": remote.version });
                self.words_call(Method::PUT, Some(&body)).await?
            };
            if let Some(saved) = saved {
                let mut words = saved.words.clone();
                words.extend(too_long);
                return Ok(SyncedWords { words, base: WordBase { words: saved.words, version: saved.version } });
            }
        }
        Err("Another device keeps changing the word list. It is tried again shortly.".into())
    }

    /// `None` when another device saved first.
    async fn words_call(&self, method: Method, body: Option<&Value>) -> Result<Option<Remote>, String> {
        let answer = self.api(method, "/v1/me/words", &[], body).await?;
        if answer.0 == 409 {
            return Ok(None);
        }
        serde_json::from_value(self.hosted_call(answer)?)
            .map(Some)
            .map_err(|_| format!("{} gave a word list that could not be read.", self.name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fake_voxagent, KEY, SIMPLE_REPLY};
    use crate::{hosted, AgentConfig};

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn merges_as_the_keyboard_does() {
        #[derive(Deserialize)]
        struct Case {
            name: String,
            base: Vec<String>,
            local: Vec<String>,
            remote: Vec<String>,
            merged: Vec<String>,
        }
        let cases: Vec<Case> = serde_json::from_str(include_str!("../testdata/word-merge.json")).unwrap();
        for c in cases {
            assert_eq!(merge(&c.base, &c.local, &c.remote), c.merged, "{}", c.name);
            // Once agreed, nothing more changes.
            assert_eq!(merge(&c.merged, &c.merged, &c.merged), c.merged, "{}", c.name);
        }
    }

    async fn agent(url: &str) -> Agent {
        Agent::prepare(&AgentConfig {
            kind: hosted::KIND.into(),
            name: "Vox".into(),
            url: url.into(),
            api_key: KEY.into(),
            ..AgentConfig::default()
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn two_devices_keep_one_list() {
        let (url, seen) = fake_voxagent(SIMPLE_REPLY).await;
        let agent = agent(&url).await;
        assert!(agent.offers().await.unwrap().words);

        let desktop = agent.sync_words(&words(&["Waylin", "Kenz"]), &WordBase::default()).await.unwrap();
        assert_eq!(desktop.words, words(&["Waylin", "Kenz"]));
        let phone = agent.sync_words(&words(&["Hermes"]), &WordBase::default()).await.unwrap();
        assert_eq!(phone.words, words(&["Waylin", "Kenz", "Hermes"]));
        // Removed on the phone, removed on the desktop.
        let phone = agent.sync_words(&words(&["Kenz", "Hermes"]), &phone.base).await.unwrap();
        let desktop = agent.sync_words(&desktop.words, &desktop.base).await.unwrap();
        assert_eq!(desktop.words, words(&["Kenz", "Hermes"]));
        assert_eq!(desktop.base, phone.base);

        // Nothing changed: nothing is saved.
        let version = seen.words.lock().unwrap().1;
        agent.sync_words(&desktop.words, &desktop.base).await.unwrap();
        assert_eq!(seen.words.lock().unwrap().1, version);
    }

    #[tokio::test]
    async fn another_device_saving_first_loses_nothing() {
        let (url, seen) = fake_voxagent(SIMPLE_REPLY).await;
        let agent = agent(&url).await;
        *seen.words.lock().unwrap() = (words(&["Kenz"]), 3);
        // Saved by another device between this one's read and its save.
        *seen.words_race.lock().unwrap() = Some(words(&["Kenz", "Enola"]));
        let base = WordBase { words: words(&["Kenz"]), version: 3 };
        let done = agent.sync_words(&words(&["Kenz", "Waylin"]), &base).await.unwrap();
        assert_eq!(done.words, words(&["Kenz", "Enola", "Waylin"]));
        assert_eq!(done.base.version, 5);
    }

    #[tokio::test]
    async fn an_emptied_account_does_not_empty_this_device() {
        let (url, _) = fake_voxagent(SIMPLE_REPLY).await;
        let agent = agent(&url).await;
        let base = WordBase { words: words(&["Kenz"]), version: 7 };
        assert_eq!(agent.sync_words(&words(&["Kenz"]), &base).await.unwrap().words, words(&["Kenz"]));
    }

    #[tokio::test]
    async fn what_the_service_cannot_take_stays_here() {
        let (url, seen) = fake_voxagent(SIMPLE_REPLY).await;
        let agent = agent(&url).await;
        let long = "x".repeat(MAX_WORD_CHARS + 1);
        let done = agent.sync_words(&[long.clone(), "Kenz".into()], &WordBase::default()).await.unwrap();
        assert_eq!(done.words, vec!["Kenz".to_string(), long]);
        assert_eq!(seen.words.lock().unwrap().0, words(&["Kenz"]));

        let many: Vec<String> = (0..MAX_WORDS + 1).map(|i| format!("word{i}")).collect();
        let problem = agent.sync_words(&many, &done.base).await.unwrap_err();
        assert!(problem.contains("at most 500"), "{problem}");
        assert_eq!(seen.words.lock().unwrap().0, words(&["Kenz"]));
    }
}
