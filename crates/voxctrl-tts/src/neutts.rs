//! NeuTTS Mini 1 (Neuphonic) text-to-speech. Experimental.
//!
//! Model: <https://huggingface.co/neuphonic/neutts-mini-1>, 37M parameters,
//! seven of its nine languages. It runs on the CPU in
//! `voxctrl-neutts-sidecar`, because its runtime brings a ggml of its own; the
//! sidecar's `main.rs` has the protocol. Audio is streamed as it is made.
//!
//! Neuphonic's repository asks each person for an account and their agreement,
//! which an app can't give for them. The NeuTTS Open License lets anyone pass
//! the files on with the licence, so they come from this project's copy, held
//! to Neuphonic's checksums. VoxCtrl Keys offers the same model.
//!
//! A voice of the user's own is made from a clip in the shared voice folder
//! and its transcript (`<id>.txt`), once, and kept in `.neutts/` beside it.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tracing::{info, warn};
use voxctrl_config::{NeuTtsConfig, TtsConfig};

use crate::audiocpp::{self, resolve_model_dir};
use crate::clip::Clip;
use crate::utterance::Utterance;

pub const NEUTTS_SAMPLE_RATE: u32 = 24_000;
pub const SIDECAR_NAME: &str = "voxctrl-neutts-sidecar";
const MODEL_REPO: &str = "JRufer/neutts-mini-1";
/// As Phonon: enough for faster than real time, and the rest of the processor
/// stays free for dictation.
const DEFAULT_THREADS: u32 = 2;
/// What NeuTTS takes: up to 20 seconds of speech, and under 3 is too little.
pub const MAX_CLIP_SECONDS: f32 = 20.0;
const MIN_CLIP_SECONDS: f32 = 2.0;

struct ModelFile {
    name: &'static str,
    bytes: u64,
    sha256: &'static str,
}

const BACKBONE: ModelFile = ModelFile {
    name: "neutts-backbone-q8_0.gguf",
    bytes: 54_083_840,
    sha256: "03385d49ed39ff33cb560cb996b4d687c2bd504d9f9cc4bc1e829ee6deb7c119",
};
const DECODER: ModelFile = ModelFile {
    name: "neutts-decoder-q8_0.gguf",
    bytes: 24_452_704,
    sha256: "3d08dd4dc9ba827b15aa14dc6e3f84bf5fee78d72f4e70ceb204090025bdc72d",
};
/// Makes voices.
const ENCODER: ModelFile = ModelFile {
    name: "neutts-voice-encoder-q8_0.gguf",
    bytes: 49_207_712,
    sha256: "716fae94ff76eabd4dca162e6b07f37f4c8b020478bf67ee84dc0b7f9a7a4f08",
};
const MODEL_FILES: [&ModelFile; 3] = [&BACKBONE, &DECODER, &ENCODER];

pub const NEUTTS_LICENSE_NOTE: &str = "NeuTTS Mini 1 by Neuphonic is under the NeuTTS Open License 1.1: free to use, \
     except commercially by an organization with a yearly revenue of US$1 million or more, which needs a license \
     from Neuphonic. Clone only voices you have the right to use.";

/// The whole licence: everyone who gets NeuTTS has to get this with it.
pub const NEUTTS_LICENSE: &str = include_str!("../../../packaging/third-party-licenses/neutts/LICENSE");

/// Codes and names, in the order the UI lists them.
pub const NEUTTS_LANGUAGES: &[(&str, &str)] = &[
    ("en", "English"),
    ("fr", "French"),
    ("de", "German"),
    ("es", "Spanish"),
    ("pt", "Portuguese"),
    ("it", "Italian"),
    ("ko", "Korean"),
];

/// A voice that comes with NeuTTS.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct NeuTtsVoice {
    pub name: &'static str,
    pub gender: &'static str,
    pub language: &'static str,
    /// What its recording says, which opening it needs.
    #[serde(skip)]
    transcript: &'static str,
}

const fn voice(
    name: &'static str,
    gender: &'static str,
    language: &'static str,
    transcript: &'static str,
) -> NeuTtsVoice {
    NeuTtsVoice { name, gender, language, transcript }
}

