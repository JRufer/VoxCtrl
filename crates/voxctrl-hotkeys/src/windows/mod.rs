//! Windows hotkey backend: a Win32 low-level keyboard hook.
//!
//! Gesture recognition is the shared engine, so `hold`, `toggle`, `double_tap`
//! and `double_tap_hold` behave exactly as they do on Linux.
//!
//! # Shape
//!
//! Three pieces, and the split between them is the design:
//!
//! * The **hook procedure** runs inside whatever process generated the
//!   keystroke, and Windows silently unhooks a procedure that takes longer than
//!   `LowLevelHooksTimeout` — capped at one second since Windows 10 1709, with
//!   no notification to the application. So it does the least possible work:
//!   resolve a key id from a pure lookup, decide suppression from lock-free
//!   arrays and a `try_read`, push onto an unbounded channel, return.
//! * The **pump thread** owns the hook. `SetWindowsHookExW` requires the
//!   installing thread to run a message loop, and the hook is only ever called
//!   on that thread.
//! * The **worker thread** does everything expensive: matching, gesture timing,
//!   binding reloads, and sending gestures to the app.
//!
//! # Privacy
//!
//! This hook is called for every keystroke on the machine. That is the same
//! exposure as the evdev and X11 backends on Linux, and unlike the XDG portal,
//! so `Backend::WindowsHook` reports `sees_raw_keys() == true` and
//! `is_private() == false`. Nothing here logs, stores or forwards a key: each
//! event is matched against the user's bindings and dropped.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use tracing::{info, warn};
use voxctrl_routing::HotkeyBinding;

use crate::win_keys::{keymap, SuppressPlan};
use crate::{gestures::GestureEngine, keys::KeyMatcher, Backend, GestureSender, ListenerHealth};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, MSG, WH_KEYBOARD_LL,
    WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

/// Marker on every keystroke VoxCtrl synthesises. Defined by `voxctrl-winput`,
/// which is the side that writes it; the hook is the side that reads it.
use voxctrl_winput::INJECTED_TAG;

/// How long the hook may go unheard before it is presumed dead and reinstalled.
///
/// Windows removes a hook that overruns `LowLevelHooksTimeout` without telling
/// anyone, so silence is the only symptom available. Long enough that a user who
/// simply is not typing does not churn the hook.
const WATCHDOG_SILENCE: Duration = Duration::from_secs(180);

/// How often the watchdog wakes to check that silence.
const WATCHDOG_TICK: Duration = Duration::from_secs(30);

/// One key transition as the hook saw it.
struct RawKey {
    id: usize,
    down: bool,
}

// ── State the hook procedure reaches without capturing ────────────────────────
//
// A `HOOKPROC` is a bare `extern "system" fn`, so everything it touches is
// static. Each of these is either atomic or read with `try_read`; the hook never
// blocks on a lock.

static EVENTS: Mutex<Option<crossbeam_channel::Sender<RawKey>>> = Mutex::new(None);
static PLAN: RwLock<Option<SuppressPlan>> = RwLock::new(None);
static PRESSED: [AtomicBool; keymap::NAMES.len()] = [const { AtomicBool::new(false) }; keymap::NAMES.len()];
static SWALLOWED: [AtomicBool; keymap::NAMES.len()] = [const { AtomicBool::new(false) }; keymap::NAMES.len()];
/// Monotonic count of events the hook has handled, read by the watchdog.
static SEEN: AtomicUsize = AtomicUsize::new(0);
/// Thread id of the pump, so the watchdog can ask it to exit.
static PUMP_THREAD: AtomicU32 = AtomicU32::new(0);

