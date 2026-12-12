//! Backup and restore of everything this server keeps on disk, for
//! `GET /admin/v1/backup` and `POST /admin/v1/restore` (docs/server.md,
//! "Backup and restore").
//!
//! A backup is a gzipped tar:
//!
//! | Entry | What |
//! |---|---|
//! | `manifest.json` | Format, server version, when, and the `VOXCTRL_SERVER_*` environment the server ran with |
//! | `config/server.toml` | The config file, whatever it is called on disk |
//! | `config/keys.json`, `config/server-cert.pem`, `config/server-key.pem`, `config/voxagent-device-key.json` | Per-user keys, the TLS identity clients pinned, the hosted agent device key |
//! | `data/client-voices/<client>/<file>` | Voices clients uploaded |
//! | `data/client-voice-samples/<client>.wav` | Voice isolation samples |
//!
//! Models are not included: the server downloads them again. The environment
//! is in the manifest for reference only: a restore cannot set it (it belongs
//! to whatever starts the server), and reports the names that differ instead.
//!
//! The archive holds the server's secrets (its API key, admin token, TLS key),
//! so it is only handed out behind the admin token, which already controls
//! the server.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

/// Version of the archive layout.
pub const FORMAT: u32 = 1;

/// Files kept beside server.toml that belong to the server. Anything else in
/// that folder (the desktop app's own config, when the app runs the server)
/// is left alone.
const CONFIG_FILES: [&str; 4] = ["keys.json", "server-cert.pem", "server-key.pem", "voxagent-device-key.json"];

/// Largest backup accepted for restore, unpacked: voices are small clips.
pub const MAX_RESTORE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Where this server keeps what a backup holds.
#[derive(Debug, Clone)]
pub struct Files {
    /// server.toml (or the file named by `--config`).
    pub config_file: PathBuf,
    /// Folder of `config_file`: keys, certificate, device key.
    pub config_dir: PathBuf,
    /// Uploaded voices, one folder per client.
    pub voices: PathBuf,
    /// Voice isolation samples, one file per client.
    pub samples: PathBuf,
}

impl Files {
    /// The places the running server uses.
    pub fn for_config(config_file: &Path) -> Self {
        Self {
            config_file: config_file.to_path_buf(),
            config_dir: config_file.parent().map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")),
            voices: crate::voices::VoiceStore::default_root(),
            samples: dirs::data_local_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("voxctrl")
                .join("client-voice-samples"),
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub server_version: String,
    /// RFC 3339, UTC.
    pub created_at: String,
    /// `VOXCTRL_SERVER_*` variables set when the backup was taken.
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
}

/// What a backup or restore covered.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Summary {
    /// Config files (server.toml and the files beside it).
    pub config_files: usize,
    /// Clients with uploaded voices.
    pub voice_clients: usize,
    /// Voice files, uploaded voices and isolation samples together.
    pub voice_files: usize,
    pub bytes: u64,
}

/// What a restore did.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Restored {
    #[serde(flatten)]
    pub summary: Summary,
    /// The backup's server.toml differs from the running one: the server
    /// must start again to use it.
    pub restart_needed: bool,
    /// `VOXCTRL_SERVER_*` variables that differ between the backup and now
    /// (names only). A restore cannot change them.
    pub env_differs: Vec<String>,
    /// The restored keys.json, for the running key store to load.
    #[serde(skip)]
    pub keys_json: Option<String>,
    pub server_version: String,
    pub created_at: String,
}

/// The server's `VOXCTRL_SERVER_*` environment.
pub fn server_env() -> std::collections::BTreeMap<String, String> {
    std::env::vars().filter(|(k, _)| k.starts_with("VOXCTRL_SERVER_")).collect()
}

