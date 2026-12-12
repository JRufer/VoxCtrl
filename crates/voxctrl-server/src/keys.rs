//! Per-user API keys, for a server that many people share.
//!
//! The server's own `api_key` (server.toml) is the owner's: it reaches every
//! route, as it always has, and a server with no user keys works exactly as
//! before. User keys are made, listed and revoked through the admin API
//! (`/admin/v1/keys`, see `http.rs`), which a dashboard calls to give each
//! person their own key. Each user key:
//!
//! - reaches speech routes only (transcription, cleanup, text-to-speech, its
//!   own uploaded voices and voice sample), never the owner's agent or the
//!   owner's language model service;
//! - keeps its uploaded voices and voice sample apart from every other key's,
//!   whatever client id the client sends ([`scoped_client`]);
//! - counts what it uses each calendar month (UTC), and may have a monthly
//!   limit on audio transcribed and characters spoken;
//! - can be suspended and resumed, revoked, or deleted with its data.
//!
//! Keys are kept in `keys.json` beside server.toml, readable by the owner
//! only. Only a SHA-256 of each key is stored: a key is shown once, when it is
//! made. Usage counts are written back every few seconds, not on every
//! request.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Datelike, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// What every user key starts with, so one is recognisable in a log line or
/// a config file, and never mistaken for the owner's `vx_` key.
pub const KEY_PREFIX: &str = "vxu_";

/// Longest label and user reference accepted, in characters.
const MAX_LABEL_CHARS: usize = 100;

/// A limit on what one key may use in a calendar month (UTC). `None` = no limit.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// Seconds of audio transcribed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_seconds_per_month: Option<u64>,
    /// Characters turned into speech.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speech_chars_per_month: Option<u64>,
}

/// What a key used, in one month or in all.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    /// `YYYY-MM` for a month's counts; empty for the all-time counts.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub period: String,
    pub transcriptions: u64,
    pub audio_seconds: f64,
    pub speech_requests: u64,
    pub speech_chars: u64,
}

impl Usage {
    fn add(&mut self, used: Used) {
        match used {
            Used::Audio(secs) => {
                self.transcriptions += 1;
                self.audio_seconds += secs.max(0.0);
            }
            Used::Speech(chars) => {
                self.speech_requests += 1;
                self.speech_chars += chars;
            }
        }
    }
}

/// One request's use, counted against a key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Used {
    /// A transcription of this many seconds of audio.
    Audio(f64),
    /// Speech of this many characters.
    Speech(u64),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyRecord {
    /// `key_` and 12 hex digits. Not secret: it names the key in the admin API.
    pub id: String,
    pub label: String,
    /// Whatever the caller of the admin API uses to name the person (an
    /// account id, an email). Only stored and handed back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// SHA-256 of the key, in hex. Never leaves the server.
    hash: String,
    /// The first characters of the key, so a person can tell keys apart.
    pub hint: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<String>,
    /// A suspended key is refused until it is resumed.
    #[serde(default)]
    pub suspended: bool,
    /// A revoked key is refused for good; its record stays for its usage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<String>,
    #[serde(default)]
    pub limits: Limits,
    /// This month's use. Reset when the first request of a new month arrives.
    #[serde(default)]
    pub month: Usage,
    #[serde(default)]
    pub total: Usage,
    /// The voice this key's agent replies are spoken in (`PUT /v1/agent/voice`
    /// with this key). Kept with the key, so a new secret for the same key
    /// ([`KeyStore::rotate`]) keeps it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_voice: Option<crate::voices::AgentVoice>,
}

impl KeyRecord {
    /// The record as the admin API shows it: everything but the hash, with
    /// this month's counts current even for a key unused since last month.
    pub fn view(&self) -> serde_json::Value {
        self.view_at(Utc::now())
    }

    fn view_at(&self, now: DateTime<Utc>) -> serde_json::Value {
        let mut month = self.month.clone();
        if month.period != period_of(now) {
            month = Usage { period: period_of(now), ..Default::default() };
        }
        serde_json::json!({
            "id": self.id,
            "label": self.label,
            "user": self.user,
            "hint": self.hint,
            "created_at": self.created_at,
            "last_used_at": self.last_used_at,
            "status": self.status(),
            "limits": self.limits,
            "month": month,
            "total": self.total,
        })
    }

