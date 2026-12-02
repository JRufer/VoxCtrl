//! Which VoxLock files to fetch, from where, and how to check them.
//!
//! The files come from one pinned revision of the Hugging Face repository and
//! are checked against pinned SHA-256 hashes, so a changed upload can never
//! reach a server silently: moving to a new revision is a code change.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const REPO: &str = "arbazsiddiqui/voxlock";
/// VoxLock 1.2's model files (`onnx/v2/`).
pub const REVISION: &str = "2413b292bc2c337bfc19a9802aaf3e011e68e9c4";

/// The model's precision. All four isolate equally well within a fraction of
/// a percent of words; they differ in size and CPU time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Precision {
    /// 8-bit LSTMs: 74 MB, the default and the one VoxLock benchmarks live.
    #[default]
    Int8,
    /// LSTMs and matrix multiplies in 8-bit: 71 MB.
    Int8Full,
    /// 16-bit weights: 47 MB, slower on most CPUs.
    Fp16,
    /// Full precision: 94 MB.
    Fp32,
}

/// A file of the model: its name in `onnx/v2/`, size in bytes and SHA-256.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFile {
    pub name: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

const ENROLL: ModelFile = ModelFile {
    name: "enroll.onnx",
    bytes: 21_023_799,
    sha256: "81f305c9b7a32f13d1401f53bb4c6301826a607c9e807e60912f36ef1b9fae29",
};
const ENROLL_FP16: ModelFile = ModelFile {
    name: "enroll_fp16.onnx",
    bytes: 10_893_975,
    sha256: "96515a725cf0466450a41c565887a07e8c0fb0c89f6bbfbc01214433029a2f6c",
};
const CHUNK: ModelFile = ModelFile {
    name: "chunk.onnx",
    bytes: 77_788_950,
    sha256: "11093eda6001794ffa03cd018dc343b12848fc739a2f151e26530e0a66f9659a",
};
const CHUNK_INT8: ModelFile = ModelFile {
    name: "chunk_int8.onnx",
    bytes: 56_560_589,
    sha256: "c50ffdc8d723fd4f91cb08889f3d0143491f95967b705f35c444a0b4afe88172",
};
const CHUNK_INT8_FULL: ModelFile = ModelFile {
    name: "chunk_int8_full.onnx",
    bytes: 53_918_181,
    sha256: "74370a17831ef80bb834d9824f6ba36b3168ebbf472d47c3b23432049c577ad4",
};
const CHUNK_FP16: ModelFile = ModelFile {
    name: "chunk_fp16.onnx",
    bytes: 38_947_947,
    sha256: "c4850d3bff7cacfed360ef4708a448ced1b6bf0eb43aff06e764099c9db02e3b",
};

impl Precision {
    /// The enrollment graph and the chunk graph, in that order.
    pub fn files(self) -> [ModelFile; 2] {
        match self {
            Precision::Int8 => [ENROLL, CHUNK_INT8],
            Precision::Int8Full => [ENROLL, CHUNK_INT8_FULL],
            Precision::Fp16 => [ENROLL_FP16, CHUNK_FP16],
            Precision::Fp32 => [ENROLL, CHUNK],
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Precision::Int8 => "int8",
            Precision::Int8Full => "int8-full",
            Precision::Fp16 => "fp16",
            Precision::Fp32 => "fp32",
        }
    }

    /// The precision `auto` stands for: full precision on a GPU, where the
    /// 8-bit LSTMs have no fast kernels, and 8-bit on the CPU.
    pub fn auto(on_gpu: bool) -> Self {
        if on_gpu {
            Precision::Fp32
        } else {
            Precision::Int8
        }
    }

    /// A setting's precision: `auto` follows [`Precision::auto`].
    pub fn resolve(value: &str, on_gpu: bool) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Some(Self::auto(on_gpu)),
            other => Self::parse(other),
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "int8" => Some(Precision::Int8),
            "int8-full" | "int8_full" => Some(Precision::Int8Full),
            "fp16" => Some(Precision::Fp16),
            "fp32" => Some(Precision::Fp32),
            _ => None,
        }
    }
}

/// `<models>/voxlock/<first 12 characters of the revision>`: a new revision
/// gets a folder of its own instead of mixing with the old files.
pub fn model_dir(models_root: &Path) -> PathBuf {
    models_root.join("voxlock").join(&REVISION[..12])
}

pub fn url(file: &ModelFile) -> String {
    format!("https://huggingface.co/{REPO}/resolve/{REVISION}/onnx/v2/{}", file.name)
}

