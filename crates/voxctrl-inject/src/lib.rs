//! Delivering dictated text to the focused window.
//!
//! By default the text is **pasted**: the whole clipboard is backed up
//! (`voxctrl-clipboard`), the text is put on it, the paste shortcut is sent, and
//! the clipboard is restored. If a paste cannot be done — or pasting is switched
//! off, or unsupported on this system — the text is **typed** instead. See
//! `docs/paste.md` for the design, the per-platform key senders and
//! troubleshooting.
//!
//! * [`inject_text`] delivers text according to the current settings
//!   ([`set_paste_mode`], [`set_paste_shortcut`]).
//! * [`paste_unsupported_reason`] says where pasting is disabled.
//! * [`show_notification`] raises a desktop notification.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Duration;

use anyhow::Result;
use tracing::{debug, warn};
pub use voxctrl_winput::Shortcut;

#[cfg(target_os = "linux")]
mod keys_linux;
#[cfg(target_os = "linux")]
mod portal_keys;
#[cfg(target_os = "linux")]
mod field_linux;

/// Send the paste shortcut through the RemoteDesktop portal. Exposed so the
/// portal flow can be exercised against a stand-in portal in tests.
#[cfg(target_os = "linux")]
#[doc(hidden)]
pub async fn portal_send_paste(shortcut: Shortcut) -> Result<()> {
    portal_keys::send_paste(shortcut).await
}

/// The least time the target gets to read the clipboard before it is handed
/// back. Restoring immediately races the paste: the application reads the
/// clipboard when it processes the shortcut, which can be well after the key
/// event was queued (Electron, remote desktops, VMs).
const PASTE_SETTLE: Duration = Duration::from_millis(300);
/// Where the clipboard backend can see the application read the text (X11),
/// how much longer to wait for a slow application before giving up.
const PASTE_READ_PATIENCE: Duration = Duration::from_millis(2000);
/// Let the application finish using the text once it has read it.
const PASTE_AFTER_READ: Duration = Duration::from_millis(120);

static PASTE_MODE: AtomicBool = AtomicBool::new(true);
/// 0 = auto, 1 = Ctrl+V, 2 = Ctrl+Shift+V, 3 = Shift+Insert.
static PASTE_SHORTCUT: AtomicU8 = AtomicU8::new(0);

/// Choose between pasting (`true`, the default) and typing (`false`) the
/// transcription. Takes effect on the next injection.
pub fn set_paste_mode(on: bool) {
    PASTE_MODE.store(on, Ordering::Relaxed);
}

/// Whether pasting is switched on *and* allowed on this system. Where it is
/// not allowed (see [`paste_unsupported_reason`]) the setting has no effect:
/// text is always typed.
pub fn paste_mode() -> bool {
    PASTE_MODE.load(Ordering::Relaxed) && paste_unsupported_reason().is_none()
}

/// Why pasting is disabled on this system, or `None` when it is available.
///
/// Linux Mint is excluded: pasting does not work reliably there, so the
/// setting is turned off rather than left to fail. Set
/// `VOXCTRL_FORCE_PASTE=1` to override this when testing.
pub fn paste_unsupported_reason() -> Option<&'static str> {
    static REASON: std::sync::OnceLock<Option<&'static str>> = std::sync::OnceLock::new();
    *REASON.get_or_init(|| {
        if std::env::var_os("VOXCTRL_FORCE_PASTE").is_some() {
            return None;
        }
        #[cfg(target_os = "linux")]
        {
            let os_release = std::fs::read_to_string("/etc/os-release")
                .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
                .unwrap_or_default();
            if is_linux_mint(&os_release) {
                return Some("Pasting is not supported on Linux Mint, so VoxCtrl types the text instead.");
            }
        }
        None
    })
}

/// Whether an `os-release` file describes Linux Mint (including LMDE, which
/// reports the same ID).
#[cfg(any(target_os = "linux", test))]
fn is_linux_mint(os_release: &str) -> bool {
    os_release.lines().any(|line| {
        let Some((key, value)) = line.split_once('=') else { return false };
        let value = value.trim().trim_matches('"').to_ascii_lowercase();
        match key.trim() {
            "ID" => value == "linuxmint",
            "NAME" => value.contains("linux mint"),
            _ => false,
        }
    })
}