/// Write a backup of `files` to `out` as a gzipped tar. `keys_json`: the running key
/// store's keys, in place of keys.json on disk (which may be a few seconds behind).
pub fn write(
    files: &Files,
    keys_json: Option<String>,
    env: std::collections::BTreeMap<String, String>,
    out: impl Write,
) -> Result<Summary> {
    let gz = flate2::write::GzEncoder::new(out, flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    let mut summary = Summary::default();

    let manifest = Manifest {
        format: FORMAT,
        server_version: env!("CARGO_PKG_VERSION").to_string(),
        created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        env,
    };
    append(&mut tar, "manifest.json", &serde_json::to_vec_pretty(&manifest)?)?;

    if let Some(bytes) = read_if_exists(&files.config_file)? {
        append(&mut tar, "config/server.toml", &bytes)?;
        summary.config_files += 1;
        summary.bytes += bytes.len() as u64;
    }
    for name in CONFIG_FILES {
        let bytes = match (name, &keys_json) {
            ("keys.json", Some(text)) => Some(text.clone().into_bytes()),
            _ => read_if_exists(&files.config_dir.join(name))?,
        };
        if let Some(bytes) = bytes {
            append(&mut tar, &format!("config/{name}"), &bytes)?;
            summary.config_files += 1;
            summary.bytes += bytes.len() as u64;
        }
    }

    for client in sorted_entries(&files.voices)? {
        let dir = files.voices.join(&client);
        if !dir.is_dir() || !crate::voices::valid_client_id(&client) {
            continue;
        }
        let mut any = false;
        for name in sorted_entries(&dir)? {
            let path = dir.join(&name);
            if !path.is_file() || !safe_name(&name) {
                continue;
            }
            let bytes = std::fs::read(&path).with_context(|| format!("Could not read {}", path.display()))?;
            append(&mut tar, &format!("data/client-voices/{client}/{name}"), &bytes)?;
            summary.voice_files += 1;
            summary.bytes += bytes.len() as u64;
            any = true;
        }
        // The shared agent voice file sits at the top; it is not a client.
        summary.voice_clients += usize::from(any);
    }
    for name in sorted_entries(&files.voices)? {
        let path = files.voices.join(&name);
        if path.is_file() && safe_name(&name) {
            let bytes = std::fs::read(&path).with_context(|| format!("Could not read {}", path.display()))?;
            append(&mut tar, &format!("data/client-voices/{name}"), &bytes)?;
            summary.voice_files += 1;
            summary.bytes += bytes.len() as u64;
        }
    }
    for name in sorted_entries(&files.samples)? {
        let path = files.samples.join(&name);
        if path.is_file() && safe_name(&name) {
            let bytes = std::fs::read(&path).with_context(|| format!("Could not read {}", path.display()))?;
            append(&mut tar, &format!("data/client-voice-samples/{name}"), &bytes)?;
            summary.voice_files += 1;
            summary.bytes += bytes.len() as u64;
        }
    }

    tar.into_inner()?.finish()?.flush()?;
    Ok(summary)
}

/// One entry of a backup, checked.
enum Entry {
    Manifest(Manifest),
    ServerToml(Vec<u8>),
    Config(&'static str, Vec<u8>),
    /// Path under the voices root (`client/file` or a top-level file).
    Voice(PathBuf, Vec<u8>),
    Sample(String, Vec<u8>),
}

/// Restore the backup in `archive` into `files`. Everything is read and
/// checked first; nothing on disk changes unless the whole archive is good.
/// Uploaded voices and samples are replaced as a whole, so the server ends up
/// with exactly what the backup has.
pub fn restore(files: &Files, archive: impl Read) -> Result<Restored> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    let mut entries = Vec::new();
    let mut total = 0u64;
    for entry in tar.entries().context("This is not a VoxCtrl server backup (not a .tar.gz)")? {
        let mut entry = entry.context("The backup is damaged")?;
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        if !kind.is_file() {
            bail!("The backup holds something that is not a file; refusing it");
        }
        let path = entry.path().context("The backup holds a bad file name")?.to_string_lossy().to_string();
        total = total.saturating_add(entry.size());
        if total > MAX_RESTORE_BYTES {
            bail!("The backup is larger than {} GB unpacked; refusing it", MAX_RESTORE_BYTES >> 30);
        }
        let mut bytes = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
        entry.read_to_end(&mut bytes).context("The backup is damaged")?;
        entries.push(classify(&path, bytes)?);
    }

    let mut manifest = None;
    let mut restored = Restored::default();
    for e in &entries {
        if let Entry::Manifest(m) = e {
            manifest = Some(m.clone());
        }
    }
    let manifest = manifest.context("The backup has no manifest.json; it is not a VoxCtrl server backup")?;
    if manifest.format != FORMAT {
        bail!("This backup is format {}; this server reads format {FORMAT}", manifest.format);
    }

    // Voices and samples go to fresh folders first, then replace the old ones.
    let new_voices = sibling(&files.voices, "restoring")?;
    let new_samples = sibling(&files.samples, "restoring")?;
    let result = (|| -> Result<()> {
        for e in &entries {
            match e {
                Entry::Voice(rel, bytes) => {
                    let path = new_voices.join(rel);
                    if let Some(dir) = path.parent() {
                        std::fs::create_dir_all(dir)?;
                    }
                    std::fs::write(&path, bytes).with_context(|| format!("Could not write {}", path.display()))?;
                    restored.summary.voice_files += 1;
                    restored.summary.bytes += bytes.len() as u64;
                }
                Entry::Sample(name, bytes) => {
                    std::fs::create_dir_all(&new_samples)?;
                    std::fs::write(new_samples.join(name), bytes)?;
                    restored.summary.voice_files += 1;
                    restored.summary.bytes += bytes.len() as u64;
                }
                _ => {}
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&new_voices);
        let _ = std::fs::remove_dir_all(&new_samples);
        return Err(e);
    }
    restored.summary.voice_clients =
        sorted_entries(&new_voices)?.iter().filter(|n| new_voices.join(n).is_dir()).count();

    std::fs::create_dir_all(&files.config_dir)
        .with_context(|| format!("Could not create {}", files.config_dir.display()))?;
    for e in &entries {
        match e {
            Entry::ServerToml(bytes) => {
                let now = read_if_exists(&files.config_file)?;
                restored.restart_needed = now.as_deref() != Some(bytes.as_slice());
                write_private(&files.config_file, bytes)?;
                restored.summary.config_files += 1;
                restored.summary.bytes += bytes.len() as u64;
            }
            Entry::Config(name, bytes) => {
                if *name == "keys.json" {
                    // The running key store writes keys.json; it loads this
                    // copy itself (`KeyStore::replace`), so the two can't race.
                    let text = String::from_utf8(bytes.clone()).context("keys.json in the backup is not text")?;
                    restored.keys_json = Some(text);
                } else {
                    let now = read_if_exists(&files.config_dir.join(name))?;
                    restored.restart_needed |= now.as_deref() != Some(bytes.as_slice());
                    write_private(&files.config_dir.join(name), bytes)?;
                }
                restored.summary.config_files += 1;
                restored.summary.bytes += bytes.len() as u64;
            }
            _ => {}
        }
    }

    swap_in(&new_voices, &files.voices)?;
    swap_in(&new_samples, &files.samples)?;

    let now_env = server_env();
    let mut differs: Vec<String> = manifest
        .env
        .iter()
        .filter(|(k, v)| now_env.get(*k) != Some(*v))
        .map(|(k, _)| k.clone())
        .chain(now_env.keys().filter(|k| !manifest.env.contains_key(*k)).cloned())
        .collect();
    differs.sort();
    differs.dedup();
    restored.env_differs = differs;
    restored.server_version = manifest.server_version;
    restored.created_at = manifest.created_at;
    Ok(restored)
}

fn classify(path: &str, bytes: Vec<u8>) -> Result<Entry> {
    let bad = || anyhow::anyhow!("The backup holds an unexpected file ({path}); refusing it");
    if path == "manifest.json" {
        return Ok(Entry::Manifest(
            serde_json::from_slice(&bytes).context("manifest.json in the backup is not valid")?,
        ));
    }
    if path == "config/server.toml" {
        return Ok(Entry::ServerToml(bytes));
    }
    if let Some(name) = path.strip_prefix("config/") {
        let name = CONFIG_FILES.iter().find(|n| **n == name).ok_or_else(bad)?;
        return Ok(Entry::Config(name, bytes));
    }
    if let Some(rest) = path.strip_prefix("data/client-voices/") {
        let parts: Vec<&str> = rest.split('/').collect();
        return match parts.as_slice() {
            [file] if safe_name(file) => Ok(Entry::Voice(PathBuf::from(file), bytes)),
            [client, file] if crate::voices::valid_client_id(client) && safe_name(file) => {
                Ok(Entry::Voice(Path::new(client).join(file), bytes))
            }
            _ => Err(bad()),
        };
    }
    if let Some(name) = path.strip_prefix("data/client-voice-samples/") {
        if safe_name(name) && !name.contains('/') {
            return Ok(Entry::Sample(name.to_string(), bytes));
        }
    }
    Err(bad())
}

/// A plain file name: no separators, not hidden, not `..`.
fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ' | '.'))
}

fn append<W: Write>(tar: &mut tar::Builder<W>, path: &str, bytes: &[u8]) -> Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_size(bytes.len() as u64);
    header.set_mode(0o600);
    header.set_mtime(chrono::Utc::now().timestamp().max(0) as u64);
    header.set_cksum();
    tar.append_data(&mut header, path, bytes).with_context(|| format!("Could not add {path} to the backup"))
}

fn read_if_exists(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("Could not read {}", path.display())),
    }
}

