//! Sealed sessions with the hosted VoxCtrl agent (`kind = "voxagent"`), on the
//! `voxagent-client` crate: the service proves what it runs (an attestation
//! quote), this device releases the account's data key to it over HPKE, and
//! every `/v1/*` request and event then travels end-to-end encrypted inside
//! `/v2/sealed`.
//!
//! The data key (DEK) never touches disk here. This device keeps only its own
//! device key, a 32-byte seed in a file only its user can read; the DEK is
//! stored on the service wrapped to that key (`/v1/keys`) and unwrapped here at
//! the start of each session. The first device of an account makes the DEK.
//!
//! One person, one account: nothing here serves anyone else.

use std::path::Path;
use std::time::Duration;

use futures_util::stream::BoxStream;
use futures_util::StreamExt;
use serde_json::{json, Value};
use voxagent_client::voxagent_crypto::{self as crypto, devices, wrap};
use voxagent_client::{approvals::Approvals, tdx::TdxPolicy, Config, Error, QuotePolicy, SealedClient};

/// The file, in the agent's key folder, that holds this device's key.
pub const DEVICE_KEY_FILE: &str = "voxagent-device-key.json";

/// The file beside it that keeps the newest signed list of approved builds.
const APPROVALS_FILE: &str = "voxagent-approvals.txt";

/// What a sealed call may take, end to end.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// How long a new device's request to be approved lasts on the service.
const APPROVAL_MINUTES: u32 = 15;

/// What the account's encrypted data keys look like from this device.
#[derive(Debug, Clone, Default, serde::Serialize, PartialEq, Eq)]
pub struct DeviceKeys {
    /// Whether a recovery copy of the data key is stored.
    pub has_recovery: bool,
    /// How many devices hold a copy (this one included).
    pub devices: usize,
    /// How many new devices are waiting to be approved.
    pub waiting: usize,
}