    pub fn status(&self) -> &'static str {
        match (self.revoked_at.is_some(), self.suspended) {
            (true, _) => "revoked",
            (false, true) => "suspended",
            (false, false) => "active",
        }
    }

    /// The hex digits of the id, which begin every scoped client id of this key.
    fn scope(&self) -> &str {
        scope_of(&self.id)
    }
}

/// What `keys.json` holds.
#[derive(Debug, Default, Serialize, Deserialize)]
struct KeysFile {
    #[serde(default)]
    keys: Vec<KeyRecord>,
}

/// The answer to a presented key.
#[derive(Debug, Clone, PartialEq)]
pub enum Auth {
    /// A user key in good standing: its id.
    Valid(String),
    Revoked,
    Suspended,
    /// Not a user key at all.
    Unknown,
}

/// A request that would take a key past its monthly limit.
#[derive(Debug, Clone, PartialEq)]
pub struct OverLimit {
    pub what: &'static str,
    pub used: f64,
    pub limit: u64,
    /// The first day of next month (UTC), when the counts start again.
    pub resets: String,
}

impl std::fmt::Display for OverLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "This key has used {:.0} of its {} {} this month. It resets on {}.",
            self.used, self.limit, self.what, self.resets
        )
    }
}

/// What to change on a key; `None` leaves a field as it is.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyPatch {
    pub label: Option<String>,
    /// `Some(None)` (JSON null) removes the user reference.
    #[serde(default, deserialize_with = "nullable")]
    pub user: Option<Option<String>>,
    pub suspended: Option<bool>,
    /// Replaces the limits as a whole: `{}` removes them.
    pub limits: Option<Limits>,
}

fn nullable<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}

pub struct KeyStore {
    /// `None` keeps the keys in memory only (tests).
    path: Option<PathBuf>,
    inner: Mutex<Inner>,
}

struct Inner {
    file: KeysFile,
    /// Usage counted since the file was last written.
    dirty: bool,
}

impl KeyStore {
    /// `keys.json` in `dir`, the folder server.toml is in.
    pub fn default_path(dir: &Path) -> PathBuf {
        dir.join("keys.json")
    }

    /// Read the keys at `path`; a file that does not exist yet is no keys.
    pub fn open(path: PathBuf) -> Result<Self> {
        let file = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).with_context(|| format!("{} is not valid", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => KeysFile::default(),
            Err(e) => return Err(e).with_context(|| format!("Could not read {}", path.display())),
        };
        Ok(Self { path: Some(path), inner: Mutex::new(Inner { file, dirty: false }) })
    }