/// From the runtime's `neutts/voices/voices.json`, without Chinese and
/// Japanese, whose data is not in the sidecar.
pub static NEUTTS_VOICES: &[NeuTtsVoice] = &[
    voice("Amelia", "female", "en", "It is part of the National Underground Railroad Network"),
    voice("Oscar", "male", "en", "Bitcoin mining can be done with graphics cards"),
    voice("Camille", "female", "fr", "Il peut être tiré en fil fin, qui peut être tordu"),
    voice("Chloe", "female", "fr", "Il peut être tiré en fil fin, qui peut être tordu et tressé."),
    voice("Louis", "male", "fr", "très vivante des penchants spirituels de Muhammad."),
    voice("Lena", "female", "de", "Partikeln – Neutronen und Protonen."),
    voice("Jonas", "male", "de", "jeden, vom König bis zum einfachen Bürger."),
    voice("Felix", "male", "de", "Man darf gespannt sein, was aus der Tastatur werden wird, wenn etwas"),
    voice("Lucia", "female", "es", "en las aves que todavía las asemejan a los dinosaurios."),
    voice("Carmen", "female", "es", "Un ejemplo es visitar, tomar fotografías"),
    voice("Diego", "male", "es", "Sus adeptos se proponen adoptar ciertas formas de vida"),
    voice("Beatriz", "female", "pt", "pode decidir que criar um bebê não é do interesse deles,"),
    voice("Rafael", "male", "pt", "quilômetros de espessura no lado visível"),
    voice("Giulia", "female", "it", "Il termine acaro è usato formalmente dagli entomologi"),
    voice("Marco", "male", "it", "gli studenti possono accedere alle informazioni in qualsiasi momento."),
    voice("Minji", "female", "ko", "잠수함은 물밑에서 움직이도록 설계된 배이며,"),
    voice("Junho", "male", "ko", "이십 세기의 연구에 따르면 숨겨지거나 나타나는 두 가지 유전적"),
];

// ── Files ─────────────────────────────────────────────────────────────────────

pub fn neutts_model_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("voxctrl").join("models").join("neutts-mini-1")
}

pub fn resolve_neutts_dir(model_dir: &str) -> PathBuf {
    resolve_model_dir(model_dir, neutts_model_dir)
}

/// Every model file is there, whole.
pub fn is_neutts_ready(model_dir: &str) -> bool {
    let dir = resolve_neutts_dir(model_dir);
    MODEL_FILES.iter().all(|f| std::fs::metadata(dir.join(f.name)).is_ok_and(|m| m.len() == f.bytes))
}

/// Whether this install can run NeuTTS: its sidecar ships beside the app, on
/// Linux.
pub fn neutts_available() -> bool {
    cfg!(target_os = "linux") && voxctrl_config::find_helper_binary(SIDECAR_NAME).is_some()
}

pub(crate) const NEUTTS_MISSING: &str = "This install of VoxCtrl has no NeuTTS (the voxctrl-neutts-sidecar program). \
     It comes with the Linux packages. Choose another engine.";

/// Downloads the model (128 MB) into `model_dir`. The repository is public, so
/// `hf_token` is optional.
pub async fn download_neutts_assets(model_dir: &str, hf_token: Option<String>) -> Result<()> {
    let dir = resolve_neutts_dir(model_dir);
    tokio::fs::create_dir_all(&dir).await.with_context(|| format!("create NeuTTS model dir {}", dir.display()))?;
    for file in MODEL_FILES {
        let dest = dir.join(file.name);
        if tokio::fs::metadata(&dest).await.is_ok_and(|m| m.len() == file.bytes) {
            continue;
        }
        info!("Downloading NeuTTS {}...", file.name);
        // Under another name until its checksum is right.
        let unchecked = dir.join(format!("{}.unchecked", file.name));
        audiocpp::download_hf_file(&format!("hf://{MODEL_REPO}/{}", file.name), &unchecked, hf_token.as_deref())
            .await
            .with_context(|| format!("download NeuTTS {}", file.name))?;
        let got = {
            let path = unchecked.clone();
            tokio::task::spawn_blocking(move || -> Result<String> {
                Ok(hex::encode(Sha256::digest(std::fs::read(path)?)))
            })
            .await??
        };
        if got != file.sha256 {
            let _ = tokio::fs::remove_file(&unchecked).await;
            bail!("The download of {} was damaged. Try again.", file.name);
        }
        tokio::fs::rename(&unchecked, &dest).await?;
    }
    info!("NeuTTS assets ready in {}", dir.display());
    Ok(())
}