fn sorted_entries(dir: &Path) -> Result<Vec<String>> {
    let read = match std::fs::read_dir(dir) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("Could not read {}", dir.display())),
    };
    let mut names: Vec<String> =
        read.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
    names.sort();
    Ok(names)
}

/// `<dir>.<suffix>`, removed first if a failed run left it behind.
fn sibling(dir: &Path, suffix: &str) -> Result<PathBuf> {
    let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "data".into());
    let path = dir.with_file_name(format!("{name}.{suffix}"));
    if path.exists() {
        std::fs::remove_dir_all(&path).with_context(|| format!("Could not remove {}", path.display()))?;
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("Could not create {}", parent.display()))?;
    }
    Ok(path)
}

/// Replace `target` with `fresh` (which may not exist: then `target` is
/// emptied away).
fn swap_in(fresh: &Path, target: &Path) -> Result<()> {
    let old = sibling(target, "before-restore")?;
    if target.exists() {
        std::fs::rename(target, &old).with_context(|| format!("Could not move {} aside", target.display()))?;
    }
    if fresh.exists() {
        std::fs::rename(fresh, target).with_context(|| format!("Could not put {} in place", target.display()))?;
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("restoring");
    let text = std::str::from_utf8(bytes);
    match text {
        Ok(t) => crate::config::write_private(&tmp, t),
        Err(_) => std::fs::write(&tmp, bytes),
    }
    .with_context(|| format!("Could not write {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("Could not replace {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIENT: &str = "0123456789abcdef0123";

    fn files(root: &Path) -> Files {
        Files {
            config_file: root.join("config").join("server.toml"),
            config_dir: root.join("config"),
            voices: root.join("data").join("client-voices"),
            samples: root.join("data").join("client-voice-samples"),
        }
    }

    fn populate(f: &Files) {
        std::fs::create_dir_all(&f.config_dir).unwrap();
        std::fs::write(&f.config_file, "api_key = \"abc\"\n").unwrap();
        std::fs::write(f.config_dir.join("keys.json"), "{\"keys\": []}").unwrap();
        std::fs::write(f.config_dir.join("server-key.pem"), "KEY").unwrap();
        std::fs::write(f.config_dir.join("config.toml"), "desktop app, not ours").unwrap();
        std::fs::create_dir_all(f.voices.join(CLIENT)).unwrap();
        std::fs::write(f.voices.join(CLIENT).join("Rick.wav"), b"RIFFdata").unwrap();
        std::fs::write(f.voices.join(CLIENT).join("Rick.txt"), "hello").unwrap();
        std::fs::write(f.voices.join("agent-voice.json"), "{}").unwrap();
        std::fs::create_dir_all(&f.samples).unwrap();
        std::fs::write(f.samples.join(format!("{CLIENT}.wav")), b"RIFFme").unwrap();
    }

    #[test]
    fn a_backup_restores_into_an_empty_server() {
        let a = tempfile::tempdir().unwrap();
        let fa = files(a.path());
        populate(&fa);
        let mut out = Vec::new();
        let env = [("VOXCTRL_SERVER_TTS".to_string(), "true".to_string())].into_iter().collect();
        let summary = write(&fa, None, env, &mut out).unwrap();
        assert_eq!(summary.config_files, 3, "server.toml, keys.json, server-key.pem; not the app's config");
        assert_eq!(summary.voice_clients, 1);
        assert_eq!(summary.voice_files, 4);

        let b = tempfile::tempdir().unwrap();
        let fb = files(b.path());
        let restored = restore(&fb, out.as_slice()).unwrap();
        assert!(restored.restart_needed);
        assert_eq!(restored.keys_json.as_deref(), Some("{\"keys\": []}"));
        assert_eq!(std::fs::read_to_string(&fb.config_file).unwrap(), "api_key = \"abc\"\n");
        assert_eq!(std::fs::read(fb.voices.join(CLIENT).join("Rick.wav")).unwrap(), b"RIFFdata");
        assert!(fb.voices.join("agent-voice.json").is_file());
        assert_eq!(std::fs::read(fb.samples.join(format!("{CLIENT}.wav"))).unwrap(), b"RIFFme");
        assert!(!fb.config_dir.join("config.toml").exists());
        assert!(
            restored.env_differs.contains(&"VOXCTRL_SERVER_TTS".to_string())
                || std::env::var("VOXCTRL_SERVER_TTS").as_deref() == Ok("true")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&fb.config_file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_restore_replaces_voices_and_leaves_nothing_extra() {
        let a = tempfile::tempdir().unwrap();
        let fa = files(a.path());
        populate(&fa);
        let mut out = Vec::new();
        write(&fa, None, Default::default(), &mut out).unwrap();

        // Later: a voice added, then the backup is restored.
        let other = "fedcba9876543210fedc";
        std::fs::create_dir_all(fa.voices.join(other)).unwrap();
        std::fs::write(fa.voices.join(other).join("New.wav"), b"RIFF").unwrap();
        let restored = restore(&fa, out.as_slice()).unwrap();
        assert!(!restored.restart_needed, "server.toml and the certificate are unchanged");
        assert!(!fa.voices.join(other).exists());
        assert!(fa.voices.join(CLIENT).join("Rick.wav").is_file());
        assert!(!a.path().join("data").join("client-voices.before-restore").exists());
        assert!(!a.path().join("data").join("client-voices.restoring").exists());
    }

    fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let gz = flate2::write::GzEncoder::new(&mut out, flate2::Compression::default());
            let mut tar = tar::Builder::new(gz);
            for (path, bytes) in entries {
                let mut header = tar::Header::new_gnu();
                header.set_size(bytes.len() as u64);
                header.set_mode(0o600);
                header.set_cksum();
                // `append_data` refuses `..`; write the name raw, as an attacker could.
                header.as_gnu_mut().unwrap().name[..path.len()].copy_from_slice(path.as_bytes());
                header.set_cksum();
                tar.append(&header, *bytes).unwrap();
            }
            tar.into_inner().unwrap().finish().unwrap();
        }
        out
    }

    #[test]
    fn unexpected_or_escaping_paths_are_refused_and_nothing_changes() {
        let manifest = br#"{"format":1,"server_version":"1.0.0","created_at":"2026-12-12T00:00:00Z"}"#;
        for bad in [
            "../evil",
            "config/../../evil",
            "config/config.toml",
            "data/client-voices/xyz/a.wav",
            "data/client-voices/0123456789abcdef0123/../x",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let f = files(dir.path());
            populate(&f);
            let err = restore(&f, archive(&[("manifest.json", manifest), (bad, b"x")]).as_slice()).unwrap_err();
            assert!(format!("{err:#}").contains("refusing"), "{bad}: {err:#}");
            assert!(f.voices.join(CLIENT).join("Rick.wav").is_file(), "{bad}: untouched");
            assert_eq!(std::fs::read_to_string(&f.config_file).unwrap(), "api_key = \"abc\"\n");
        }
    }

    #[test]
    fn a_file_that_is_not_a_backup_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let f = files(dir.path());
        assert!(restore(&f, b"not a backup".as_slice()).is_err());
        let no_manifest = archive(&[("config/server.toml", b"x")]);
        assert!(format!("{:#}", restore(&f, no_manifest.as_slice()).unwrap_err()).contains("manifest"));
        let future = archive(&[("manifest.json", br#"{"format":9,"server_version":"9","created_at":"x"}"#)]);
        assert!(format!("{:#}", restore(&f, future.as_slice()).unwrap_err()).contains("format 9"));
        assert!(!f.config_file.exists());
    }
}
