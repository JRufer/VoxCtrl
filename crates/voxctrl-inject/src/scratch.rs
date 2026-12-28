//! "Scratch that": taking the last dictation back out of the focused window.
//!
//! VoxCtrl cannot see into another application's text field, so it looks the
//! way a person at the keyboard would: select as many characters back from the
//! cursor as the dictation had, copy them, and delete them only if they are
//! the dictation. Typing, moving the cursor or changing field since then makes
//! the copy come out different, and nothing is deleted. The clipboard is
//! backed up first and put back afterwards, as for a paste.
//!
//! Terminals have no such selection, so there the text is backspaced without
//! looking, only shortly after it was dictated. See docs/paste.md.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::Result;
use unicode_segmentation::UnicodeSegmentation;
use voxctrl_winput::Key;

use crate::{
    blocking_with_timeout, focused_app, inject_locked, paste_mode, wait_for_key_up, INJECT_LOCK, RESTORE_TIMEOUT,
    SEND_TIMEOUT, SET_TIMEOUT, SNAPSHOT_TIMEOUT,
};

/// What [`scratch_last`] did.
#[derive(Debug, PartialEq, Eq)]
pub enum Scratched {
    Removed,
    /// Nothing was deleted, for this reason, worded for the user.
    Kept(&'static str),
}

struct Dictation {
    text: String,
    /// The app it went into, where the desktop can say.
    app: Option<String>,
    at: Instant,
}

/// The latest dictations, in memory only, newest last.
static TYPED: Mutex<Vec<Dictation>> = Mutex::new(Vec::new());
const KEPT: usize = 20;

/// More key presses than this would take too long to send.
const LONGEST: usize = 2000;
/// Selected and copied before the rest, so a window where selecting does not
/// work, or that holds something else, gets only a few key presses.
const PROBE: usize = 3;
/// How long after a dictation a terminal is backspaced without looking.
const TERMINAL_WITHIN: Duration = Duration::from_secs(60);
/// Key presses per call to the key sender, whose tools take them as arguments.
const BATCH: usize = 100;
/// How long an application gets to answer the copy, and for each key press
/// still in its queue on top.
const COPY_PATIENCE: Duration = Duration::from_millis(700);
const COPY_PATIENCE_PER_KEY: Duration = Duration::from_millis(3);

/// [`crate::inject_text`] for a dictation, which "scratch that" can take back.
pub async fn inject_dictation(text: &str) -> Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    let _one_at_a_time = INJECT_LOCK.lock().await;
    inject_locked(text, paste_mode()).await?;
    let app = focused_app().await;
    let mut typed = TYPED.lock().unwrap_or_else(|e| e.into_inner());
    if typed.len() == KEPT {
        typed.remove(0);
    }
    typed.push(Dictation { text: text.to_string(), app, at: Instant::now() });
    Ok(())
}

/// Delete the last dictation from the focused window, if it is still what
/// stands before the cursor. Called again, the one before it.
pub async fn scratch_last() -> Result<Scratched> {
    let _one_at_a_time = INJECT_LOCK.lock().await;
    wait_for_key_up().await;
    let last = {
        let typed = TYPED.lock().unwrap_or_else(|e| e.into_inner());
        typed.last().map(|d| (d.text.clone(), d.app.clone(), d.at))
    };
    let Some((text, app, at)) = last else {
        return Ok(Scratched::Kept("There is no dictation to take back."));
    };
    let length = text.graphemes(true).count();
    if length > LONGEST {
        return Ok(Scratched::Kept("The last dictation is too long to take back."));
    }
    let now_in = focused_app().await;
    if app.is_some() && now_in.is_some() && app != now_in {
        return Ok(Scratched::Kept("The last dictation went into another window."));
    }

    let _injecting = voxctrl_winput::begin_self_injection(&[
        Key::Shift.name(),
        Key::Ctrl.name(),
        Key::Left.name(),
        Key::Right.name(),
        Key::Insert.name(),
        Key::Backspace.name(),
    ]);
    if now_in.as_deref().is_some_and(is_terminal) {
        // Each line may have been run already.
        if app.is_none() || at.elapsed() > TERMINAL_WITHIN || text.contains('\n') {
            return Ok(Scratched::Kept("VoxCtrl can't check what is in this terminal, so it left it alone."));
        }
        press(None, Key::Backspace, length).await?;
    } else if !remove_checked(&text, length).await? {
        return Ok(Scratched::Kept("The text before the cursor isn't your last dictation any more."));
    }
    TYPED.lock().unwrap_or_else(|e| e.into_inner()).pop();
    Ok(Scratched::Removed)
}