// ── Voices ────────────────────────────────────────────────────────────────────

fn known_language(code: &str) -> Option<&'static str> {
    let code = code.trim();
    NEUTTS_LANGUAGES.iter().find(|(c, _)| c.eq_ignore_ascii_case(code)).map(|(c, _)| *c)
}

fn is_clone_mode(cfg: &NeuTtsConfig) -> bool {
    cfg.voice_mode == "clone"
}

fn preset(name: &str) -> Result<&'static NeuTtsVoice> {
    let name = name.trim();
    if name.is_empty() {
        return Ok(&NEUTTS_VOICES[0]);
    }
    NEUTTS_VOICES
        .iter()
        .find(|v| v.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| anyhow::anyhow!("NeuTTS has no voice named '{name}'. Pick one in TTS settings."))
}

/// A clip and its words, ready to make a voice from.
struct OwnClip {
    path: PathBuf,
    transcript: String,
    language: &'static str,
    /// The voice made from exactly this clip, these words and this language.
    voice: PathBuf,
}

fn own_clip(cfg: &NeuTtsConfig) -> Result<OwnClip> {
    let id = cfg.cloned_voice.trim();
    if id.is_empty() {
        bail!("NeuTTS is set to a voice of your own, but no voice clip is selected.");
    }
    let path = crate::pocket::custom_voice_clips(&cfg.voice_dir)
        .into_iter()
        .find(|(clip, _)| clip == id)
        .map(|(_, path)| path)
        .ok_or_else(|| anyhow::anyhow!("The voice clip '{id}' was not found in the voice folder."))?;
    let transcript = std::fs::read_to_string(path.with_extension("txt")).unwrap_or_default();
    // One line: how the model takes it.
    let transcript = transcript.split_whitespace().collect::<Vec<_>>().join(" ");
    if transcript.is_empty() {
        bail!("NeuTTS needs the words said in '{id}'. Add them under the voice in TTS settings.");
    }
    let language = known_language(&cfg.language).unwrap_or("en");
    let mut hasher = Sha256::new();
    hasher.update(std::fs::read(&path).with_context(|| format!("read {}", path.display()))?);
    hasher.update(format!("\0{language}\0{transcript}"));
    let key = hex::encode(&hasher.finalize()[..8]);
    let voice = made_voices_dir(&path).join(format!("{id}.{key}.mtv"));
    Ok(OwnClip { path, transcript, language, voice })
}

fn made_voices_dir(clip: &Path) -> PathBuf {
    clip.parent().unwrap_or(Path::new(".")).join(".neutts")
}

