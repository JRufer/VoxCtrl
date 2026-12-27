//! The files NeuTTS reads from disk, carried inside this binary so that every
//! package ships one file.

use std::path::Path;

static EMBEDDED: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

/// Write the embedded files into `dir`, leaving ones already right alone.
pub fn unpack(dir: &Path) -> std::io::Result<()> {
    for (name, bytes) in EMBEDDED {
        let path = dir.join(name);
        if std::fs::read(&path).is_ok_and(|have| have == *bytes) {
            continue;
        }
        std::fs::create_dir_all(path.parent().unwrap_or(dir))?;
        // Another copy of the sidecar may be reading the old one.
        let part = path.with_extension(format!("part{}", std::process::id()));
        std::fs::write(&part, bytes)?;
        std::fs::rename(&part, &path)?;
    }
    Ok(())
}

#[cfg(all(test, neutts))]
mod tests {
    use super::*;

    #[test]
    fn the_voices_word_lists_and_licences_are_all_carried() {
        let has = |name: &str| EMBEDDED.iter().any(|(n, bytes)| *n == name && !bytes.is_empty());
        for name in ["LICENSE", "THIRD_PARTY_NOTICES.md", "licenses/ICU.txt", "licenses/ggml.txt", "voices/VOICES.md"] {
            assert!(has(name), "{name}");
        }
        assert_eq!(EMBEDDED.iter().filter(|(n, _)| n.ends_with(".mtv")).count(), 17);
        assert!(EMBEDDED.iter().any(|(n, _)| n.starts_with("data/english/")));
    }

    #[test]
    fn a_damaged_file_is_put_right() {
        let dir = std::env::temp_dir().join(format!("voxctrl-neutts-unpack-{}", std::process::id()));
        unpack(&dir).unwrap();
        std::fs::write(dir.join("LICENSE"), b"x").unwrap();
        unpack(&dir).unwrap();
        assert!(std::fs::read(dir.join("LICENSE")).unwrap().len() > 1000);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