/// Whether every file of `precision` is in `dir` at its expected size. The
/// hash is checked once, when a file is downloaded.
pub fn is_downloaded(dir: &Path, precision: Precision) -> bool {
    precision.files().iter().all(|f| std::fs::metadata(dir.join(f.name)).map(|m| m.len() == f.bytes).unwrap_or(false))
}

/// Download whichever files of `precision` are missing from `dir`.
pub async fn download(dir: &Path, precision: Precision) -> Result<()> {
    tokio::fs::create_dir_all(dir).await.with_context(|| format!("create {}", dir.display()))?;
    for file in precision.files() {
        let path = dir.join(file.name);
        if std::fs::metadata(&path).map(|m| m.len() == file.bytes).unwrap_or(false) {
            continue;
        }
        tracing::info!("Downloading the voice isolation model: {} ({} MB)", file.name, file.bytes / 1_000_000);
        fetch(&url(&file), &path, &file).await?;
    }
    Ok(())
}

async fn fetch(url: &str, path: &Path, file: &ModelFile) -> Result<()> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;

    let tmp = path.with_extension("part");
    let result = async {
        let response = reqwest::get(url)
            .await
            .with_context(|| format!("request {url}"))?
            .error_for_status()
            .with_context(|| format!("fetch {url}"))?;
        let mut out = tokio::fs::File::create(&tmp).await.with_context(|| format!("create {}", tmp.display()))?;
        let mut hasher = Sha256::new();
        let mut written = 0u64;
        let mut body = response.bytes_stream();
        while let Some(chunk) = body.next().await {
            let chunk = chunk.with_context(|| format!("read {url}"))?;
            hasher.update(&chunk);
            out.write_all(&chunk).await.with_context(|| format!("write {}", tmp.display()))?;
            written += chunk.len() as u64;
        }
        out.flush().await?;
        out.sync_all().await?;
        check(file, written, &hex(&hasher.finalize()))
    }
    .await;
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e);
    }
    tokio::fs::rename(&tmp, path).await.with_context(|| format!("finalize {}", path.display()))
}

fn check(file: &ModelFile, written: u64, sha256: &str) -> Result<()> {
    if written != file.bytes {
        bail!("{} is {written} bytes, expected {}", file.name, file.bytes);
    }
    if sha256 != file.sha256 {
        bail!("{} does not match its pinned SHA-256 (got {sha256})", file.name);
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_precision_names_an_enroll_and_a_chunk_graph() {
        for p in [Precision::Int8, Precision::Int8Full, Precision::Fp16, Precision::Fp32] {
            let [enroll, chunk] = p.files();
            assert!(enroll.name.starts_with("enroll"), "{p:?}");
            assert!(chunk.name.starts_with("chunk"), "{p:?}");
            assert_eq!(Precision::parse(p.name()), Some(p));
            assert_eq!(enroll.sha256.len(), 64);
            assert_eq!(chunk.sha256.len(), 64);
        }
        assert_eq!(Precision::parse(" INT8 "), Some(Precision::Int8));
        assert_eq!(Precision::parse("int4"), None);
        assert_eq!(Precision::resolve("auto", true), Some(Precision::Fp32));
        assert_eq!(Precision::resolve("auto", false), Some(Precision::Int8));
        assert_eq!(Precision::resolve("fp16", true), Some(Precision::Fp16));
    }

    #[test]
    fn urls_are_pinned_to_the_revision() {
        let u = url(&Precision::Int8.files()[1]);
        assert_eq!(
            u,
            format!("https://huggingface.co/arbazsiddiqui/voxlock/resolve/{REVISION}/onnx/v2/chunk_int8.onnx")
        );
    }

    #[test]
    fn a_file_must_match_its_size_and_hash() {
        let f = Precision::Int8.files()[0];
        assert!(check(&f, f.bytes, f.sha256).is_ok());
        assert!(check(&f, f.bytes - 1, f.sha256).unwrap_err().to_string().contains("bytes"));
        assert!(check(&f, f.bytes, &"0".repeat(64)).unwrap_err().to_string().contains("SHA-256"));
    }

    #[test]
    fn a_partial_folder_is_not_downloaded() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!is_downloaded(dir.path(), Precision::Int8));
        std::fs::write(dir.path().join("enroll.onnx"), b"short").unwrap();
        assert!(!is_downloaded(dir.path(), Precision::Int8));
    }

    #[test]
    fn serde_names_match_the_config_spelling() {
        #[derive(Deserialize)]
        struct T {
            p: Precision,
        }
        let t: T = serde_json::from_str(r#"{"p":"int8-full"}"#).unwrap();
        assert_eq!(t.p, Precision::Int8Full);
    }
}