/// Forget voices made from an earlier version of clip `id`, or from a clip
/// that is gone.
fn remove_stale_voices(clip: &Path, id: &str) {
    let Ok(entries) = std::fs::read_dir(made_voices_dir(clip)) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let Some((of, _)) = name.strip_suffix(".mtv").and_then(|n| n.rsplit_once('.')) else { continue };
        if of == id || !clip.with_file_name(format!("{of}.wav")).exists() {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// What the runtime noticed about a new voice, in words, from its
/// `NEUTTS_VOICE_WARN_*` bits. Timing and edge noise say nothing a person
/// could act on.
fn warnings(bits: u64) -> Vec<&'static str> {
    [
        (1 << 4, "The words don't seem to match what is said in the clip."),
        (1 << 0, "The clip is short. 5 to 8 seconds of speech sound more like the speaker."),
        (1 << 1, "The clip is long, which slows speaking down. 5 to 8 seconds are enough."),
        (1 << 5, "There is steady noise in the clip, which the voice will have too."),
        (1 << 6, "The clip sounds like a phone call, and the voice will too."),
        (1 << 7, "There is a lot of echo in the clip, which the voice will have too."),
    ]
    .into_iter()
    .filter(|(bit, _)| bits & bit != 0)
    .map(|(_, text)| text)
    .collect()
}

// ── Text ──────────────────────────────────────────────────────────────────────

/// One call speaks at most 30 seconds. This is about 20 seconds of English.
const MAX_PIECE: usize = 280;

/// How long a character takes to say, in letters of English: a digit is a
/// word, and a Korean, Chinese or Japanese character a syllable.
fn weight(c: char) -> usize {
    match c {
        c if c.is_numeric() => 5,
        '\u{1100}'..='\u{11FF}' | '\u{2E80}'..='\u{D7FF}' | '\u{F900}'..='\u{FAFF}' => 2,
        _ => 1,
    }
}

/// `text` in pieces NeuTTS can speak, ended at a sentence, else after a comma,
/// else at a space.
fn pieces(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        let mut used = 0;
        let (mut sentence, mut comma, mut space) = (None, None, None);
        let mut end = rest.len();
        let mut chars = rest.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            used += weight(c);
            if used > MAX_PIECE {
                end = at;
                break;
            }
            let after = at + c.len_utf8();
            let before_space = chars.peek().is_none_or(|(_, next)| next.is_whitespace());
            match c {
                '\n' => sentence = Some(after),
                '.' | '!' | '?' | '…' if before_space => sentence = Some(after),
                ',' | ';' | ':' if before_space => comma = Some(after),
                c if c.is_whitespace() => space = Some(after),
                _ => {}
            }
        }
        if end < rest.len() {
            end = sentence.or(comma).or(space).unwrap_or(end);
        }
        let piece = rest[..end].split_whitespace().collect::<Vec<_>>().join(" ");
        // A piece with nothing to say ("..." or "—") is refused.
        if piece.chars().any(char::is_alphanumeric) {
            out.push(piece);
        }
        rest = rest[end..].trim_start();
    }
    out
}

// ── Sidecar ───────────────────────────────────────────────────────────────────

/// The running sidecar with the model loaded.
pub struct NeuTtsSession {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    dir: PathBuf,
    threads: u32,
    /// It stopped answering; start another.
    broken: bool,
}

impl Drop for NeuTtsSession {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn threads(cfg: &NeuTtsConfig) -> u32 {
    if cfg.threads == 0 {
        DEFAULT_THREADS
    } else {
        cfg.threads.min(64)
    }
}

impl NeuTtsSession {
    fn start(cfg: &NeuTtsConfig) -> Result<Self> {
        let binary = neutts_available()
            .then(|| voxctrl_config::find_helper_binary(SIDECAR_NAME))
            .flatten()
            .ok_or_else(|| anyhow::anyhow!(NEUTTS_MISSING))?;
        if !is_neutts_ready(&cfg.model_dir) {
            bail!("NeuTTS model not found. Download it from TTS settings.");
        }
        let dir = resolve_neutts_dir(&cfg.model_dir);
        let started = std::time::Instant::now();
        let mut session = Self::spawn(&binary, dir.clone(), threads(cfg))?;
        session.call(
            "load",
            json!({
                "backbone": dir.join(BACKBONE.name),
                "decoder": dir.join(DECODER.name),
                "data_dir": dir.join("runtime"),
                "threads": session.threads,
            }),
            &mut |_| true,
        )?;
        info!("NeuTTS loaded from {} in {:?} ({} threads)", dir.display(), started.elapsed(), session.threads);
        Ok(session)
    }

    fn spawn(binary: &Path, dir: PathBuf, threads: u32) -> Result<Self> {
        let mut cmd = Command::new(binary);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        #[cfg(target_os = "linux")]
        audiocpp::die_with_this_process(&mut cmd);
        let mut child = cmd.spawn().with_context(|| format!("start {}", binary.display()))?;
        let stdin = child.stdin.take().context("sidecar stdin missing")?;
        let stdout = BufReader::new(child.stdout.take().context("sidecar stdout missing")?);
        Ok(Self { child, stdin, stdout, next_id: 1, dir, threads, broken: false })
    }

    fn is_for(&self, cfg: &NeuTtsConfig) -> bool {
        !self.broken && self.dir == resolve_neutts_dir(&cfg.model_dir) && self.threads == threads(cfg)
    }

    fn send(&mut self, message: &Value) -> Result<()> {
        writeln!(self.stdin, "{message}").and_then(|()| self.stdin.flush()).map_err(|e| {
            self.broken = true;
            anyhow::anyhow!("the NeuTTS sidecar has stopped ({e})")
        })
    }