/// Select `text` backwards from the cursor and delete it if that is what got
/// selected. The clipboard is borrowed for the check and put back.
async fn remove_checked(text: &str, length: usize) -> Result<bool> {
    #[cfg(target_os = "linux")]
    crate::keys_linux::prepare().await;
    // Unlike a paste, not worth losing what was copied for.
    let saved = blocking_with_timeout("clipboard backup", SNAPSHOT_TIMEOUT, voxctrl_clipboard::snapshot).await??;
    let removed = select_and_delete(text, length).await;
    blocking_with_timeout("clipboard restore", RESTORE_TIMEOUT, move || voxctrl_clipboard::restore(saved))
        .await
        .and_then(|restored| restored)
        .unwrap_or_else(|e| tracing::warn!("could not restore the clipboard: {e:#}"));
    removed
}

async fn select_and_delete(text: &str, length: usize) -> Result<bool> {
    let mut selected = 0;
    for upto in [PROBE.min(length), length] {
        if upto == selected {
            continue;
        }
        press(Some(Key::Shift), Key::Left, upto - selected).await?;
        let wanted: String = text.graphemes(true).skip(length - upto).collect();
        let found = copy_selection(upto - selected).await;
        selected = upto;
        if !matches!(&found, Ok(Some(copied)) if same_text(copied, &wanted)) {
            // Collapse the selection to its end, where the cursor was.
            press(None, Key::Right, 1).await?;
            return found.map(|_| false);
        }
    }
    press(None, Key::Backspace, 1).await?;
    Ok(true)
}

/// What the focused window copies, or `None` when it copies nothing.
///
/// Ctrl+Insert rather than Ctrl+C: they do the same in a text field, but in a
/// terminal VoxCtrl did not recognise Ctrl+C would stop the running program.
async fn copy_selection(keys_before: usize) -> Result<Option<String>> {
    const NOTHING_COPIED: &str = "\u{2063}voxctrl\u{2063}";
    let _held =
        blocking_with_timeout("setting the clipboard", SET_TIMEOUT, || voxctrl_clipboard::set_text(NOTHING_COPIED))
            .await??;
    press(Some(Key::Ctrl), Key::Insert, 1).await?;
    let deadline = Instant::now() + COPY_PATIENCE + COPY_PATIENCE_PER_KEY * keys_before as u32;
    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let now = blocking_with_timeout("reading the clipboard", SET_TIMEOUT, voxctrl_clipboard::current_text).await?;
        if let Some(copied) = now.filter(|t| !t.is_empty() && t != NOTHING_COPIED) {
            return Ok(Some(copied));
        }
    }
    Ok(None)
}

/// Whether a copy is the text that was put in, allowing for what fields change
/// about spaces and line ends.
fn same_text(copied: &str, text: &str) -> bool {
    let plain = |s: &str| s.replace("\r\n", "\n").replace('\u{a0}', " ");
    plain(copied) == plain(text)
}

async fn press(held: Option<Key>, key: Key, times: usize) -> Result<()> {
    let mut left = times;
    while left > 0 {
        let now = left.min(BATCH);
        match tokio::time::timeout(SEND_TIMEOUT, send_keys(held, key, now)).await {
            Ok(sent) => sent?,
            Err(_) => anyhow::bail!("pressing {key:?} timed out"),
        }
        left -= now;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
use crate::keys_linux::{is_terminal_class as is_terminal, send_keys};

#[cfg(target_os = "windows")]
async fn send_keys(held: Option<Key>, key: Key, times: usize) -> Result<()> {
    tokio::task::spawn_blocking(move || voxctrl_winput::press_keys(held, key, times)).await?
}

/// `app` is a program name here, `windowsterminal` or whatever runs in a console window.
#[cfg(target_os = "windows")]
fn is_terminal(app: &str) -> bool {
    app.contains("term")
        || matches!(
            app,
            "cmd" | "powershell" | "pwsh" | "conhost" | "openconsole" | "wsl" | "bash" | "mintty" | "putty"
        )
        || voxctrl_winput::foreground_class().is_some_and(|c| voxctrl_winput::windows_class_wants_shift_insert(&c))
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
async fn send_keys(_: Option<Key>, _: Key, _: usize) -> Result<()> {
    anyhow::bail!("Text injection not supported on this platform")
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn is_terminal(_: &str) -> bool {
    false
}