    #[cfg(test)]
    pub fn in_memory() -> Self {
        Self { path: None, inner: Mutex::new(Inner { file: KeysFile::default(), dirty: false }) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// How many keys are active (neither revoked nor suspended).
    pub fn active_count(&self) -> usize {
        self.lock().file.keys.iter().filter(|k| k.status() == "active").count()
    }

    pub fn authenticate(&self, presented: &str) -> Auth {
        if !presented.starts_with(KEY_PREFIX) {
            return Auth::Unknown;
        }
        let hash = hash_of(presented);
        let inner = self.lock();
        // Comparing hashes: how long this takes says nothing about the key.
        match inner.file.keys.iter().find(|k| k.hash == hash) {
            None => Auth::Unknown,
            Some(k) if k.revoked_at.is_some() => Auth::Revoked,
            Some(k) if k.suspended => Auth::Suspended,
            Some(k) => Auth::Valid(k.id.clone()),
        }
    }

    /// Make a key. Returns its record and the key itself, which is not kept.
    pub fn create(&self, label: &str, user: Option<String>, limits: Limits) -> Result<(KeyRecord, String)> {
        let label = clean_label(label)?;
        let user = clean_user(user)?;
        let secret = format!("{KEY_PREFIX}{}", random_hex(32)?);
        let mut inner = self.lock();
        let id = loop {
            let id = format!("key_{}", random_hex(6)?);
            if !inner.file.keys.iter().any(|k| k.id == id) {
                break id;
            }
        };
        let now = Utc::now();
        let record = KeyRecord {
            id,
            label,
            user,
            hash: hash_of(&secret),
            hint: format!("{}…", &secret[..KEY_PREFIX.len() + 6]),
            created_at: stamp(now),
            last_used_at: None,
            suspended: false,
            revoked_at: None,
            limits,
            month: Usage { period: period_of(now), ..Default::default() },
            total: Usage::default(),
            agent_voice: None,
        };
        inner.file.keys.push(record.clone());
        self.save(&mut inner)?;
        Ok((record, secret))
    }

    pub fn list(&self) -> Vec<KeyRecord> {
        self.lock().file.keys.clone()
    }

    pub fn get(&self, id: &str) -> Option<KeyRecord> {
        self.lock().file.keys.iter().find(|k| k.id == id).cloned()
    }

    /// Change a key. `Ok(None)` when there is no such key.
    pub fn update(&self, id: &str, patch: KeyPatch) -> Result<Option<KeyRecord>> {
        let label = patch.label.as_deref().map(clean_label).transpose()?;
        let user = patch.user.map(clean_user).transpose()?;
        let mut inner = self.lock();
        let Some(key) = inner.file.keys.iter_mut().find(|k| k.id == id) else { return Ok(None) };
        if key.revoked_at.is_some() && patch.suspended == Some(false) {
            bail!("This key is revoked and cannot be used again. Make a new one.");
        }
        if let Some(label) = label {
            key.label = label;
        }
        if let Some(user) = user {
            key.user = user;
        }
        if let Some(suspended) = patch.suspended {
            key.suspended = suspended;
        }
        if let Some(limits) = patch.limits {
            key.limits = limits;
        }
        let record = key.clone();
        self.save(&mut inner)?;
        Ok(Some(record))
    }

    /// Give a key a new secret, refusing the old one from now on. Everything
    /// else stays: the id, so its uploaded voices, voice samples and agent
    /// voice (all filed under the id); its usage, limits and suspension.
    /// `Ok(None)` when there is no such key. A revoked key cannot be rotated.
    pub fn rotate(&self, id: &str) -> Result<Option<(KeyRecord, String)>> {
        let secret = format!("{KEY_PREFIX}{}", random_hex(32)?);
        let mut inner = self.lock();
        let Some(key) = inner.file.keys.iter_mut().find(|k| k.id == id) else { return Ok(None) };
        if key.revoked_at.is_some() {
            bail!("This key is revoked and cannot be used again. Make a new one.");
        }
        key.hash = hash_of(&secret);
        key.hint = format!("{}…", &secret[..KEY_PREFIX.len() + 6]);
        let record = key.clone();
        self.save(&mut inner)?;
        Ok(Some((record, secret)))
    }

    /// The voice `id`'s agent replies are spoken in, if it set one.
    pub fn agent_voice(&self, id: &str) -> Option<crate::voices::AgentVoice> {
        self.lock().file.keys.iter().find(|k| k.id == id).and_then(|k| k.agent_voice.clone())
    }

    /// Set or (with `None`) forget `id`'s agent voice. `Ok(false)` when there
    /// is no such key.
    pub fn set_agent_voice(&self, id: &str, voice: Option<crate::voices::AgentVoice>) -> Result<bool> {
        let mut inner = self.lock();
        let Some(key) = inner.file.keys.iter_mut().find(|k| k.id == id) else { return Ok(false) };
        key.agent_voice = voice;
        self.save(&mut inner)?;
        Ok(true)
    }

    /// Refuse a key from now on, keeping its record. `Ok(None)` when there
    /// is no such key; revoking a revoked key changes nothing.
    pub fn revoke(&self, id: &str) -> Result<Option<KeyRecord>> {
        let mut inner = self.lock();
        let Some(key) = inner.file.keys.iter_mut().find(|k| k.id == id) else { return Ok(None) };
        if key.revoked_at.is_none() {
            key.revoked_at = Some(stamp(Utc::now()));
        }
        let record = key.clone();
        self.save(&mut inner)?;
        Ok(Some(record))
    }

    /// Forget a key altogether. Returns the prefix its clients' stored voices
    /// and samples are filed under (see [`scoped_client`]), so they can be
    /// removed too; `None` when there is no such key.
    pub fn delete(&self, id: &str) -> Result<Option<String>> {
        let mut inner = self.lock();
        let Some(at) = inner.file.keys.iter().position(|k| k.id == id) else { return Ok(None) };
        let key = inner.file.keys.remove(at);
        self.save(&mut inner)?;
        Ok(Some(key.scope().to_string()))
    }

    /// Whether `id` may use this much more this month.
    pub fn check(&self, id: &str, want: Used) -> Result<(), OverLimit> {
        self.check_at(id, want, Utc::now())
    }

    fn check_at(&self, id: &str, want: Used, now: DateTime<Utc>) -> Result<(), OverLimit> {
        let inner = self.lock();
        let Some(key) = inner.file.keys.iter().find(|k| k.id == id) else { return Ok(()) };
        let this_month = key.month.period == period_of(now);
        let (used, limit, what, adding) = match want {
            Used::Audio(secs) => (
                if this_month { key.month.audio_seconds } else { 0.0 },
                key.limits.audio_seconds_per_month,
                "seconds of transcription",
                secs,
            ),
            Used::Speech(chars) => (
                if this_month { key.month.speech_chars as f64 } else { 0.0 },
                key.limits.speech_chars_per_month,
                "characters of speech",
                chars as f64,
            ),
        };
        match limit {
            Some(limit) if used + adding > limit as f64 => {
                Err(OverLimit { what, used, limit, resets: next_month(now) })
            }
            _ => Ok(()),
        }
    }

    /// Count a request's use against `id`.
    pub fn record(&self, id: &str, used: Used) {
        self.record_at(id, used, Utc::now())
    }

    fn record_at(&self, id: &str, used: Used, now: DateTime<Utc>) {
        let mut inner = self.lock();
        let Some(key) = inner.file.keys.iter_mut().find(|k| k.id == id) else { return };
        let period = period_of(now);
        if key.month.period != period {
            key.month = Usage { period, ..Default::default() };
        }
        key.month.add(used);
        key.total.add(used);
        key.last_used_at = Some(stamp(now));
        inner.dirty = true;
    }

    /// keys.json as it would be written now, for a backup.
    pub fn snapshot(&self) -> Result<String> {
        serde_json::to_string_pretty(&self.lock().file).context("Could not serialize the keys")
    }

    /// Load `text` (a whole keys.json, from a backup) in place of the keys
    /// held now, and save it. Under the store's lock, so usage counted at the
    /// same moment can't write the old keys back over it.
    pub fn replace(&self, text: &str) -> Result<usize> {
        let file: KeysFile = serde_json::from_str(text).context("keys.json in the backup is not valid")?;
        let count = file.keys.len();
        let mut inner = self.lock();
        inner.file = file;
        self.save(&mut inner)?;
        Ok(count)
    }

    /// Write usage counted since the last write, if there is any.
    pub fn flush(&self) -> Result<()> {
        let mut inner = self.lock();
        if inner.dirty {
            self.save(&mut inner)?;
        }
        Ok(())
    }

    fn save(&self, inner: &mut Inner) -> Result<()> {
        let Some(path) = &self.path else {
            inner.dirty = false;
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("Could not create {}", dir.display()))?;
        }
        let text = serde_json::to_string_pretty(&inner.file).context("Could not serialize the keys")?;
        // Written whole and then renamed, so a crash never leaves half a file.
        let tmp = path.with_extension("json.part");
        crate::config::write_private(&tmp, &text).with_context(|| format!("Could not write {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| format!("Could not replace {}", path.display()))?;
        inner.dirty = false;
        Ok(())
    }
}

/// The id a user key's client is filed under, in place of the client id it
/// sent: 64 hex digits, the key's own 12 first. Two keys that send the same
/// client id get different folders, a key cannot name another key's folder,
/// and every folder of one key can be found by its first 12 digits.
pub fn scoped_client(key_id: &str, client: &str) -> String {
    let scope = scope_of(key_id);
    let digest = hex::encode(Sha256::digest(format!("{key_id}:{}", client.to_ascii_lowercase())));
    format!("{scope}{}", &digest[..64 - scope.len()])
}

/// The prefix every [`scoped_client`] of `key_id` begins with.
pub fn scope_of(key_id: &str) -> &str {
    key_id.trim_start_matches("key_")
}

fn hash_of(key: &str) -> String {
    hex::encode(Sha256::digest(key.as_bytes()))
}

fn random_hex(bytes: usize) -> Result<String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|e| anyhow::anyhow!("No random source for the key: {e}"))?;
    Ok(hex::encode(buf))
}

fn clean_label(label: &str) -> Result<String> {
    let label = label.trim();
    if label.is_empty() {
        bail!("label is required: a name that says whose key this is.");
    }
    if label.chars().count() > MAX_LABEL_CHARS || label.chars().any(char::is_control) {
        bail!("label must be at most {MAX_LABEL_CHARS} characters, with no line breaks.");
    }
    Ok(label.to_string())
}

fn clean_user(user: Option<String>) -> Result<Option<String>> {
    let user = user.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
    if user.as_deref().is_some_and(|u| u.chars().count() > MAX_LABEL_CHARS || u.chars().any(char::is_control)) {
        bail!("user must be at most {MAX_LABEL_CHARS} characters, with no line breaks.");
    }
    Ok(user)
}

fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn period_of(at: DateTime<Utc>) -> String {
    format!("{:04}-{:02}", at.year(), at.month())
}

fn next_month(at: DateTime<Utc>) -> String {
    let (y, m) = if at.month() == 12 { (at.year() + 1, 1) } else { (at.year(), at.month() + 1) };
    format!("{y:04}-{m:02}-01")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(y: i32, m: u32, d: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, 12, 0, 0).unwrap()
    }

