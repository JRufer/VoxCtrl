//! Signing in to a VoxCtrl account, and hosted mode. See docs/account.md.
//!
//! Signed in as a subscriber, the user may turn on **hosted mode**: dictation,
//! text-to-speech and the agent then run on the VoxCtrl service with the
//! credentials the account hands out, and Settings hides what the service
//! handles. Turning it off (or signing out) puts back exactly the settings
//! hosted mode replaced, kept in [`HostedBackup`].
//!
//! The account's session token is not part of this file: it is kept in its
//! own file, readable only by the user (see the app's `account` module).

use serde::{Deserialize, Serialize};

use crate::{AgentConfig, AppConfig, BackendChoice, FallbackChoice, RemoteOpenAiConfig, RemoteProtocol, TtsEngine};

/// The VoxCtrl account server Settings → Account offers when nothing else
/// names one (signed out, no server set, no hosted agent address).
pub const DEFAULT_ACCOUNT_SERVER: &str = "https://cloud.voxctrl.com";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountConfig {
    /// The account server's address (`https://…`, without `/account`).
    /// Empty: the hosted agent's address under Settings → Vox AI Agent, when the
    /// agent type there is the VoxCtrl hosted agent, else [`DEFAULT_ACCOUNT_SERVER`].
    pub server: String,
    /// Who is signed in (shown in Settings). Empty when signed out.
    pub username: String,
    /// Run dictation, speech and the agent on the VoxCtrl service.
    pub hosted_mode: bool,
    /// In hosted mode, transcribe on this computer (Parakeet) while the
    /// service can't be reached. Off by default: it downloads a model.
    pub offline_fallback: bool,
    /// In hosted mode, speak with the engine picked under Text-to-Speech
    /// (Kitten, Piper, …) instead of the account's Phonon reply voice. Set
    /// when the user picks another engine there; picking Phonon clears it.
    pub own_tts_engine: bool,
    /// In hosted mode, dictate with the engine picked under Engine (your own
    /// VoxCtrl server, or a model on this computer) instead of the service.
    /// Set when the user picks an engine there; picking Vox Services clears it.
    pub own_speech_engine: bool,
    /// In hosted mode, the account runs the agent but hands out no speech
    /// server, so dictation uses the engine picked under Engine. Set from
    /// what the account last said ([`sync_speech`]), never by the user.
    pub speech_not_offered: bool,
}

impl AccountConfig {
    /// The account server to use: `server`, or the origin of a hosted agent's
    /// address, or [`DEFAULT_ACCOUNT_SERVER`] when neither is set.
    pub fn effective_server(&self, agent: &AgentConfig) -> String {
        let explicit = self.server.trim();
        if !explicit.is_empty() {
            return origin(explicit);
        }
        if agent.kind == "voxagent" && !agent.url.trim().is_empty() {
            return origin(agent.url.trim());
        }
        DEFAULT_ACCOUNT_SERVER.to_string()
    }
}

/// `scheme://host[:port]` of a URL, or "" when it has none.
pub fn origin(url: &str) -> String {
    let Some((scheme, rest)) = url.trim().split_once("://") else {
        return String::new();
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if host.is_empty() || !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
        return String::new();
    }
    format!("{}://{host}", scheme.to_ascii_lowercase())
}

/// What the account hands a subscriber's app.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostedCredentials {
    pub agent: Option<HostedAgent>,
    pub speech: Option<HostedSpeech>,
    /// The account's name for the agent; empty = keep the one set here.
    #[serde(default)]
    pub agent_name: String,
    /// The account's reply voice, spoken on this computer by Phonon: empty
    /// (the model's own), a catalog voice name, or `custom:<id>` for one the
    /// account made from the user's recording.
    #[serde(default)]
    pub reply_voice: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostedAgent {
    pub url: String,
    pub token: String,
    #[serde(default)]
    pub trust_test_attestation: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostedSpeech {
    pub url: String,
    pub key: Option<String>,
    #[serde(default)]
    pub fingerprint: Option<String>,
}

/// The settings hosted mode replaces, as they were before it was turned on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostedBackup {
    pub backend: BackendChoice,
    pub remote_openai: RemoteOpenAiConfig,
    pub tts_engine: TtsEngine,
    pub tts_server_engine: String,
    pub tts_server_voice: String,
    /// Older backups have none: the default voice.
    #[serde(default)]
    pub tts_phonon_voice: Option<String>,
    pub agent: AgentConfig,
    pub openai_enabled: bool,
    pub openai_on_server: bool,
}

