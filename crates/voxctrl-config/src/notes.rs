//! Recording notes (docs/recording-notes.md).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NotesConfig {
    /// Starts recording notes, and stops it again. Set in the Notes window;
    /// empty for no shortcut.
    #[serde(default)]
    pub shortcut: Vec<String>,
}