/// Sender cached outside the mutex for the hook's fast path.
///
/// `crossbeam_channel::Sender` is `Sync` and its `send` on an unbounded channel
/// does not block, so the hook can use it directly once it exists.
static SENDER: RwLock<Option<crossbeam_channel::Sender<RawKey>>> = RwLock::new(None);

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // Anything but HC_ACTION must be passed straight on, untouched.
    if code != HC_ACTION as i32 {
        return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
    }

    let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };

    // VoxCtrl's own synthesised keystrokes. Letting these through would mean a
    // dictation containing the binding's keys re-triggered the binding.
    if info.dwExtraInfo == INJECTED_TAG {
        return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
    }

    let msg = wparam as u32;
    let down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
    let up = matches!(msg, WM_KEYUP | WM_SYSKEYUP);
    if !down && !up {
        return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
    }

    let extended = info.flags & LLKHF_EXTENDED != 0;
    let Some(id) = keymap::lookup(info.scanCode, extended, info.vkCode) else {
        return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
    };

    SEEN.fetch_add(1, Ordering::Relaxed);

    // Auto-repeat: Windows re-sends key-down while a key is held. The gesture
    // engine measures hold duration from the first press, so a repeat must not
    // look like a fresh one.
    let repeat = down && PRESSED[id].load(Ordering::Relaxed);

    let swallow = if down {
        if repeat {
            // Keep swallowing a key whose initial press was swallowed, or the
            // repeats leak into the focused window.
            SWALLOWED[id].load(Ordering::Relaxed)
        } else {
            // `try_read` rather than `read`: a reload holding the writer for a
            // moment must never stall the hook into Windows' timeout. Failing
            // to suppress for one keystroke is a far smaller fault than being
            // silently unhooked.
            let decided = match PLAN.try_read() {
                Ok(plan) => plan.as_ref().map(|plan| plan.should_swallow(id, &PRESSED)).unwrap_or(false),
                Err(_) => false,
            };
            SWALLOWED[id].store(decided, Ordering::Relaxed);
            decided
        }
    } else {
        // Release: mirror whatever happened to the press, so an application
        // never sees a key-up it had no key-down for.
        SWALLOWED[id].swap(false, Ordering::Relaxed)
    };

    if down {
        PRESSED[id].store(true, Ordering::Relaxed);
    } else {
        PRESSED[id].store(false, Ordering::Relaxed);
    }

    if !repeat {
        if let Ok(guard) = SENDER.try_read() {
            if let Some(tx) = guard.as_ref() {
                let _ = tx.send(RawKey { id, down });
            }
        }
    }

    if swallow {
        // Non-zero stops the event reaching any further hook or application.
        return 1;
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

// ── Public entry point ────────────────────────────────────────────────────────

pub fn start(
    bindings: Vec<HotkeyBinding>,
    tx: GestureSender,
    rx_reload: crate::ReloaderReceiver,
    health: Arc<ListenerHealth>,
) {
    // The hook needs no device permissions and no desktop cooperation, so there
    // is nothing to scan and nothing that can be denied.
    health.set_supported(true);
    health.record_scan(1, 0);
    health.set_keyboards_open(1);
    health.set_backend(Backend::WindowsHook);

    // Taken here, on the caller's thread: the two spawned below are plain OS
    // threads, which belong to no runtime of their own.
    let rt = tokio::runtime::Handle::try_current().ok();

    let failed = health.clone();
    if let Err(e) = std::thread::Builder::new()
        .name("voxctrl-winhook".into())
        .spawn(move || run(bindings, tx, rx_reload, health, rt))
    {
        failed.set_backend_failed(format!("cannot start the keyboard hook: {e}"));
    }
}

fn run(
    bindings: Vec<HotkeyBinding>,
    tx: GestureSender,
    rx_reload: crate::ReloaderReceiver,
    health: Arc<ListenerHealth>,
    rt: Option<tokio::runtime::Handle>,
) {
    let (raw_tx, raw_rx) = crossbeam_channel::unbounded::<RawKey>();
    *PLAN.write().unwrap() = Some(SuppressPlan::build(&bindings));
    *SENDER.write().unwrap() = Some(raw_tx.clone());
    *EVENTS.lock().unwrap() = Some(raw_tx);

    // Worker: everything the hook is too time-constrained to do itself.
    let worker_health = health.clone();
    let worker = std::thread::Builder::new().name("voxctrl-winhook-match".into()).spawn(move || {
        // The gesture engine times holds with `tokio::spawn`, which panics on
        // a thread outside the runtime. That ended this thread, and with it
        // every shortcut, on the first press of a `hold` binding (issue 361).
        let _guard = rt.as_ref().map(|h| h.enter());
        match_loop(bindings, tx, rx_reload, raw_rx, worker_health)
    });
    if let Err(e) = worker {
        health.set_backend_failed(format!("cannot start the hotkey matcher: {e}"));
        return;
    }

    spawn_watchdog(health.clone());

    // Pump: owns the hook and must keep a message loop running for it.
    loop {
        match pump_once() {
            PumpOutcome::Reinstall => {
                warn!("keyboard hook stopped; reinstalling");
                release_all(&raw_tx_from_static());
            }
            PumpOutcome::CannotHook(e) => {
                health.set_backend_failed(format!("cannot install the keyboard hook: {e}"));
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn raw_tx_from_static() -> Option<crossbeam_channel::Sender<RawKey>> {
    EVENTS.lock().ok().and_then(|g| g.clone())
}

/// Tell the matcher that everything held is now up.
///
/// The hook going away means no release will ever arrive for a key the user is
/// still holding, which would otherwise leave a `hold` gesture recording
/// forever.
fn release_all(tx: &Option<crossbeam_channel::Sender<RawKey>>) {
    let Some(tx) = tx else { return };
    for (id, held) in PRESSED.iter().enumerate() {
        if held.swap(false, Ordering::Relaxed) {
            let _ = tx.send(RawKey { id, down: false });
        }
        SWALLOWED[id].store(false, Ordering::Relaxed);
    }
}

enum PumpOutcome {
    /// The hook is gone and should be installed again.
    Reinstall,
    /// The hook could not be installed at all.
    CannotHook(std::io::Error),
}

fn pump_once() -> PumpOutcome {
    let hook: HHOOK = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), std::ptr::null_mut(), 0) };
    if hook.is_null() {
        return PumpOutcome::CannotHook(std::io::Error::last_os_error());
    }
    info!("Win32 low-level keyboard hook installed");

    PUMP_THREAD.store(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }, Ordering::SeqCst);

    // `GetMessageW` returns 0 on WM_QUIT and -1 on error; either ends the loop
    // and the hook is reinstalled. The messages themselves are of no interest —
    // the loop exists purely because a low-level hook is only dispatched to a
    // thread that is pumping.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    loop {
        let got = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
        if got <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unsafe {
        let _ = UnhookWindowsHookEx(hook);
    }
    PumpOutcome::Reinstall
}

/// Whether `process` is running at a higher integrity level than this one —
/// `None` when the query itself could not be made.
///
/// A handful of protected system processes deny even
/// `PROCESS_QUERY_LIMITED_INFORMATION`, so "could not tell" is kept distinct
/// from "not elevated": a caller that collapsed the two would call a locked-
/// down process non-elevated, which is the one direction of mistake that
/// leaves a real problem unreported.
fn process_is_elevated(process: HANDLE) -> Option<bool> {
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut returned = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut TOKEN_ELEVATION as *mut core::ffi::c_void,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        );
        CloseHandle(token);
        (ok != 0).then_some(elevation.TokenIsElevated != 0)
    }
}