/// This device's key for the account's data key: an X-Wing key pair derived
/// from a seed kept in [`DEVICE_KEY_FILE`].
pub(crate) struct DeviceKey {
    /// `device:<id>`, the holder name the wrapped DEK is stored under.
    holder: String,
    sk: wrap::PrivateKey,
    pk: wrap::PublicKey,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct DeviceKeyFile {
    device_id: String,
    seed: String,
}

impl DeviceKey {
    /// Load this device's key from `dir`, making one on first use.
    pub(crate) fn load_or_create(dir: &Path) -> Result<Self, String> {
        let path = dir.join(DEVICE_KEY_FILE);
        let file = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<DeviceKeyFile>(&bytes)
                .map_err(|_| format!("The device key in {} is damaged.", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => create(dir, &path)?,
            Err(e) => return Err(format!("The device key in {} could not be read: {e}", path.display())),
        };
        let seed = zeroize::Zeroizing::new(
            from_hex(&file.seed)
                .filter(|s| s.len() == 32)
                .ok_or_else(|| format!("The device key in {} is damaged.", path.display()))?,
        );
        if !valid_device_id(&file.device_id) {
            return Err(format!("The device key in {} is damaged.", path.display()));
        }
        let (sk, pk) = wrap::derive_keypair(&seed);
        Ok(Self { holder: format!("device:{}", file.device_id), sk, pk })
    }

    /// The code this device shows so another device can approve it.
    pub(crate) fn pairing_code(&self) -> String {
        devices::pairing_code(&wrap::public_key_bytes(&self.pk))
    }
}

fn valid_device_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn create(dir: &Path, path: &Path) -> Result<DeviceKeyFile, String> {
    let mut seed = zeroize::Zeroizing::new([0u8; 32]);
    let mut id = [0u8; 8];
    crypto::random_bytes(&mut *seed).and_then(|_| crypto::random_bytes(&mut id)).map_err(|e| e.to_string())?;
    let file = DeviceKeyFile { device_id: to_hex(&id), seed: to_hex(&*seed) };
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let body = zeroize::Zeroizing::new(serde_json::to_vec(&file).map_err(|e| e.to_string())?);
    write_private(path, &body).map_err(|e| format!("Could not save the device key to {}: {e}", path.display()))?;
    Ok(file)
}

/// Write a file only its owner can read, never replacing one already there.
fn write_private(path: &Path, body: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut f = options.open(path)?;
    f.write_all(body)?;
    f.sync_all()
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok()).collect()
}

/// An open sealed session.
pub(crate) struct SealedLink {
    client: SealedClient,
    user: uuid::Uuid,
    /// The data keys this session holds, to wrap to a new device or a recovery code.
    keys: Vec<(u16, crypto::Dek)>,
    name: String,
}

/// How the service's attestation is checked: a production server's Intel TDX
/// quote against Intel's root and the approved images (built in, or on the
/// signed public list, kept in `dir`), or (developer servers only, when the
/// person turned it on) a test quote that proves nothing.
fn policy(allow_test_attestation: bool, dir: &Path) -> QuotePolicy {
    if allow_test_attestation {
        QuotePolicy::DevelopmentTestQuote { measurement: None }
    } else {
        QuotePolicy::Tdx(TdxPolicy {
            approvals: Some(Approvals::published(dir.join(APPROVALS_FILE))),
            ..TdxPolicy::default()
        })
    }
}

fn config(base: &str, token: &str, policy: &QuotePolicy, keys: Vec<(u16, crypto::Dek)>) -> Config {
    Config { base_url: base.to_string(), access_token: token.to_string(), keys, quote_policy: policy.clone() }
}

/// A session without the data key, to read and store wrapped keys; and the account it is for.
async fn probe(
    base: &str,
    token: &str,
    policy: &QuotePolicy,
    name: &str,
) -> Result<(SealedClient, uuid::Uuid), String> {
    let probe = SealedClient::connect(config(base, token, policy, Vec::new())).await.map_err(|e| said(&e, name))?;
    let user = uuid::Uuid::parse_str(&probe.user_id())
        .map_err(|_| format!("{name} named the account in a form this VoxCtrl cannot read."))?;
    Ok((probe, user))
}

/// `GET` a `/v1` list as JSON.
async fn get_json(client: &SealedClient, path: &str, what: &str, name: &str) -> Result<Value, String> {
    let answer = client.request("GET", path, &[], "").await.map_err(|e| said(&e, name))?;
    if answer.status != 200 {
        return Err(format!("{name} would not list {what} (HTTP {}).", answer.status));
    }
    Ok(serde_json::from_str(&answer.body).unwrap_or(Value::Null))
}

/// Store one wrapped data key.
async fn put_wrapped(
    client: &SealedClient,
    holder: &str,
    version: u16,
    wrapped: &[u8],
    name: &str,
) -> Result<(), String> {
    let body = json!({ "alg": wrap::ALG, "wrapped": b64_encode(wrapped) }).to_string();
    let path = format!("/v1/keys/{holder}/{version}");
    let stored = client
        .request("PUT", &path, &[("content-type", "application/json")], &body)
        .await
        .map_err(|e| said(&e, name))?;
    if !(200..300).contains(&stored.status) {
        return Err(format!("{name} would not store the key (HTTP {}).", stored.status));
    }
    Ok(())
}

fn entries(listed: &Value) -> Vec<Value> {
    listed.get("data").and_then(Value::as_array).cloned().unwrap_or_default()
}

fn holder_of(entry: &Value) -> &str {
    entry.get("holder").and_then(Value::as_str).unwrap_or("")
}

fn version_and_wrapped(entry: &Value) -> Option<(u16, Vec<u8>)> {
    let version = entry.get("key_version").and_then(Value::as_u64).and_then(|v| u16::try_from(v).ok())?;
    let wrapped = entry.get("wrapped").and_then(Value::as_str).and_then(b64_decode)?;
    Some((version, wrapped))
}

/// The code this computer shows to be approved by another device.
pub(crate) fn this_device_code(key_dir: Option<&Path>, name: &str) -> Result<String, String> {
    let dir = key_dir.ok_or_else(|| format!("{name} needs a folder for this device's key, and none is set."))?;
    Ok(DeviceKey::load_or_create(dir)?.pairing_code())
}

/// Give this computer the account's data key with the recovery code: unwrap the
/// recovery copy and keep it wrapped to this device's key.
pub(crate) async fn use_recovery_code(
    base: &str,
    token: &str,
    key_dir: Option<&Path>,
    allow_test_attestation: bool,
    name: &str,
    typed: &str,
) -> Result<(), String> {
    let (rsk, _) = devices::recovery_keypair(typed)
        .map_err(|_| "That is not a recovery code: it has 26 letters and digits.".to_string())?;
    let dir = key_dir.ok_or_else(|| format!("{name} needs a folder for this device's key, and none is set."))?;
    let device = DeviceKey::load_or_create(dir)?;
    let (client, user) = probe(base, token, &policy(allow_test_attestation, dir), name).await?;
    let listed = get_json(&client, "/v1/keys", "your account's keys", name).await?;
    let copies: Vec<(u16, Vec<u8>)> = entries(&listed)
        .iter()
        .filter(|e| holder_of(e) == devices::RECOVERY_HOLDER)
        .filter_map(version_and_wrapped)
        .collect();
    if copies.is_empty() {
        return Err(format!("Your {name} account has no recovery code yet."));
    }
    for (version, wrapped) in copies {
        let dek = wrap::unwrap(&rsk, user, version, devices::RECOVERY_HOLDER, &wrapped)
            .map_err(|_| "That recovery code does not open your data key. Check it and try again.".to_string())?;
        let mine = wrap::wrap(&device.pk, user, version, &device.holder, &dek).map_err(|e| e.to_string())?;
        put_wrapped(&client, &device.holder, version, &mine, name).await?;
    }
    Ok(())
}

impl SealedLink {
    /// Check the service, find or make the account's data key, and open a
    /// session that holds it. The error is in words for the person.
    pub(crate) async fn open(
        base: &str,
        token: &str,
        key_dir: Option<&Path>,
        allow_test_attestation: bool,
        name: &str,
    ) -> Result<Self, String> {
        let dir = key_dir.ok_or_else(|| format!("{name} needs a folder for this device's key, and none is set."))?;
        let device = DeviceKey::load_or_create(dir)?;
        let policy = policy(allow_test_attestation, dir);
        // A first session without the data key, to fetch it.
        let (probe, user) = probe(base, token, &policy, name).await?;
        let listed = get_json(&probe, "/v1/keys", "your account's keys", name).await?;
        let keys = account_keys(&probe, &listed, &device, user, name).await?;
        drop(probe);
        let client =
            SealedClient::connect(config(base, token, &policy, keys.clone())).await.map_err(|e| said(&e, name))?;
        Ok(Self { client, user, keys, name: name.to_string() })
    }