    /// One request. `audio` gets the samples that arrive before the answer and
    /// returns false to have no more.
    fn call(&mut self, method: &str, params: Value, audio: &mut dyn FnMut(Vec<i16>) -> bool) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        let mut wanted = true;
        loop {
            let mut line = String::new();
            if !matches!(self.stdout.read_line(&mut line), Ok(n) if n > 0) {
                self.broken = true;
                bail!("the NeuTTS sidecar exited unexpectedly");
            }
            let message: Value = serde_json::from_str(&line).inspect_err(|_| self.broken = true)?;
            if message["method"] == "audio" {
                let pcm = message["params"]["pcm_b64"].as_str().unwrap_or_default();
                let bytes = STANDARD.decode(pcm).context("NeuTTS audio")?;
                let samples = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
                if wanted && !audio(samples) {
                    wanted = false;
                    self.send(&json!({ "jsonrpc": "2.0", "method": "cancel" }))?;
                }
                continue;
            }
            if let Some(error) = message.get("error") {
                bail!("NeuTTS: {}", error["message"].as_str().unwrap_or("unknown error"));
            }
            return Ok(message["result"].clone());
        }
    }

    /// The voice to speak with, as the sidecar takes it, and the language of
    /// the text. Makes the user's own voice first when there is none yet.
    fn voice(&mut self, cfg: &NeuTtsConfig, requested: Option<&str>) -> Result<(Value, &'static str)> {
        let requested = requested.map(str::trim).filter(|v| !v.is_empty());
        if requested.is_none() && is_clone_mode(cfg) {
            let own = own_clip(cfg)?;
            if !own.voice.exists() {
                for warning in self.make_voice(&own, cfg.cloned_voice.trim())? {
                    warn!("NeuTTS voice: {warning}");
                }
            }
            let voice = json!({ "path": own.voice, "transcript": own.transcript, "language": own.language });
            return Ok((voice, own.language));
        }
        let v = preset(requested.unwrap_or(&cfg.voice))?;
        let path = self.dir.join("runtime").join("voices").join(format!("{}.mtv", v.name.to_lowercase()));
        let voice = json!({ "path": path, "transcript": v.transcript, "language": v.language });
        Ok((voice, known_language(&cfg.language).unwrap_or(v.language)))
    }

    fn make_voice(&mut self, own: &OwnClip, id: &str) -> Result<Vec<&'static str>> {
        let clip = Clip::read(&own.path)?;
        let seconds = clip.seconds();
        if seconds > MAX_CLIP_SECONDS {
            bail!(
                "The voice clip '{id}' is {seconds:.0} seconds long, and NeuTTS takes up to {MAX_CLIP_SECONDS:.0}. \
                 Make a short copy of it in TTS settings."
            );
        }
        if seconds < MIN_CLIP_SECONDS {
            bail!("The voice clip '{id}' is too short. 5 to 8 seconds of speech work best.");
        }
        std::fs::create_dir_all(made_voices_dir(&own.path)).context("create the folder for NeuTTS voices")?;
        remove_stale_voices(&own.path, id);
        let started = std::time::Instant::now();
        let pcm: Vec<u8> = clip.samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let made = self
            .call(
                "create_voice",
                json!({
                    "encoder": self.dir.join(ENCODER.name),
                    "pcm_b64": STANDARD.encode(pcm),
                    "rate": clip.rate,
                    "transcript": own.transcript,
                    "language": own.language,
                    "out": own.voice,
                }),
                &mut |_| true,
            )
            .context("NeuTTS could not make a voice from this clip")?;
        info!("Made a NeuTTS voice from {seconds:.1} s of speech in {:?}", started.elapsed());
        Ok(warnings(made["warnings"].as_u64().unwrap_or(0)))
    }

    fn speak(
        &mut self,
        cfg: &NeuTtsConfig,
        text: &str,
        voice: Option<&str>,
        audio: &mut dyn FnMut(Vec<i16>) -> bool,
    ) -> Result<()> {
        let (voice, language) = self.voice(cfg, voice)?;
        let mut wanted = true;
        for piece in pieces(text) {
            let done =
                self.call("speak", json!({ "text": piece, "language": language, "voice": voice }), &mut |samples| {
                    wanted = audio(samples);
                    wanted
                })?;
            if !wanted {
                break;
            }
            if done["cut_short"] == true {
                warn!("NeuTTS reached its 30-second limit before the end of a sentence");
            }
        }
        Ok(())
    }
}