impl HostedBackup {
    pub fn of(cfg: &AppConfig) -> Self {
        Self {
            backend: cfg.engine.backend.clone(),
            remote_openai: cfg.engine.remote_openai.clone(),
            tts_engine: cfg.tts.engine.clone(),
            tts_server_engine: cfg.tts.server_engine.clone(),
            tts_server_voice: cfg.tts.server_voice.clone(),
            tts_phonon_voice: Some(cfg.tts.phonon.voice.clone()),
            agent: cfg.agent.clone(),
            openai_enabled: cfg.openai.enabled,
            openai_on_server: cfg.openai.on_server,
        }
    }

    fn restore_speech(&self, cfg: &mut AppConfig) {
        cfg.engine.backend = self.backend.clone();
        cfg.engine.remote_openai = self.remote_openai.clone();
    }

    /// Put these settings back. What the user changed in hosted mode that it
    /// doesn't manage (agent replies, targets, the TTS voice choice on the
    /// service) is kept only where it has a home outside hosted mode: the
    /// agent's reply settings, allowed targets, remote agent commands and scheduled skills carry over.
    pub fn restore(&self, cfg: &mut AppConfig) {
        let in_hosted = cfg.agent.clone();
        // A speech engine the user picked themselves in hosted mode stays,
        // and so does one the service never replaced.
        if !cfg.account.own_speech_engine && !cfg.account.speech_not_offered {
            self.restore_speech(cfg);
        }
        cfg.account.speech_not_offered = false;
        // An engine the user picked themselves in hosted mode stays.
        if !cfg.account.own_tts_engine {
            cfg.tts.engine = self.tts_engine.clone();
        }
        cfg.tts.server_engine = self.tts_server_engine.clone();
        cfg.tts.server_voice = self.tts_server_voice.clone();
        if let Some(v) = &self.tts_phonon_voice {
            cfg.tts.phonon.voice = v.clone();
        }
        cfg.agent = self.agent.clone();
        cfg.agent.reply_window_secs = in_hosted.reply_window_secs;
        cfg.agent.speak_replies = in_hosted.speak_replies;
        cfg.agent.keep_card_pinned = in_hosted.keep_card_pinned;
        cfg.agent.local_targets = in_hosted.local_targets;
        cfg.agent.remote_commands = in_hosted.remote_commands;
        cfg.agent.run_schedules = in_hosted.run_schedules;
        cfg.openai.enabled = self.openai_enabled;
        cfg.openai.on_server = self.openai_on_server;
    }
}

/// A VoxCtrl server address as the Remote Speech Engine wants it (`…/v1`).
fn speech_endpoint(url: &str) -> String {
    let u = url.trim().trim_end_matches('/');
    if u.ends_with("/v1") {
        u.to_string()
    } else {
        format!("{u}/v1")
    }
}

/// Follow the account starting or stopping to offer a speech server while
/// hosted mode stays on. Call before [`apply_hosted`]. When it stops, the
/// user's own engine comes back instead of an address that no longer answers;
/// when it starts, the engine in use until now is the one to give back later.
pub fn sync_speech(cfg: &mut AppConfig, backup: &mut HostedBackup, creds: &HostedCredentials) {
    let was_missing = cfg.account.speech_not_offered;
    let missing = creds.speech.is_none();
    if !cfg.account.own_speech_engine {
        if missing && !was_missing {
            backup.restore_speech(cfg);
        } else if !missing && was_missing {
            backup.backend = cfg.engine.backend.clone();
            backup.remote_openai = cfg.engine.remote_openai.clone();
        }
    }
    cfg.account.speech_not_offered = missing;
}

