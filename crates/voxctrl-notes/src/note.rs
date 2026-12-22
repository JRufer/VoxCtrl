//! A recorded note and the folder notes are kept in.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

/// What the hosted agent makes of a transcript, or of the notes on its
/// pieces (`POST /v1/notes`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    #[serde(default)]
    pub title: String,
    pub summary: String,
    #[serde(default)]
    pub decisions: Vec<String>,
    /// What somebody said would be done: suggestions, added to the to-do list
    /// only when the user picks them.
    #[serde(default)]
    pub todos: Vec<String>,
}

/// One recording as this computer keeps it: its transcript and, once written,
/// the notes on it. Text only; the audio was dropped as it was transcribed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    /// When the recording began, in milliseconds since the epoch: also its
    /// name in the store.
    pub started_at: u64,
    /// How long it was, in seconds.
    pub seconds: u32,
    pub transcript: String,
    /// The recording has stopped and every part of it has been transcribed.
    pub complete: bool,
    /// Parts that could not be transcribed.
    pub missed: u32,
    /// The notes on the pieces done so far, so that trying again carries on
    /// from there ([`crate::write`]).
    pub pieces: Vec<Summary>,
    pub notes: Option<Summary>,
    /// Which of the suggested to-dos have been added, by position.
    pub added: Vec<usize>,
    /// Why the notes could not be written.
    pub problem: Option<String>,
}

impl Note {
    pub fn id(&self) -> String {
        self.started_at.to_string()
    }

    /// Put another part's text at the end of the transcript.
    pub fn add_part(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if !self.transcript.is_empty() {
            self.transcript.push(' ');
        }
        self.transcript.push_str(text);
    }

    /// The note as Markdown to copy or save. `title` stands in until it has one.
    pub fn markdown(&self, title: &str) -> String {
        let own = self.notes.as_ref().map(|n| n.title.trim()).filter(|t| !t.is_empty());
        let mut out = format!("# {}\n", own.unwrap_or(title));
        let mut section = |heading: &str, items: &[String], bullet: &str| {
            if !items.is_empty() {
                out.push_str(&format!("\n## {heading}\n\n"));
                items.iter().for_each(|i| out.push_str(&format!("{bullet}{i}\n")));
            }
        };
        if let Some(n) = &self.notes {
            section("Summary", std::slice::from_ref(&n.summary), "");
            section("Decisions", &n.decisions, "- ");
            section("To-dos", &n.todos, "- [ ] ");
        }
        if !self.transcript.is_empty() {
            section("Transcript", std::slice::from_ref(&self.transcript), "");
        }
        out
    }
}

/// The notes on this computer: one JSON file each in a folder only the user
/// can read. A save replaces the file whole, so a computer that goes down
/// while recording keeps every part saved before.
pub struct Store {
    folder: PathBuf,
    /// Held across a read and the write that follows it.
    lock: Mutex<()>,
}

impl Store {
    pub fn new(folder: PathBuf) -> Self {
        Self { folder, lock: Mutex::new(()) }
    }

    fn guard(&self) -> std::sync::MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Newest first. A file that can't be read is left out.
    pub fn list(&self) -> Vec<Note> {
        let _guard = self.guard();
        let Ok(entries) = std::fs::read_dir(&self.folder) else { return Vec::new() };
        let mut notes: Vec<Note> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .filter_map(|p| read(&p))
            .collect();
        notes.sort_by_key(|n| std::cmp::Reverse(n.started_at));
        notes
    }

    pub fn find(&self, id: &str) -> Option<Note> {
        let _guard = self.guard();
        read(&self.file(id).ok()?)
    }

    pub fn save(&self, note: &Note) -> Result<()> {
        let _guard = self.guard();
        self.write(note)
    }

    /// Save `change` made to the note as it is now; `None` when it has been
    /// deleted since.
    pub fn update(&self, id: &str, change: impl FnOnce(&mut Note)) -> Result<Option<Note>> {
        let _guard = self.guard();
        let Some(mut note) = read(&self.file(id)?) else { return Ok(None) };
        change(&mut note);
        self.write(&note)?;
        Ok(Some(note))
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        let _guard = self.guard();
        match std::fs::remove_file(self.file(id)?) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e).context("the note could not be deleted"),
            _ => Ok(()),
        }
    }

    fn write(&self, note: &Note) -> Result<()> {
        private_dir(&self.folder).with_context(|| format!("could not create {}", self.folder.display()))?;
        let file = self.file(&note.id())?;
        let part = file.with_extension("tmp");
        let mut f = private_file(&part).context("the note could not be saved")?;
        f.write_all(&serde_json::to_vec(note)?)?;
        f.sync_all()?;
        std::fs::rename(&part, &file).context("the note could not be saved")
    }

    /// An id is the number a recording began at: nothing else gets into a path.
    fn file(&self, id: &str) -> Result<PathBuf> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            bail!("that is not a note");
        }
        Ok(self.folder.join(format!("{id}.json")))
    }
}

fn read(file: &Path) -> Option<Note> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

#[cfg(unix)]
fn private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

#[cfg(not(unix))]
fn private_dir(dir: &Path) -> std::io::Result<()> {
    // Under the user's own profile, which other accounts can't read.
    std::fs::create_dir_all(dir)
}

fn private_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note() -> Note {
        Note {
            started_at: 1_700_000_000_000,
            seconds: 65,
            transcript: "We ship on Friday.".into(),
            complete: true,
            notes: Some(Summary {
                title: "Release".into(),
                summary: "The release is on Friday.".into(),
                decisions: vec!["Ship on Friday".into()],
                todos: vec!["Write the notes".into()],
            }),
            ..Note::default()
        }
    }

    #[test]
    fn a_note_is_saved_changed_and_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("notes"));
        assert!(store.list().is_empty());
        store.save(&note()).unwrap();
        let newer = Note { started_at: 1_700_000_000_001, ..Note::default() };
        store.save(&newer).unwrap();
        assert_eq!(store.list(), vec![newer.clone(), note()]);
        let id = note().id();
        store.update(&id, |n| n.added.push(0)).unwrap();
        assert_eq!(store.find(&id).unwrap().added, vec![0]);
        store.delete(&id).unwrap();
        store.delete(&id).unwrap();
        assert!(store.update(&id, |_| ()).unwrap().is_none());
        assert_eq!(store.list(), vec![newer]);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_user_can_read_the_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("notes");
        Store::new(folder.clone()).save(&note()).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&folder), 0o700);
        assert_eq!(mode(&folder.join("1700000000000.json")), 0o600);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    }

    #[test]
    fn an_id_that_is_not_a_number_never_becomes_a_path() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into());
        assert!(store.find("../secrets").is_none());
        assert!(store.delete("").is_err());
        assert!(store.update("a/b", |_| ()).is_err());
    }

    #[test]
    fn markdown_has_every_section_there_is() {
        assert_eq!(
            note().markdown("x"),
            "# Release\n\n## Summary\n\nThe release is on Friday.\n\n## Decisions\n\n- Ship on Friday\n\n\
             ## To-dos\n\n- [ ] Write the notes\n\n## Transcript\n\nWe ship on Friday.\n"
        );
        let bare = Note { transcript: "Hello.".into(), ..Note::default() };
        assert_eq!(bare.markdown("Recording"), "# Recording\n\n## Transcript\n\nHello.\n");
    }

    #[test]
    fn parts_join_with_one_space() {
        let mut n = Note::default();
        n.add_part(" One. ");
        n.add_part("  ");
        n.add_part("Two.");
        assert_eq!(n.transcript, "One. Two.");
    }
}