    /// The account's keys and waiting devices, as this device sees them.
    pub(crate) async fn device_keys(&self) -> Result<DeviceKeys, String> {
        let name = &self.name;
        let listed = get_json(&self.client, "/v1/keys", "your account's keys", name).await?;
        let entries = entries(&listed);
        let mut holders: Vec<&str> = entries.iter().map(holder_of).filter(|h| h.starts_with("device:")).collect();
        holders.sort_unstable();
        holders.dedup();
        let pending = get_json(&self.client, "/v1/devices/pending", "devices waiting for approval", name).await?;
        Ok(DeviceKeys {
            has_recovery: entries.iter().any(|e| holder_of(e) == devices::RECOVERY_HOLDER),
            devices: holders.len(),
            waiting: self::entries(&pending).len(),
        })
    }

    /// Make a new recovery code and keep the data key wrapped to it, replacing
    /// any earlier code. Shown to the person once.
    pub(crate) async fn new_recovery_code(&self) -> Result<String, String> {
        let code = zeroize::Zeroizing::new(devices::new_recovery_code().map_err(|e| e.to_string())?);
        let (_, rpk) = devices::recovery_keypair(&code).map_err(|e| e.to_string())?;
        for (version, dek) in &self.keys {
            let wrapped =
                wrap::wrap(&rpk, self.user, *version, devices::RECOVERY_HOLDER, dek).map_err(|e| e.to_string())?;
            put_wrapped(&self.client, devices::RECOVERY_HOLDER, *version, &wrapped, &self.name).await?;
        }
        Ok(code.to_string())
    }