/// Point dictation and the agent at the service, and speak replies on this
/// computer (Phonon) in the account's reply voice, unless the user picked
/// their own TTS engine (`account.own_tts_engine`). Dictation is left alone
/// when the user picked their own speech engine (`account.own_speech_engine`),
/// such as their own VoxCtrl server. Keeps what hosted mode
/// doesn't manage (language, timeouts, reply settings, targets). `offline_fallback` picks Parakeet on this
/// computer while the service is unreachable.
pub fn apply_hosted(cfg: &mut AppConfig, creds: &HostedCredentials, offline_fallback: bool) {
    if let Some(s) = creds.speech.as_ref().filter(|_| !cfg.account.own_speech_engine) {
        let r = &mut cfg.engine.remote_openai;
        r.endpoint = speech_endpoint(&s.url);
        r.api_key = s.key.clone();
        r.tls_fingerprint = s.fingerprint.clone().filter(|f| !f.trim().is_empty());
        r.protocol = RemoteProtocol::Http;
        r.model = "whisper-1".into();
        r.cleanup_on_server = false;
        r.fallback = if offline_fallback { FallbackChoice::Parakeet } else { FallbackChoice::None };
        cfg.engine.backend = BackendChoice::RemoteOpenAi;
    }
    // Replies are spoken on this computer, so no reply audio crosses the
    // network. Until the model has downloaded, the service's server speaks.
    // The user may pick another engine on this computer instead.
    if !cfg.account.own_tts_engine {
        cfg.tts.engine = TtsEngine::Phonon;
    }
    // The account's voice is Phonon's voice, whichever engine speaks.
    let voice = creds.reply_voice.trim();
    cfg.tts.phonon.voice = if voice.is_empty() { "default".into() } else { voice.to_string() };
    if let Some(a) = &creds.agent {
        cfg.agent.on_server = false;
        cfg.agent.kind = "voxagent".into();
        cfg.agent.url = a.url.trim().trim_end_matches('/').to_string();
        cfg.agent.api_key = Some(a.token.clone());
        cfg.agent.allow_test_attestation = a.trust_test_attestation;
        cfg.agent.instructions = String::new();
    }
    let name = creds.agent_name.trim();
    if !name.is_empty() {
        cfg.agent.name = name.to_string();
    }
    // AI post-processing needs a language model this account doesn't offer.
    cfg.openai.enabled = false;
    cfg.openai.on_server = false;
}

