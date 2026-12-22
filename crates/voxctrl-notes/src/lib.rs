//! Recording notes: the parts that need no microphone, network or window.
//! A long recording is cut into parts ([`Cutter`]), what was said is kept on
//! this computer ([`Store`]), and the hosted agent turns it into notes
//! ([`write`]). The app's side is `src-tauri/src/notes.rs`; see
//! docs/recording-notes.md.

mod cutter;
mod note;
mod writer;

pub use cutter::{loudest_second, Cutter, MAX_SAMPLES, MIN_SAMPLES, SAMPLE_RATE};
pub use note::{Note, Store, Summary};
pub use writer::{split, write, MAX_PIECE};