    /// Approve the new device that shows `typed`: wrap the data key to the
    /// public key whose pairing code matches. A key the service swapped in
    /// would show a different code, so it is never given the data key.
    pub(crate) async fn approve_device(&self, typed: &str) -> Result<(), String> {
        let name = &self.name;
        let pending = get_json(&self.client, "/v1/devices/pending", "devices waiting for approval", name).await?;
        let matching: Vec<(String, Vec<u8>)> = entries(&pending)
            .iter()
            .filter_map(|e| {
                let holder = holder_of(e).to_string();
                let pk = e.get("public_key").and_then(Value::as_str).and_then(b64_decode)?;
                (holder.starts_with("device:") && devices::pairing_code_matches(typed, &pk)).then_some((holder, pk))
            })
            .collect();
        let [(holder, pk)] = matching.as_slice() else {
            return Err(format!(
                "No device waiting for approval shows that code. Check the code on the new device; it asks again \
                 when {name} is opened there, and each request lasts {APPROVAL_MINUTES} minutes."
            ));
        };
        let pk = wrap::public_key(pk).map_err(|_| "The new device sent a damaged key.".to_string())?;
        for (version, dek) in &self.keys {
            let wrapped = wrap::wrap(&pk, self.user, *version, holder, dek).map_err(|e| e.to_string())?;
            put_wrapped(&self.client, holder, *version, &wrapped, name).await?;
        }
        Ok(())
    }

    /// One `/v1/*` request: its status and JSON body (`Null` when there is none).
    pub(crate) async fn request(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&Value>,
        timeout: Duration,
    ) -> Result<(u16, Value), String> {
        let body = body.map(Value::to_string).unwrap_or_default();
        let mut all: Vec<(&str, &str)> = headers.to_vec();
        if !body.is_empty() {
            all.push(("content-type", "application/json"));
        }
        let answer = tokio::time::timeout(timeout.max(CALL_TIMEOUT), self.client.request(method, path, &all, &body))
            .await
            .map_err(|_| "no answer in time".to_string())?;
        match answer {
            Ok(inner) => Ok((inner.status, serde_json::from_str(&inner.body).unwrap_or(Value::Null))),
            // A refusal of the inner request reads like a plain one.
            Err(Error::Server { status, kind, message }) => {
                Ok((status, json!({ "error": { "type": kind, "message": message } })))
            }
            Err(e) => Err(transport(&e)),
        }
    }

    /// A run's events, each the JSON of one event's `data`.
    pub(crate) async fn events(&self, run_id: &str) -> Result<BoxStream<'static, Value>, String> {
        let stream = self.client.events(run_id, None).await.map_err(|e| transport(&e))?;
        Ok(stream
            .take_while(|event| std::future::ready(event.is_ok()))
            .filter_map(|event| std::future::ready(event.ok().and_then(|e| serde_json::from_str(&e.data).ok())))
            .boxed())
    }
}