/// Make the voice `config` picks from its clip now, if it is not made yet, and
/// say what is worth knowing about it. For Settings, so that a clip or words
/// that don't work are found out there and not at the next reply.
pub fn make_neutts_voice(config: &TtsConfig) -> Result<Vec<&'static str>> {
    let own = own_clip(&config.neutts)?;
    if own.voice.exists() {
        return Ok(Vec::new());
    }
    NeuTtsSession::start(&config.neutts)?.make_voice(&own, config.neutts.cloned_voice.trim())
}

/// Starts the sidecar and loads the model into `slot`, unless the right one is
/// there already, and says a word unheard, so the first sentence is quick.
pub(crate) fn ensure_neutts_loaded(config: &TtsConfig, slot: &mut Option<NeuTtsSession>) -> Result<()> {
    if slot.as_ref().is_some_and(|s| s.is_for(&config.neutts)) {
        return Ok(());
    }
    *slot = None;
    let mut session = NeuTtsSession::start(&config.neutts)?;
    session.speak(&config.neutts, "Hi.", None, &mut |_| false)?;
    *slot = Some(session);
    Ok(())
}

/// Text in, a 16-bit WAV out, for the server.
pub(crate) fn synth_neutts(config: &TtsConfig, u: &Utterance, slot: &mut Option<NeuTtsSession>) -> Result<Vec<u8>> {
    ensure_neutts_loaded(config, slot)?;
    let session = slot.as_mut().expect("loaded above");
    let mut pcm: Vec<u8> = Vec::new();
    session.speak(&config.neutts, &u.text, u.voice.as_deref(), &mut |samples| {
        pcm.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
        true
    })?;
    Ok(crate::synth::pcm16_to_wav(&pcm, NEUTTS_SAMPLE_RATE))
}