/// True when the focused window belongs to a process elevated above VoxCtrl's
/// own — Task Manager, an elevated terminal, an installer's UAC prompt.
///
/// Windows' User Interface Privilege Isolation blocks a lower-integrity
/// `WH_KEYBOARD_LL` hook from receiving keys while such a window has focus.
/// The hook stays installed, the pump thread stays alive, and `SEEN` keeps
/// advancing for VoxCtrl's own window — nothing about the hook itself ever
/// fails, so this is the only way to tell the user why their shortcuts just
/// went quiet.
fn foreground_window_is_elevated() -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return false;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let foreground_elevated = process_is_elevated(process);
        CloseHandle(process);

        // Both elevated is not a problem: VoxCtrl itself is high enough to be
        // handed the keys. Only a strictly-higher foreground window blinds it.
        let self_elevated = process_is_elevated(GetCurrentProcess()).unwrap_or(false);
        foreground_elevated == Some(true) && !self_elevated
    }
}

/// Watch for the silent unhook, and for the foreground window outranking
/// VoxCtrl in privilege.
///
/// Windows removes a hook procedure that overruns its timeout and tells the
/// application nothing, so the only evidence is that events stop arriving. If
/// the machine has been quiet for longer than a person plausibly pauses, ask the
/// pump to drop out of its message loop and install a fresh hook.
///
/// The elevation check rides along on the same tick rather than getting a
/// poller of its own: `GetForegroundWindow` plus two token queries is cheap,
/// but polling it on every keystroke from the hook procedure would spend
/// budget the hook cannot spare on something that changes only when focus
/// does.
fn spawn_watchdog(health: Arc<ListenerHealth>) {
    let _ = std::thread::Builder::new().name("voxctrl-winhook-watchdog".into()).spawn(move || {
        let mut last_seen = SEEN.load(Ordering::Relaxed);
        let mut quiet_since = Instant::now();
        loop {
            std::thread::sleep(WATCHDOG_TICK);

            health.set_elevated_window_focused(foreground_window_is_elevated());

            let seen = SEEN.load(Ordering::Relaxed);
            if seen != last_seen {
                last_seen = seen;
                quiet_since = Instant::now();
                continue;
            }
            if quiet_since.elapsed() < WATCHDOG_SILENCE {
                continue;
            }
            let thread = PUMP_THREAD.load(Ordering::SeqCst);
            if thread == 0 {
                continue;
            }
            warn!(
                "no keyboard events for {}s; reinstalling the hook in case Windows \
                     removed it for overrunning LowLevelHooksTimeout",
                WATCHDOG_SILENCE.as_secs()
            );
            health.set_backend(Backend::WindowsHook);
            unsafe {
                let _ = windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                    thread,
                    windows_sys::Win32::UI::WindowsAndMessaging::WM_QUIT,
                    0,
                    0,
                );
            }
            quiet_since = Instant::now();
        }
    });
}