/// The account's data keys this device can unwrap, making the first one when
/// the account has none.
async fn account_keys(
    probe: &SealedClient,
    listed: &Value,
    device: &DeviceKey,
    user: uuid::Uuid,
    name: &str,
) -> Result<Vec<(u16, crypto::Dek)>, String> {
    let entries = listed.get("data").and_then(Value::as_array).cloned().unwrap_or_default();
    let current = listed.get("current_key_version").and_then(Value::as_u64).and_then(|v| u16::try_from(v).ok());
    let mut keys = Vec::new();
    for entry in entries.iter().filter(|e| e.get("holder").and_then(Value::as_str) == Some(device.holder.as_str())) {
        let version = entry.get("key_version").and_then(Value::as_u64).and_then(|v| u16::try_from(v).ok());
        let wrapped = entry.get("wrapped").and_then(Value::as_str).and_then(b64_decode);
        let (Some(version), Some(wrapped)) = (version, wrapped) else { continue };
        let dek = wrap::unwrap(&device.sk, user, version, &device.holder, &wrapped).map_err(|_| {
            format!("This computer's copy of your {name} data key does not open. Was the key file replaced?")
        })?;
        keys.push((version, dek));
    }
    if entries.is_empty() {
        // The account's first device: make the data key and keep it wrapped to this device.
        let dek = crypto::new_dek().map_err(|e| e.to_string())?;
        let wrapped = wrap::wrap(&device.pk, user, 1, &device.holder, &dek).map_err(|e| e.to_string())?;
        put_wrapped(probe, &device.holder, 1, &wrapped, name).await?;
        return Ok(vec![(1, dek)]);
    }
    let has_current = current.is_none_or(|c| keys.iter().any(|(v, _)| *v == c));
    if keys.is_empty() || !has_current {
        // Ask to be approved: only this device's public key goes to the service.
        let body = json!({ "public_key": b64_encode(&wrap::public_key_bytes(&device.pk)) }).to_string();
        let path = format!("/v1/devices/pending/{}", device.holder);
        let asked = probe.request("PUT", &path, &[("content-type", "application/json")], &body).await;
        let asked = matches!(asked, Ok(ref a) if (200..300).contains(&a.status));
        let code = device.pairing_code();
        return Err(if asked {
            format!(
                "This computer needs your approval before it can open your {name} data. On a computer or phone \
                 that already uses {name}, open Devices (Settings → Account on a computer, Vox AI Agent on a \
                 phone) and approve a new device with this code: {code}. No other device? Enter your recovery \
                 code under Settings → Account → Devices on this computer."
            )
        } else {
            format!(
                "Your {name} account's data key is held by another device, and this computer has not been given a \
                 copy. Enter your recovery code under Settings → Account, or approve this computer from a device \
                 that has the key (code {code})."
            )
        });
    }
    Ok(keys)
}

fn b64_encode(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn b64_decode(text: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(text.trim()).ok()
}

/// A failure, in words for the person.
fn said(e: &Error, name: &str) -> String {
    match e {
        Error::Server { status: 401 | 403, message, .. } if !message.is_empty() => {
            format!("{name} did not accept the key: {message}")
        }
        Error::Server { status: 401 | 403, .. } => format!("{name} did not accept the key."),
        Error::Server { message, .. } if !message.is_empty() => format!("{name}: {message}"),
        Error::Attestation(why) => {
            format!("{name} could not prove what it runs (hardware attestation), so nothing was sent ({why}).")
        }
        other => format!("{name} could not be reached securely ({}).", transport(other)),
    }
}

fn transport(e: &Error) -> String {
    match e {
        Error::Http(what) => what.clone(),
        Error::Server { status, message, .. } if message.is_empty() => format!("HTTP {status}"),
        Error::Server { message, .. } => message.clone(),
        Error::Attestation(why) => format!("attestation failed: {why}"),
        Error::Crypto => "the encrypted channel broke".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_device_key_is_made_once_kept_private_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let first = DeviceKey::load_or_create(dir.path()).unwrap();
        let again = DeviceKey::load_or_create(dir.path()).unwrap();
        assert_eq!(first.holder, again.holder);
        assert_eq!(wrap::public_key_bytes(&first.pk), wrap::public_key_bytes(&again.pk));
        assert!(first.holder.starts_with("device:") && valid_device_id(&first.holder["device:".len()..]));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(DEVICE_KEY_FILE)).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "only the owner may read the device key");
        }
        std::fs::write(dir.path().join(DEVICE_KEY_FILE), b"{}").unwrap();
        assert!(DeviceKey::load_or_create(dir.path()).err().unwrap().contains("damaged"));
    }

    #[test]
    fn hex_round_trips_and_rejects_junk() {
        assert_eq!(from_hex(&to_hex(&[0, 1, 0xab, 0xff])), Some(vec![0, 1, 0xab, 0xff]));
        assert_eq!(from_hex("abc"), None);
        assert_eq!(from_hex("zz"), None);
    }
}