/// Speaks through `sink`, starting playback at the first piece of audio.
#[cfg(feature = "playback")]
pub(crate) fn speak_neutts(
    config: &TtsConfig,
    u: &Utterance,
    slot: &mut Option<NeuTtsSession>,
    on_playback_start: &Option<crate::utterance::PlaybackStartCallback>,
    sink: &rodio::Sink,
    generation_counter: &std::sync::Arc<std::sync::atomic::AtomicU32>,
    generation: u32,
) -> Result<()> {
    use std::sync::atomic::Ordering;

    ensure_neutts_loaded(config, slot)?;
    if u.source_label.as_deref() == Some("prewarm") {
        return Ok(());
    }
    let session = slot.as_mut().expect("loaded above");
    let mut started = false;
    session.speak(&config.neutts, &u.text, u.voice.as_deref(), &mut |samples| {
        // Checked before appending: a stop lands mid-generation, and
        // appending would restart a stopped sink.
        if generation_counter.load(Ordering::SeqCst) != generation {
            return false;
        }
        if !started {
            started = true;
            // Streamed: the length isn't known until the last piece.
            if let Some(ref cb) = on_playback_start {
                cb(None);
            }
        }
        sink.append(rodio::buffer::SamplesBuffer::new(1, NEUTTS_SAMPLE_RATE, samples));
        true
    })?;
    sink.sleep_until_end();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_lives_in_its_own_folder_and_must_be_whole() {
        assert!(neutts_model_dir().ends_with("neutts-mini-1"));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap();
        assert!(!is_neutts_ready(path));
        for f in MODEL_FILES {
            std::fs::File::create(dir.path().join(f.name)).unwrap().set_len(f.bytes).unwrap();
        }
        assert!(is_neutts_ready(path));
        std::fs::write(dir.path().join(DECODER.name), b"half").unwrap();
        assert!(!is_neutts_ready(path));
    }

    #[test]
    fn every_language_has_a_voice_and_the_licence_is_carried() {
        assert_eq!(NEUTTS_VOICES.len(), 17);
        for (code, _) in NEUTTS_LANGUAGES {
            assert!(NEUTTS_VOICES.iter().any(|v| v.language == *code), "{code}");
        }
        assert!(NEUTTS_VOICES.iter().all(|v| known_language(v.language).is_some()));
        assert!(NEUTTS_LICENSE.contains("NeuTTS Open License v1.1"));
    }

    #[test]
    fn a_voice_is_found_by_name_and_a_wrong_name_is_an_error() {
        assert_eq!(preset("").unwrap().name, "Amelia");
        assert_eq!(preset(" lena ").unwrap().name, "Lena");
        assert!(preset("Nobody").is_err());
        assert_eq!(known_language("FR"), Some("fr"));
        assert_eq!(known_language("ja"), None);
    }

    #[test]
    fn an_own_voice_needs_a_clip_and_its_words() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = NeuTtsConfig {
            voice_mode: "clone".into(),
            voice_dir: dir.path().to_str().unwrap().into(),
            ..Default::default()
        };
        let error = |cfg: &NeuTtsConfig| own_clip(cfg).err().unwrap().to_string();
        assert!(error(&cfg).contains("no voice clip is selected"));
        cfg.cloned_voice = "Ada".into();
        assert!(error(&cfg).contains("not found"));
        std::fs::write(dir.path().join("Ada.wav"), b"one").unwrap();
        assert!(error(&cfg).contains("words said in 'Ada'"));
        std::fs::write(dir.path().join("Ada.txt"), "Hello\n  there. ").unwrap();
        let first = own_clip(&cfg).unwrap();
        assert_eq!((first.transcript.as_str(), first.language), ("Hello there.", "en"));
        assert_eq!(own_clip(&cfg).unwrap().voice, first.voice);

        // Another recording, words or language is another voice.
        cfg.language = "de".into();
        let german = own_clip(&cfg).unwrap();
        assert_eq!(german.language, "de");
        assert_ne!(german.voice, first.voice);
        std::fs::write(dir.path().join("Ada.wav"), b"two").unwrap();
        assert_ne!(own_clip(&cfg).unwrap().voice, german.voice);
    }

    #[test]
    fn voices_of_changed_and_deleted_clips_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let clip = dir.path().join("Ada.wav");
        let made = made_voices_dir(&clip);
        std::fs::create_dir_all(&made).unwrap();
        for name in ["Ada.wav", "Bo.wav"] {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        for name in ["Ada.0123.mtv", "Bo.0123.mtv", "Gone.0123.mtv"] {
            std::fs::write(made.join(name), b"x").unwrap();
        }
        remove_stale_voices(&clip, "Ada");
        let left: Vec<_> = std::fs::read_dir(&made).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, ["Bo.0123.mtv"]);
    }

    #[test]
    fn long_text_is_split_where_a_speaker_would_pause() {
        assert_eq!(pieces("  Hello there.  "), ["Hello there."]);
        assert!(pieces(" ... — ").is_empty());
        let sentence = "This sentence is here to be long enough, and then some more of it follows. ";
        let text = sentence.repeat(20);
        let split = pieces(&text);
        assert!(split.len() > 4);
        assert!(split.iter().all(|p| p.ends_with("follows.") && p.len() <= MAX_PIECE));
        assert_eq!(split.join(" "), text.trim());
        // No sentence, no comma: at a space; and no space at all.
        assert!(pieces(&"word ".repeat(200)).iter().all(|p| p.ends_with("word")));
        assert_eq!(pieces(&"é".repeat(600)).concat().chars().count(), 600);
        // Digits and Korean take longer to say.
        assert!(pieces(&"4815 ".repeat(30)).len() > 1);
        assert!(pieces(&"가".repeat(200)).len() > 1);
        // "3.14" is not the end of a sentence.
        let long = format!("{} costs 3.14 {}", "a".repeat(200), "b".repeat(100));
        assert!(pieces(&long)[0].ends_with("3.14"));
    }

    #[test]
    fn warnings_come_with_the_one_about_the_words_first() {
        assert!(warnings(0).is_empty());
        assert!(warnings((1 << 2) | (1 << 3)).is_empty());
        assert!(warnings((1 << 4) | (1 << 0))[0].contains("words"));
    }
}