/// Match raw keys against bindings and drive the gesture engine.
fn match_loop(
    bindings: Vec<HotkeyBinding>,
    tx: GestureSender,
    rx_reload: crate::ReloaderReceiver,
    raw_rx: crossbeam_channel::Receiver<RawKey>,
    _health: Arc<ListenerHealth>,
) {
    let mut engine = GestureEngine::new(bindings.clone());
    let mut matcher = KeyMatcher::new(bindings);

    loop {
        crossbeam_channel::select! {
            recv(rx_reload) -> msg => {
                let Ok(new_bindings) = msg else { break };
                info!("windows hotkey loop: reloading {} bindings", new_bindings.len());
                // Reset before swapping: a gesture recorded against the old
                // bindings has no owner afterwards.
                engine.reset(&tx);
                for (id, transition) in matcher.clear() {
                    engine.apply(&id, transition, &tx);
                }
                engine.reload(new_bindings.clone());
                matcher.reload(new_bindings.clone());
                *PLAN.write().unwrap() = Some(SuppressPlan::build(&new_bindings));
            }
            recv(raw_rx) -> msg => {
                let Ok(raw) = msg else { break };
                let name = keymap::name(raw.id);
                for (id, transition) in matcher.on_key(name, raw.down) {
                    engine.apply(&id, transition, &tx);
                }
            }
        }
    }

    engine.reset(&tx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gestures::GestureKind;
    use voxctrl_routing::GestureType;

    fn binding(id: &str, gesture: GestureType, keys: &[&str]) -> HotkeyBinding {
        HotkeyBinding {
            id: id.to_string(),
            label: format!("{id} label"),
            keys: keys.iter().map(|k| k.to_string()).collect(),
            gesture,
            target_id: "target".to_string(),
            target_ids: vec!["target".to_string()],
            tap_ms: 300,
            hold_threshold_ms: 50,
            disabled: false,
            openai_enabled: Some(false),
            openai_model: None,
            openai_mode: None,
            openai_prompt: None,
            openai_system_prompt: None,
            s1_mini_enabled: None,
        }
    }

    async fn next(rx: &mut crate::GestureReceiver) -> (String, GestureKind) {
        let event = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("the matcher sent no gesture")
            .expect("the matcher thread is gone");
        (event.binding_id, event.kind)
    }

    /// Issue 361: the matcher ran outside the Tokio runtime, so the first
    /// press of a `hold` or `double_tap_hold` binding panicked it and no
    /// shortcut worked again until a restart.
    ///
    /// Goes through `start`, not `match_loop`, because the fault was in how
    /// the threads are set up. Keys are fed in where the hook would put them.
    #[tokio::test]
    async fn timed_gestures_work_on_the_matcher_thread() {
        let (tx, mut rx) = crate::channel();
        let (reload_tx, reload_rx) = crossbeam_channel::unbounded();
        let bindings = vec![
            binding("hold", GestureType::Hold, &["KEY_LEFTCTRL", "KEY_SPACE"]),
            binding("dth", GestureType::DoubleTapHold, &["KEY_F9"]),
            binding("toggle", GestureType::Toggle, &["KEY_F10"]),
        ];
        start(bindings.clone(), tx, reload_rx, Arc::new(ListenerHealth::default()));

        let mut keys = None;
        for _ in 0..100 {
            keys = raw_tx_from_static();
            if keys.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let keys = keys.expect("the listener never started");
        let key = |name: &str, down: bool| {
            let id = keymap::index_of(name).expect("a known key");
            keys.send(RawKey { id, down }).expect("the matcher thread is gone");
        };

        key("KEY_LEFTCTRL", true);
        key("KEY_SPACE", true);
        assert_eq!(next(&mut rx).await, ("hold".to_string(), GestureKind::Start));
        key("KEY_SPACE", false);
        key("KEY_LEFTCTRL", false);
        assert_eq!(next(&mut rx).await, ("hold".to_string(), GestureKind::Stop));

        key("KEY_F9", true);
        key("KEY_F9", false);
        tokio::time::sleep(Duration::from_millis(60)).await;
        key("KEY_F9", true);
        assert_eq!(next(&mut rx).await, ("dth".to_string(), GestureKind::Start));
        key("KEY_F9", false);
        assert_eq!(next(&mut rx).await, ("dth".to_string(), GestureKind::Stop));

        // Still alive: other shortcuts answer and bindings still reload.
        key("KEY_F10", true);
        assert_eq!(next(&mut rx).await, ("toggle".to_string(), GestureKind::Start));
        reload_tx.send(bindings).expect("the matcher thread is gone");
    }
}