    #[test]
    fn rotating_keeps_the_id_and_agent_voice_and_refuses_the_old_secret() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys.json");
        let store = KeyStore::open(path.clone()).unwrap();
        let (record, old) = store.create("Alice", None, Limits::default()).unwrap();
        let voice = crate::voices::AgentVoice {
            engine: Some("pocket-tts".into()),
            voice: Some("custom:Me".into()),
            owner: Some(scoped_client(&record.id, "0123456789abcdef")),
        };
        assert!(store.set_agent_voice(&record.id, Some(voice.clone())).unwrap());
        store.update(&record.id, KeyPatch { suspended: Some(true), ..Default::default() }).unwrap();

        let (rotated, new) = store.rotate(&record.id).unwrap().unwrap();
        assert_eq!(rotated.id, record.id);
        assert_ne!(new, old);
        assert!(new.starts_with(rotated.hint.trim_end_matches('…')));
        assert_eq!(store.authenticate(&old), Auth::Unknown);
        assert_eq!(store.authenticate(&new), Auth::Suspended, "a suspended key stays suspended");

        let again = KeyStore::open(path).unwrap();
        assert_eq!(again.agent_voice(&record.id), Some(voice));
        assert!(again.rotate("key_000000000000").unwrap().is_none());
        again.revoke(&record.id).unwrap();
        assert!(again.rotate(&record.id).is_err(), "a revoked key stays revoked");
    }

    #[test]
    fn a_new_key_is_shown_once_and_stored_only_as_a_hash() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys.json");
        let store = KeyStore::open(path.clone()).unwrap();
        let (record, secret) = store.create("Alice's phone", Some("acct_1".into()), Limits::default()).unwrap();
        assert!(secret.starts_with(KEY_PREFIX) && secret.len() == KEY_PREFIX.len() + 64);
        assert!(record.id.starts_with("key_") && record.id.len() == 16);
        assert!(secret.starts_with(record.hint.trim_end_matches('…')));

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains(&secret), "the key itself is never written");
        assert!(text.contains(&hash_of(&secret)));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(!record.view().as_object().unwrap().contains_key("hash"));

        // A restart reads it back.
        let again = KeyStore::open(path).unwrap();
        assert_eq!(again.authenticate(&secret), Auth::Valid(record.id.clone()));
        assert_eq!(again.get(&record.id).unwrap().user.as_deref(), Some("acct_1"));
    }

    #[test]
    fn only_a_key_in_good_standing_is_accepted() {
        let store = KeyStore::in_memory();
        let (a, secret_a) = store.create("a", None, Limits::default()).unwrap();
        let (b, secret_b) = store.create("b", None, Limits::default()).unwrap();
        assert_eq!(store.authenticate(&secret_a), Auth::Valid(a.id.clone()));
        assert_eq!(store.authenticate("vxu_0000"), Auth::Unknown);
        assert_eq!(store.authenticate("vx_owner"), Auth::Unknown);

        store.update(&a.id, KeyPatch { suspended: Some(true), ..Default::default() }).unwrap();
        assert_eq!(store.authenticate(&secret_a), Auth::Suspended);
        store.update(&a.id, KeyPatch { suspended: Some(false), ..Default::default() }).unwrap();
        assert_eq!(store.authenticate(&secret_a), Auth::Valid(a.id.clone()));

        store.revoke(&b.id).unwrap();
        assert_eq!(store.authenticate(&secret_b), Auth::Revoked);
        assert!(store.update(&b.id, KeyPatch { suspended: Some(false), ..Default::default() }).is_err());
        assert_eq!(store.get(&b.id).unwrap().status(), "revoked");
        assert_eq!(store.active_count(), 1);

        assert_eq!(store.delete(&b.id).unwrap().as_deref(), Some(scope_of(&b.id)));
        assert_eq!(store.authenticate(&secret_b), Auth::Unknown);
        assert_eq!(store.delete(&b.id).unwrap(), None);
    }

    #[test]
    fn labels_and_users_are_checked() {
        let store = KeyStore::in_memory();
        assert!(store.create("  ", None, Limits::default()).is_err());
        assert!(store.create("two\nlines", None, Limits::default()).is_err());
        assert!(store.create(&"x".repeat(101), None, Limits::default()).is_err());
        let (k, _) = store.create(" ok ", Some("  ".into()), Limits::default()).unwrap();
        assert_eq!((k.label.as_str(), k.user), ("ok", None));
        let patch: KeyPatch = serde_json::from_str(r#"{"user": null}"#).unwrap();
        assert_eq!(patch.user, Some(None));
        assert!(serde_json::from_str::<KeyPatch>(r#"{"secret": "x"}"#).is_err());
    }

    #[test]
    fn usage_is_counted_by_month_and_limits_apply_to_the_month() {
        let store = KeyStore::in_memory();
        let limits = Limits { audio_seconds_per_month: Some(60), speech_chars_per_month: Some(100) };
        let (k, _) = store.create("k", None, limits).unwrap();
        let dec = at(2026, 12, 9);

        assert!(store.check_at(&k.id, Used::Audio(45.0), dec).is_ok());
        store.record_at(&k.id, Used::Audio(45.0), dec);
        let over = store.check_at(&k.id, Used::Audio(20.0), dec).unwrap_err();
        assert_eq!((over.limit, over.resets.as_str()), (60, "2027-01-01"));
        assert!(over.to_string().contains("45 of its 60 seconds of transcription"));
        assert!(store.check_at(&k.id, Used::Audio(15.0), dec).is_ok());
        assert!(store.check_at(&k.id, Used::Speech(100), dec).is_ok());
        store.record_at(&k.id, Used::Speech(90), dec);
        assert!(store.check_at(&k.id, Used::Speech(11), dec).is_err());

        // A new month starts from nothing; the totals keep counting.
        let jan = at(2027, 1, 2);
        assert!(store.check_at(&k.id, Used::Audio(60.0), jan).is_ok());
        assert_eq!(store.get(&k.id).unwrap().view_at(jan)["month"]["audio_seconds"], 0.0);
        store.record_at(&k.id, Used::Audio(10.0), jan);
        let k = store.get(&k.id).unwrap();
        assert_eq!(
            k.month,
            Usage { period: "2027-01".into(), transcriptions: 1, audio_seconds: 10.0, ..Default::default() }
        );
        assert_eq!((k.total.transcriptions, k.total.audio_seconds, k.total.speech_chars), (2, 55.0, 90));
        assert_eq!(k.last_used_at.as_deref(), Some("2027-01-02T12:00:00Z"));
    }

    #[test]
    fn a_key_without_limits_is_never_over() {
        let store = KeyStore::in_memory();
        let (k, _) = store.create("k", None, Limits::default()).unwrap();
        store.record(&k.id, Used::Audio(1e9));
        assert!(store.check(&k.id, Used::Audio(1e9)).is_ok());
    }

    #[test]
    fn usage_reaches_the_file_on_flush() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys.json");
        let store = KeyStore::open(path.clone()).unwrap();
        let (k, _) = store.create("k", None, Limits::default()).unwrap();
        store.record(&k.id, Used::Speech(12));
        assert_eq!(KeyStore::open(path.clone()).unwrap().get(&k.id).unwrap().total.speech_chars, 0);
        store.flush().unwrap();
        assert_eq!(KeyStore::open(path).unwrap().get(&k.id).unwrap().total.speech_chars, 12);
    }

    #[test]
    fn scoped_client_ids_keep_keys_apart() {
        let a = scoped_client("key_aaaaaaaaaaaa", "0123456789abcdef");
        let b = scoped_client("key_bbbbbbbbbbbb", "0123456789abcdef");
        assert_ne!(a, b);
        assert!(crate::voices::valid_client_id(&a) && a.len() == 64);
        assert!(a.starts_with(scope_of("key_aaaaaaaaaaaa")));
        assert_eq!(a, scoped_client("key_aaaaaaaaaaaa", "0123456789ABCDEF"));
        assert_ne!(a, scoped_client("key_aaaaaaaaaaaa", "fedcba9876543210"));
    }
}