/// Set the paste shortcut by name (`"auto"`, `"ctrl+v"`, `"ctrl+shift+v"`,
/// `"shift+insert"`). Anything unrecognised means auto: pick one for the
/// focused application.
pub fn set_paste_shortcut(name: &str) {
    let v = match Shortcut::parse(name) {
        None => 0,
        Some(Shortcut::CtrlV) => 1,
        Some(Shortcut::CtrlShiftV) => 2,
        Some(Shortcut::ShiftInsert) => 3,
    };
    PASTE_SHORTCUT.store(v, Ordering::Relaxed);
}

fn configured_shortcut() -> Option<Shortcut> {
    match PASTE_SHORTCUT.load(Ordering::Relaxed) {
        1 => Some(Shortcut::CtrlV),
        2 => Some(Shortcut::CtrlShiftV),
        3 => Some(Shortcut::ShiftInsert),
        _ => None,
    }
}

/// The name of the app that has keyboard focus, for per-app settings: its
/// window class on Linux (`Slack`, `org.kde.konsole`, `firefox`), its program
/// name on Windows (`slack`, `thunderbird`). `None` when the desktop can't
/// say: GNOME has no way to ask, and KDE needs `kdotool` installed.
pub async fn focused_app() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        keys_linux::focused_window_class().await.filter(|c| !c.trim().is_empty())
    }
    #[cfg(target_os = "windows")]
    {
        tokio::task::spawn_blocking(voxctrl_winput::foreground_app).await.ok().flatten()
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

// ── The focused text field ────────────────────────────────────────────────────

/// The text field that had keyboard focus when it was read: everything in
/// it and where the cursor was, in characters. Read with
/// [`read_focused_field`]; a rewrite goes back in with [`replace_in_field`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusedField {
    pub text: String,
    pub cursor: usize,
    #[cfg(target_os = "linux")]
    handle: field_linux::Handle,
}

impl FocusedField {
    /// A field with this text that belongs to no app, for tests: putting a
    /// rewrite into it always fails.
    #[doc(hidden)]
    pub fn detached(text: &str, cursor: usize) -> Self {
        Self {
            text: text.to_string(),
            cursor,
            #[cfg(target_os = "linux")]
            handle: field_linux::Handle::detached(),
        }
    }
}

/// Switch on what [`read_focused_field`] needs, ahead of the first read: on
/// Linux, the session's accessibility, which apps such as Firefox and
/// Chromium only look at when they start.
pub async fn prepare_field_reading() {
    #[cfg(target_os = "linux")]
    field_linux::enable().await;
}