/// Whether `cfg` is still set the way hosted mode left it (the agent token
/// may have been renewed since; only addresses are compared).
pub fn hosted_applied(cfg: &AppConfig, creds: &HostedCredentials) -> bool {
    let speech_ok = cfg.account.own_speech_engine
        || creds.speech.as_ref().is_none_or(|s| {
            cfg.engine.backend == BackendChoice::RemoteOpenAi
                && cfg.engine.remote_openai.endpoint == speech_endpoint(&s.url)
                && cfg.engine.remote_openai.api_key == s.key
        });
    let agent_ok = creds.agent.as_ref().is_none_or(|a| {
        cfg.agent.kind == "voxagent" && !cfg.agent.on_server && cfg.agent.url == a.url.trim().trim_end_matches('/')
    });
    speech_ok && agent_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    fn creds() -> HostedCredentials {
        HostedCredentials {
            agent: Some(HostedAgent {
                url: "https://agent.example.net/".into(),
                token: "eyJ.a.b".into(),
                trust_test_attestation: true,
            }),
            speech: Some(HostedSpeech {
                url: "https://speech.example.net".into(),
                key: Some("vxu_1".into()),
                fingerprint: None,
            }),
            agent_name: "Jarvis".into(),
            reply_voice: "custom:Gv0ice".into(),
        }
    }

    #[test]
    fn origin_and_effective_server() {
        assert_eq!(origin("https://Agent.example.net/v1"), "https://Agent.example.net");
        assert_eq!(origin("HTTPS://a.b:8443"), "https://a.b:8443");
        assert_eq!(origin("ftp://x"), "");
        assert_eq!(origin("nonsense"), "");
        let mut agent = AgentConfig::default();
        let acct = AccountConfig::default();
        assert_eq!(
            acct.effective_server(&agent),
            DEFAULT_ACCOUNT_SERVER,
            "a Hermes agent is not an account server: the default is offered"
        );
        agent.kind = "voxagent".into();
        agent.url = "https://agent.example.net/v1".into();
        assert_eq!(acct.effective_server(&agent), "https://agent.example.net");
        let acct = AccountConfig { server: "https://acct.example.net/account".into(), ..Default::default() };
        assert_eq!(acct.effective_server(&agent), "https://acct.example.net");
    }

    #[test]
    fn apply_then_restore_round_trips() {
        let mut cfg = AppConfig::default();
        cfg.engine.backend = BackendChoice::Parakeet;
        cfg.engine.remote_openai.endpoint = "http://home:8000/v1".into();
        cfg.engine.remote_openai.api_key = Some("mine".into());
        cfg.tts.engine = TtsEngine::KittenTts2;
        cfg.agent.name = "Hermes".into();
        cfg.agent.url = "http://hermes:8642".into();
        cfg.openai.enabled = true;
        let before = cfg.clone();
        let backup = HostedBackup::of(&cfg);

        apply_hosted(&mut cfg, &creds(), false);
        assert_eq!(cfg.engine.backend, BackendChoice::RemoteOpenAi);
        assert_eq!(cfg.engine.remote_openai.endpoint, "https://speech.example.net/v1");
        assert_eq!(cfg.engine.remote_openai.api_key.as_deref(), Some("vxu_1"));
        assert_eq!(cfg.engine.remote_openai.fallback, FallbackChoice::None);
        assert_eq!(cfg.tts.engine, TtsEngine::Phonon, "replies are spoken on this computer");
        assert_eq!(cfg.tts.phonon.voice, "custom:Gv0ice");
        assert_eq!(cfg.agent.kind, "voxagent");
        assert!(!cfg.agent.on_server);
        assert_eq!(cfg.agent.url, "https://agent.example.net");
        assert_eq!(cfg.agent.api_key.as_deref(), Some("eyJ.a.b"));
        assert!(cfg.agent.allow_test_attestation);
        assert_eq!(cfg.agent.name, "Jarvis");
        assert!(!cfg.openai.enabled);
        assert!(hosted_applied(&cfg, &creds()));

        // Changes made in hosted mode to what it doesn't manage survive.
        cfg.agent.speak_replies = !before.agent.speak_replies;
        cfg.agent.remote_commands = true;
        cfg.audio.gain = 1.7;
        backup.restore(&mut cfg);
        assert!(cfg.agent.remote_commands, "remote agent commands are kept");
        assert_eq!(cfg.engine, before.engine);
        assert_eq!(cfg.tts.engine, before.tts.engine);
        assert_eq!(cfg.tts.phonon.voice, before.tts.phonon.voice);
        assert_eq!(cfg.agent.url, before.agent.url);
        assert_eq!(cfg.agent.name, "Hermes");
        assert_eq!(cfg.agent.speak_replies, !before.agent.speak_replies);
        assert!(cfg.openai.enabled);
        assert!((cfg.audio.gain - 1.7).abs() < f32::EPSILON);
        assert!(!hosted_applied(&cfg, &creds()));
    }

    #[test]
    fn offline_fallback_and_partial_credentials() {
        let mut cfg = AppConfig::default();
        apply_hosted(&mut cfg, &creds(), true);
        assert_eq!(cfg.engine.remote_openai.fallback, FallbackChoice::Parakeet);

        // No speech offered: dictation stays as it was.
        let mut cfg = AppConfig::default();
        let only_agent = HostedCredentials { speech: None, ..creds() };
        apply_hosted(&mut cfg, &only_agent, false);
        assert_eq!(cfg.engine.backend, AppConfig::default().engine.backend);
        assert_eq!(cfg.agent.kind, "voxagent");
        assert!(hosted_applied(&cfg, &only_agent));
    }

    #[test]
    fn own_tts_engine_is_kept() {
        let mut cfg = AppConfig::default();
        cfg.tts.engine = TtsEngine::Piper;
        let backup = HostedBackup::of(&cfg);
        apply_hosted(&mut cfg, &creds(), false);
        assert_eq!(cfg.tts.engine, TtsEngine::Phonon);

        // The user picks Kitten in hosted mode: renewals leave it alone.
        cfg.tts.engine = TtsEngine::KittenTts2;
        cfg.account.own_tts_engine = true;
        apply_hosted(&mut cfg, &creds(), false);
        assert_eq!(cfg.tts.engine, TtsEngine::KittenTts2, "the user's engine stays");
        assert_eq!(cfg.tts.phonon.voice, "custom:Gv0ice", "the account voice is still Phonon's");
        assert_eq!(cfg.engine.backend, BackendChoice::RemoteOpenAi, "dictation still on the service");
        assert!(hosted_applied(&cfg, &creds()));

        // Leaving hosted mode keeps the engine they picked.
        backup.restore(&mut cfg);
        assert_eq!(cfg.tts.engine, TtsEngine::KittenTts2);
        assert_eq!(cfg.tts.phonon.voice, AppConfig::default().tts.phonon.voice);
    }

    #[test]
    fn own_speech_engine_is_kept() {
        let mut cfg = AppConfig::default();
        let backup = HostedBackup::of(&cfg);
        apply_hosted(&mut cfg, &creds(), false);
        assert_eq!(cfg.engine.remote_openai.endpoint, "https://speech.example.net/v1");

        // The user points dictation at their own VoxCtrl server in hosted mode.
        cfg.account.own_speech_engine = true;
        cfg.engine.remote_openai.endpoint = "https://home.lan:8765/v1".into();
        cfg.engine.remote_openai.api_key = Some("vxk_own".into());
        apply_hosted(&mut cfg, &creds(), true);
        assert_eq!(cfg.engine.backend, BackendChoice::RemoteOpenAi);
        assert_eq!(cfg.engine.remote_openai.endpoint, "https://home.lan:8765/v1", "renewals leave it alone");
        assert_eq!(cfg.engine.remote_openai.api_key.as_deref(), Some("vxk_own"));
        assert_eq!(cfg.agent.url, "https://agent.example.net", "the agent is still the service's");
        assert!(hosted_applied(&cfg, &creds()));

        // Leaving hosted mode keeps the server they picked.
        backup.restore(&mut cfg);
        assert_eq!(cfg.engine.remote_openai.endpoint, "https://home.lan:8765/v1");

        // Picking Vox Services again hands dictation back to the service.
        cfg.account.own_speech_engine = false;
        apply_hosted(&mut cfg, &creds(), false);
        assert_eq!(cfg.engine.remote_openai.endpoint, "https://speech.example.net/v1");
    }

    #[test]
    fn an_account_without_speech_leaves_dictation_to_the_user() {
        let mut cfg = AppConfig::default();
        cfg.engine.backend = BackendChoice::Parakeet;
        let mut backup = HostedBackup::of(&cfg);
        let only_agent = HostedCredentials { speech: None, ..creds() };
        sync_speech(&mut cfg, &mut backup, &only_agent);
        apply_hosted(&mut cfg, &only_agent, false);
        assert!(cfg.account.speech_not_offered);
        assert_eq!(cfg.engine.backend, BackendChoice::Parakeet);

        // An engine changed meanwhile is the user's: a renewal and leaving hosted mode keep it.
        cfg.engine.backend = BackendChoice::Moonshine;
        sync_speech(&mut cfg, &mut backup, &only_agent);
        assert_eq!(cfg.engine.backend, BackendChoice::Moonshine);
        let mut left = cfg.clone();
        backup.restore(&mut left);
        assert_eq!(left.engine.backend, BackendChoice::Moonshine);
        assert!(!left.account.speech_not_offered);

        // The account starts to offer speech: used, and Moonshine is what comes back.
        sync_speech(&mut cfg, &mut backup, &creds());
        apply_hosted(&mut cfg, &creds(), false);
        assert!(!cfg.account.speech_not_offered);
        assert_eq!(cfg.engine.backend, BackendChoice::RemoteOpenAi);

        // It stops: no stale address of the service is left behind.
        sync_speech(&mut cfg, &mut backup, &only_agent);
        apply_hosted(&mut cfg, &only_agent, false);
        assert_eq!(cfg.engine.backend, BackendChoice::Moonshine);
        assert_eq!(cfg.engine.remote_openai, AppConfig::default().engine.remote_openai);
    }

    #[test]
    fn losing_speech_keeps_an_engine_picked_by_hand() {
        let mut cfg = AppConfig::default();
        let mut backup = HostedBackup::of(&cfg);
        apply_hosted(&mut cfg, &creds(), false);
        cfg.account.own_speech_engine = true;
        cfg.engine.backend = BackendChoice::Cohere;
        sync_speech(&mut cfg, &mut backup, &HostedCredentials { speech: None, ..creds() });
        assert_eq!(cfg.engine.backend, BackendChoice::Cohere);
    }

    #[test]
    fn backup_survives_json() {
        let b = HostedBackup::of(&AppConfig::default());
        let text = serde_json::to_string(&b).unwrap();
        let back: HostedBackup = serde_json::from_str(&text).unwrap();
        assert_eq!(back, b);
    }
}