/// The focused text field, through the desktop's accessibility bus (AT-SPI
/// on Linux). `None` when no editable field has focus, it is a password
/// field, the app does not expose it, or this platform cannot read fields.
/// Nothing is typed or copied to read it.
pub async fn read_focused_field() -> Option<FocusedField> {
    #[cfg(target_os = "linux")]
    {
        let read = tokio::time::timeout(Duration::from_secs(3), field_linux::read()).await.ok().flatten();
        read.map(|(text, cursor, handle)| FocusedField { text, cursor, handle })
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Where `target` sits in `field`, as character offsets (start inclusive, end
/// exclusive); the whole field when `target` is `None`. The last match wins:
/// what the agent typed most recently is nearest the end. `None` when the
/// target is not there (the user edited it). VoxCtrl Keys has the same rule
/// (`FieldText.rangeOf`).
pub fn range_of(field: &str, target: Option<&str>) -> Option<(usize, usize)> {
    let Some(target) = target else { return Some((0, field.chars().count())) };
    if target.is_empty() {
        return None;
    }
    let at = field.rfind(target)?;
    let start = field[..at].chars().count();
    Some((start, start + target.chars().count()))
}

/// What a rewrite works on: `last_typed` while it is still in `field` and the
/// whole field was not asked for; otherwise (`None`) all of it. As
/// `FieldText.rewriteTarget` in VoxCtrl Keys.
pub fn rewrite_target(field: &str, last_typed: Option<&str>, whole: bool) -> Option<String> {
    match last_typed {
        Some(last) if !whole && !last.trim().is_empty() && field.contains(last) => Some(last.to_string()),
        _ => None,
    }
}

/// Put `with` in place of `target` (the whole field when `None`) in `field`,
/// which must still have the focus and still hold the text it was read with.
pub async fn replace_in_field(field: &FocusedField, target: Option<&str>, with: &str) -> Result<()> {
    let Some((start, end)) = range_of(&field.text, target) else {
        anyhow::bail!("the text changed since");
    };
    #[cfg(target_os = "linux")]
    {
        field_linux::replace(&field.handle, &field.text, start, end, with).await
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (start, end, with);
        anyhow::bail!("this platform cannot change a text field's contents")
    }
}

// ── Waiting for the dictation key ─────────────────────────────────────────────

type HoldGate = Box<dyn Fn() -> bool + Send + Sync>;

static HOLD_GATE: std::sync::OnceLock<HoldGate> = std::sync::OnceLock::new();

/// Tell injection how to ask whether keystrokes have to wait: `held` returns
/// true while the user is holding a dictation key that a synthetic keystroke
/// would disturb. Set once, at startup; later calls are ignored.
///
/// Why injection waits at all: where the compositor owns the key grab, a
/// keystroke sent while a hold-to-talk key is down ends that recording. KDE
/// reports a held shortcut released the moment any key is released — the `V`
/// of VoxCtrl's own paste included — and does not report it active again, so
/// the dictation the user is in the middle of is cut off and the rest of it
/// is never recorded. Starting the next dictation before the previous one has
/// been delivered is all it takes. The modifier being held does damage in the
/// other direction too: a paste sent under a held Super arrives as
/// Super+Ctrl+V and pastes nothing.
///
/// So the finished text waits until the key is up. Nothing is lost and the
/// order is kept — injections already run one at a time — it just appears
/// when the user lets go rather than part-way through their next sentence.
pub fn set_hold_gate(held: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = HOLD_GATE.set(Box::new(held));
}

fn key_held() -> bool {
    HOLD_GATE.get().is_some_and(|held| held())
}

/// The longest injection waits for a held key. Only a backstop: the gate
/// itself stops reporting a key down once its hold has run past the
/// recording limit (see `voxctrl_hotkeys::set_longest_recording`). This used
/// to be 130 seconds, from when holds were given up on after two minutes; a
/// fixed wait that short would send a long dictation's text under a key the
/// user is still holding.
const HOLD_WAIT_MAX: Duration = Duration::from_secs(2 * 60 * 60);
/// How often the key is looked at while waiting.
const HOLD_POLL: Duration = Duration::from_millis(15);
/// How long the key has to have been up before a keystroke is sent, once
/// there has been a wait. A combination is reported released when its first
/// key comes up; the modifier follows a moment later, and a paste sent under
/// it is a different shortcut.
const HOLD_SETTLE: Duration = Duration::from_millis(150);

/// Wait until no dictation key is held. Returns at once when none is.
async fn wait_for_key_up() {
    wait_until_clear(key_held, HOLD_WAIT_MAX, HOLD_POLL, HOLD_SETTLE).await;
}

/// Wait until `held` has been false for `settle`, or `max` has passed.
/// Returns how long it waited — zero when nothing was held to begin with.
async fn wait_until_clear(held: impl Fn() -> bool, max: Duration, poll: Duration, settle: Duration) -> Duration {
    if !held() {
        return Duration::ZERO;
    }
    let started = tokio::time::Instant::now();
    debug!("a dictation key is held; keeping the text until it is released");
    let mut clear_since: Option<tokio::time::Instant> = None;
    loop {
        tokio::time::sleep(poll).await;
        if started.elapsed() >= max {
            warn!(
                "a dictation key has been held for {max:?}; sending the text anyway rather \
                 than keeping it any longer"
            );
            break;
        }
        if held() {
            clear_since = None;
        } else if clear_since.get_or_insert_with(tokio::time::Instant::now).elapsed() >= settle {
            break;
        }
    }
    let waited = started.elapsed();
    tracing::info!(?waited, "text was kept until the dictation key was released");
    waited
}

/// Inject text into the currently focused window using the best available
/// method for the current platform and display server, honouring
/// [`paste_mode`].
pub async fn inject_text(text: &str) -> Result<()> {
    inject_text_with(text, paste_mode()).await
}

/// As [`inject_text`], with the mode given explicitly.
///
/// Pasting is one shortcut instead of one key event per character, so text
/// sent while focus is somewhere that is not a text field does not turn into
/// hundreds of stray key presses. If the paste cannot be performed the text is
/// typed instead, so a dictation is never silently dropped.
pub async fn inject_text_with(text: &str, paste: bool) -> Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    // Very long text is pasted whichever mode is chosen: typing it makes the
    // target process one message per character.
    // Where pasting is disabled, that includes the long-text case.
    let paste = (paste || voxctrl_winput::prefers_paste(text)) && paste_unsupported_reason().is_none();

    let _one_at_a_time = INJECT_LOCK.lock().await;
    // Inside the lock, so text that is waiting keeps its place: a dictation
    // finished behind it is delivered after it, not past it.
    wait_for_key_up().await;
    if paste {
        match paste_text(text).await {
            Ok(()) => return Ok(()),
            Err(e) => warn!("paste failed ({e:#}); typing instead"),
        }
    }
    type_text(text).await
}

// ── Paste ─────────────────────────────────────────────────────────────────────

/// How long each clipboard step may take before it is given up on.
///
/// A clipboard operation can block on another program: the application that
/// owns the clipboard may be frozen, slow to render a large item, or a remote
/// session. Without a limit one such application would hang every dictation
/// that follows, with nothing typed or pasted and no error. A step that times
/// out is abandoned (its thread finishes in the background) and the dictation
/// carries on, or falls back to typing.
const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(4);
const SET_TIMEOUT: Duration = Duration::from_secs(4);
const RESTORE_TIMEOUT: Duration = Duration::from_secs(5);
// Individual steps carry their own limits; this only stops a hang. It is long
// because the first use of the RemoteDesktop portal waits for a person.
const SEND_TIMEOUT: Duration = Duration::from_secs(75);

/// One injection at a time. Two dictations in quick succession would
/// otherwise share the clipboard: the second would back up the first one's
/// text as "the user's clipboard" and restore it afterwards.
static INJECT_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn blocking_with_timeout<T, F>(what: &str, limit: Duration, f: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    match tokio::time::timeout(limit, tokio::task::spawn_blocking(f)).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => anyhow::bail!("{what} task failed: {e}"),
        Err(_) => anyhow::bail!("{what} timed out after {limit:?}"),
    }
}

/// Back up the clipboard, put the text on it, press the paste shortcut, wait
/// for the application to take it, and put the clipboard back.
async fn paste_text(text: &str) -> Result<()> {
    let started = std::time::Instant::now();

    // Anything that needs the user (a permission dialog) comes before the
    // clipboard is borrowed.
    #[cfg(target_os = "linux")]
    keys_linux::prepare().await;

    // The shortcut is chosen, and the clipboard backed up, at the same time:
    // both only read, neither depends on the other, and each can mean asking
    // another program (the compositor for the focused window, the clipboard
    // owner for every format). Done in turn, their waits added up before the
    // paste could be sent. The shortcut is still settled before the text goes
    // on the clipboard, while the window that will receive the paste is
    // certain to be the one that has focus.
    let choose_shortcut = async {
        match configured_shortcut() {
            Some(s) => s,
            None => auto_shortcut().await,
        }
    };
    let backup = blocking_with_timeout("clipboard backup", SNAPSHOT_TIMEOUT, voxctrl_clipboard::snapshot);
    let (shortcut, backup) = tokio::join!(choose_shortcut, backup);
    debug!(?shortcut, elapsed = ?started.elapsed(), "shortcut chosen and clipboard read");

    // 1. Back up. Failing to is not fatal: dropping the dictation is worse
    //    than losing what was copied, but it is logged.
    let saved = match backup {
        Ok(Ok(s)) => {
            debug!(formats = s.format_count(), elapsed = ?started.elapsed(), "clipboard backed up");
            Some(s)
        }
        Ok(Err(e)) => {
            warn!("could not back up the clipboard ({e:#}); it will not be restored");
            None
        }
        Err(e) => {
            warn!("{e:#}; the clipboard will not be restored");
            None
        }
    };

    // 2. Put the text on the clipboard. If that fails there is nothing to
    //    paste, and the caller types instead.
    let t = text.to_string();
    let held =
        blocking_with_timeout("setting the clipboard", SET_TIMEOUT, move || voxctrl_clipboard::set_text(&t)).await??;
    debug!(elapsed = ?started.elapsed(), "text on the clipboard");

    // 3. Paste.
    //
    // The guard claims the shortcut's own keys for the duration (and a short
    // grace afterwards) so the hotkey listener can recognise the signals this
    // provokes as VoxCtrl's own. Pressing Ctrl here makes a compositor
    // re-evaluate any Ctrl-based global shortcut and report it released; a
    // user holding Ctrl+Space to dictate would otherwise have the recording
    // ended mid-sentence by the *previous* dictation's paste.
    //
    // Looked at once more, because backing up and setting the clipboard took
    // time the user may have used to start the next dictation.
    wait_for_key_up().await;
    let mark = held.mark();
    let sent = {
        let _injecting = voxctrl_winput::begin_self_injection(shortcut.key_names());
        match tokio::time::timeout(SEND_TIMEOUT, send_paste(shortcut)).await {
            Ok(r) => r,
            Err(_) => Err(anyhow::anyhow!("sending the paste shortcut timed out")),
        }
    };
    tracing::info!(?shortcut, ok = sent.is_ok(), elapsed = ?started.elapsed(), "paste shortcut sent");

    // 4. Give the application time to read the text.
    tokio::time::sleep(PASTE_SETTLE).await;
    let held = std::sync::Arc::new(held);
    if sent.is_ok() && held.tracks_reads() {
        // Slow applications get as long as they need, up to a limit; one that
        // has already read the text gets a moment to finish with it.
        let h = held.clone();
        let read =
            tokio::task::spawn_blocking(move || h.wait_read_since(mark, PASTE_READ_PATIENCE)).await.unwrap_or(false);
        if read {
            tokio::time::sleep(PASTE_AFTER_READ).await;
        }
    }

    // 5. Put the clipboard back — only if it still holds our text: if the
    //    user copied something in the meantime, that is theirs.
    if let Some(saved) = saved {
        let h = held.clone();
        let ours = text.to_string();
        let restored = blocking_with_timeout("clipboard restore", RESTORE_TIMEOUT, move || {
            // Ownership alone is not the test. A clipboard manager, or the
            // compositor bridging Wayland and X11, takes the clipboard over
            // without changing what it holds — and refusing to restore then
            // leaves the dictation on the clipboard for good. So the clipboard
            // is ours to restore if we still own it *or* it still holds our
            // text. If the user copied something else, it holds neither.
            let owned = h.still_current();
            let holds_our_text = owned || voxctrl_clipboard::current_text().as_deref() == Some(ours.as_str());
            if holds_our_text {
                let formats = saved.format_count();
                h.restore(saved).map(|()| Some(formats))
            } else {
                Ok(None)
            }
        })
        .await;
        match restored {
            Ok(Ok(Some(n))) => tracing::info!(formats = n, elapsed = ?started.elapsed(), "clipboard restored"),
            Ok(Ok(None)) => {
                tracing::info!("the clipboard changed during the paste and no longer holds the dictation; left alone")
            }
            Ok(Err(e)) => warn!("could not restore the clipboard: {e:#}"),
            Err(e) => warn!("{e:#}"),
        }
    }

    sent?;
    tracing::info!(?shortcut, elapsed = ?started.elapsed(), "Injected via paste");
    Ok(())
}

#[cfg(target_os = "linux")]
async fn auto_shortcut() -> Shortcut {
    keys_linux::auto_shortcut().await
}

#[cfg(target_os = "windows")]
async fn auto_shortcut() -> Shortcut {
    tokio::task::spawn_blocking(voxctrl_winput::auto_shortcut).await.unwrap_or(Shortcut::CtrlV)
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
async fn auto_shortcut() -> Shortcut {
    Shortcut::CtrlV
}

#[cfg(target_os = "linux")]
async fn send_paste(shortcut: Shortcut) -> Result<()> {
    keys_linux::send_paste(shortcut).await
}

#[cfg(target_os = "windows")]
async fn send_paste(shortcut: Shortcut) -> Result<()> {
    tokio::task::spawn_blocking(move || voxctrl_winput::press_paste(shortcut)).await?
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
async fn send_paste(_: Shortcut) -> Result<()> {
    anyhow::bail!("Text injection not supported on this platform")
}

// ── Typing (the fallback) ─────────────────────────────────────────────────────

#[cfg(target_os = "linux")]
async fn type_text(text: &str) -> Result<()> {
    let wayland = std::env::var("WAYLAND_DISPLAY").is_ok();

    // 1. wtype (Wayland native)
    if wayland && voxctrl_config::find_in_path("wtype").is_some() {
        if run_cmd("wtype", &["--", text]).await {
            debug!("Injected via wtype");
            return Ok(());
        }
        warn!("wtype failed; trying fallback");
    }

    // 2. xdotool (X11 / XWayland)
    //
    // The delay is per character, so it sets how long a transcription takes to
    // appear: at xdotool's own default of 12 ms a 200-character paragraph
    // types for two and a half seconds. 4 ms still leaves a gap far wider than
    // an X client needs to keep up — `wtype`, the Wayland path above, inserts
    // no gap at all — while cutting that wait to a third.
    if voxctrl_config::find_in_path("xdotool").is_some() {
        if run_cmd("xdotool", &["type", "--clearmodifiers", "--delay", "4", "--", text]).await {
            debug!("Injected via xdotool");
            return Ok(());
        }
        warn!("xdotool failed");
    }

    anyhow::bail!("No injection method available (wtype / xdotool)")
}

#[cfg(target_os = "linux")]
async fn run_cmd(bin: &str, args: &[&str]) -> bool {
    tokio::process::Command::new(bin).args(args).status().await.map(|s| s.success()).unwrap_or(false)
}

#[cfg(target_os = "windows")]
async fn type_text(text: &str) -> Result<()> {
    // `SendInput` is a blocking Win32 call and long text is a lot of events, so
    // it does not belong on an async worker.
    let t = text.to_string();
    tokio::task::spawn_blocking(move || voxctrl_winput::type_text(&t)).await??;
    debug!("Injected via SendInput");
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
async fn type_text(_text: &str) -> Result<()> {
    anyhow::bail!("Text injection not supported on this platform")
}

// ── Desktop notifications ─────────────────────────────────────────────────────

pub fn show_notification(summary: &str, body: &str) {
    let summary = summary.to_string();
    let body = body.to_string();
    // Fire-and-forget; don't block the caller
    std::thread::spawn(move || {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let _ = notify_rust::Notification::new()
                .summary(&summary)
                .body(&body)
                .timeout(notify_rust::Timeout::Milliseconds(3000))
                .show();
        }
        #[cfg(target_os = "windows")]
        {
            let _ = notify_rust::Notification::new().summary(&summary).body(&body).show();
        }
    });
}

/// A notification that stays until it is dismissed, with the alarm sound where
/// the desktop has one: a reminder or a timer that has gone off.
pub fn show_lasting_notification(summary: &str, body: &str) {
    let summary = summary.to_string();
    let body = body.to_string();
    std::thread::spawn(move || {
        #[cfg(target_os = "linux")]
        {
            let _ = notify_rust::Notification::new()
                .summary(&summary)
                .body(&body)
                .sound_name("alarm-clock-elapsed")
                .urgency(notify_rust::Urgency::Critical)
                .timeout(notify_rust::Timeout::Never)
                .show();
        }
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            let _ = notify_rust::Notification::new().summary(&summary).body(&body).show();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rewrite_replaces_the_last_match_or_the_whole_field() {
        assert_eq!(range_of("Hi café friends", None), Some((0, 15)));
        assert_eq!(range_of("one two one", Some("one")), Some((8, 11)));
        assert_eq!(range_of("café, café", Some("café")), Some((6, 10)));
        assert_eq!(range_of("edited", Some("gone")), None);
        assert_eq!(range_of("text", Some("")), None);
        assert_eq!(rewrite_target("Dear Sam, see you", Some("see you"), false).as_deref(), Some("see you"));
        assert_eq!(rewrite_target("Dear Sam, see you", Some("see you"), true), None);
        assert_eq!(rewrite_target("Dear Sam", Some("see you"), false), None);
        assert_eq!(rewrite_target("Dear Sam", None, false), None);
    }

    fn flag() -> (std::sync::Arc<AtomicBool>, impl Fn() -> bool) {
        let held = std::sync::Arc::new(AtomicBool::new(false));
        let h = held.clone();
        (held, move || h.load(Ordering::SeqCst))
    }

    const MAX: Duration = Duration::from_secs(130);
    const POLL: Duration = Duration::from_millis(15);
    const SETTLE: Duration = Duration::from_millis(150);

    /// The ordinary dictation: the key is already up, so nothing is delayed.
    #[tokio::test(start_paused = true)]
    async fn text_is_sent_at_once_when_no_key_is_held() {
        let (_held, is_held) = flag();
        assert_eq!(wait_until_clear(is_held, MAX, POLL, SETTLE).await, Duration::ZERO);
    }

    /// The next dictation was started before this one was delivered: the text
    /// is kept until that key comes up, however long the user talks.
    #[tokio::test(start_paused = true)]
    async fn text_is_kept_until_the_held_key_is_released() {
        let (held, is_held) = flag();
        held.store(true, Ordering::SeqCst);
        let release = held.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(8)).await;
            release.store(false, Ordering::SeqCst);
        });

        let waited = wait_until_clear(is_held, MAX, POLL, SETTLE).await;
        assert!(waited >= Duration::from_secs(8) + SETTLE, "sent while the key was down: {waited:?}");
        assert!(waited < Duration::from_secs(9), "kept long after the release: {waited:?}");
    }

    /// A key that comes up and goes straight back down is not "released":
    /// the keystroke would land in the new hold.
    #[tokio::test(start_paused = true)]
    async fn a_key_pressed_again_inside_the_settle_time_restarts_the_wait() {
        let (held, is_held) = flag();
        held.store(true, Ordering::SeqCst);
        let key = held.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            key.store(false, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(60)).await;
            key.store(true, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_secs(3)).await;
            key.store(false, Ordering::SeqCst);
        });

        let waited = wait_until_clear(is_held, MAX, POLL, SETTLE).await;
        assert!(waited >= Duration::from_secs(4), "sent into the second hold: {waited:?}");
    }

    /// A release that is never reported must not keep the text for ever.
    #[tokio::test(start_paused = true)]
    async fn text_is_sent_anyway_once_the_wait_has_run_out() {
        let (held, is_held) = flag();
        held.store(true, Ordering::SeqCst);
        let waited = wait_until_clear(is_held, MAX, POLL, SETTLE).await;
        assert!(waited >= MAX && waited < MAX + Duration::from_secs(1), "{waited:?}");
    }

    #[test]
    fn paste_mode_defaults_on_and_can_be_switched() {
        set_paste_mode(false);
        assert!(!paste_mode());
        set_paste_mode(true);
        assert!(paste_mode());
    }

    #[test]
    fn linux_mint_is_recognised_from_os_release() {
        let mint = "NAME=\"Linux Mint\"\nVERSION=\"22 (Wilma)\"\nID=linuxmint\nID_LIKE=\"ubuntu debian\"\n";
        assert!(is_linux_mint(mint));
        let lmde = "PRETTY_NAME=\"LMDE 6 (faye)\"\nNAME=\"LMDE\"\nID=linuxmint\nID_LIKE=debian\n";
        assert!(is_linux_mint(lmde));
        let ubuntu = "NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\n";
        assert!(!is_linux_mint(ubuntu));
        // Ubuntu-derived but not Mint.
        assert!(!is_linux_mint("NAME=\"Pop!_OS\"\nID=pop\nID_LIKE=\"ubuntu debian\"\n"));
    }

    #[test]
    fn the_configured_shortcut_overrides_auto() {
        set_paste_shortcut("ctrl+shift+v");
        assert_eq!(configured_shortcut(), Some(Shortcut::CtrlShiftV));
        set_paste_shortcut("Shift+Insert");
        assert_eq!(configured_shortcut(), Some(Shortcut::ShiftInsert));
        set_paste_shortcut("auto");
        assert_eq!(configured_shortcut(), None);
        set_paste_shortcut("nonsense");
        assert_eq!(configured_shortcut(), None);
    }
}
