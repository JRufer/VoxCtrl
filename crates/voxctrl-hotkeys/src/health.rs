//! Live state of the global hotkey listener.
//!
//! Without this the listener fails *silently*. On the portal path a compositor
//! that does not implement `GlobalShortcuts` simply answers "no such
//! interface"; on the evdev path `evdev::enumerate()` skips every device the
//! process cannot open. Either way the user gets an app whose shortcuts do
//! nothing and no indication why. The app needs to tell apart "shortcuts are
//! registered with the desktop", "the desktop has no portal so VoxCtrl would
//! have to read the keyboard directly, and may not" and "everything is fine",
//! both to explain itself at launch and to notice when the situation changes.

use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Mutex,
};

use voxctrl_routing::GestureType;

/// Which mechanism is delivering shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    /// Nothing is listening yet.
    Starting,
    /// `org.freedesktop.portal.GlobalShortcuts` — the compositor owns the key
    /// grab and VoxCtrl reads no input devices.
    Portal,
    /// X11 raw key events (XInput2). Needs no permissions, and sees every
    /// press and release, so every gesture style works.
    X11,
    /// A native Cinnamon/MATE custom shortcut that pokes VoxCtrl over D-Bus.
    /// The desktop runs a command on key-press and never reports the release,
    /// so this can only ever serve `toggle`.
    MintDbus,
    /// Reading `/dev/input/event*` directly. Only reachable when the user has
    /// already granted this process access to input devices.
    Evdev,
    /// The Win32 low-level keyboard hook.
    WindowsHook,
    /// No mechanism is available; shortcuts cannot fire.
    None,
}

/// Gesture styles a backend that only learns about key *presses* can serve.
///
/// A desktop that runs a command on key-down tells VoxCtrl nothing on key-up,
/// so there is no release to end a hold with and no way to tell a tap from a
/// hold. Only `toggle` survives that.
const PRESS_ONLY_GESTURES: &[GestureType] = &[GestureType::Toggle];

/// Every gesture style, for the backends that see raw presses and releases.
const ALL_GESTURES: &[GestureType] =
    &[GestureType::Hold, GestureType::Toggle, GestureType::DoubleTap, GestureType::DoubleTapHold];

impl Backend {
    /// Gesture styles this backend can actually deliver.
    ///
    /// The settings UI offers exactly these, so a user is never given a choice
    /// that silently does nothing on their desktop.
    pub fn gestures(self) -> &'static [GestureType] {
        match self {
            Self::MintDbus => PRESS_ONLY_GESTURES,
            // `Starting` and `None` are not verdicts about what this machine can
            // do — one has not finished deciding and the other is broken in a
            // way the setup window explains properly. Narrowing the choices on
            // either would hide gestures that do work here.
            Self::Portal | Self::X11 | Self::Evdev | Self::WindowsHook | Self::Starting | Self::None => ALL_GESTURES,
        }
    }

    /// True when VoxCtrl watches the key stream itself, so a trigger need not be
    /// expressible as a desktop accelerator — bare modifiers included.
    pub fn sees_raw_keys(self) -> bool {
        matches!(self, Self::X11 | Self::Evdev | Self::WindowsHook)
    }
}

/// One shortcut as the compositor actually bound it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct BoundShortcut {
    /// Bindings that fire from this shortcut.
    pub binding_ids: Vec<String>,
    /// The accelerator VoxCtrl asked for, if the combination could be expressed.
    pub requested: Option<String>,
    /// How the desktop describes the shortcut to the user, e.g. "Meta+Space".
    /// Empty when the compositor did not say.
    pub trigger_description: String,
    /// The compositor acknowledged this shortcut.
    pub bound: bool,
}

#[derive(Debug, Default)]
pub struct ListenerHealth {
    keyboards_open: AtomicUsize,
    devices_denied: AtomicUsize,
    devices_total: AtomicUsize,
    scanned: AtomicBool,
    supported: AtomicBool,
    backend: Mutex<Option<Backend>>,
    /// Why the portal could not be used, if it could not.
    portal_error: Mutex<Option<String>>,
    /// Why the X11 backend could not be used, if it could not. Separate from
    /// the portal's reason: "no shortcuts portal" and "not an X11 session" are
    /// different facts and a user on Wayland-Cinnamon needs both.
    x11_error: Mutex<Option<String>>,
    /// The portal is present and answered, but refused the session. A different
    /// problem from "this desktop has no portal", and it needs different advice.
    portal_refused: AtomicBool,
    bound_shortcuts: Mutex<Vec<BoundShortcut>>,
    /// The stop key, registered on its own only while VoxCtrl speaks. Apart
    /// from the rest so that registering either again leaves the other listed.
    transient_shortcuts: Mutex<Vec<BoundShortcut>>,
    /// Windows only: the foreground window belongs to a process elevated above
    /// VoxCtrl's own. UIPI then blocks the `WH_KEYBOARD_LL` hook from seeing
    /// any key while that window has focus — the hook stays installed and the
    /// pump thread stays alive, so nothing else here would ever notice.
    elevated_window_focused: AtomicBool,
    /// A shortcut recorder is open in one of VoxCtrl's windows.
    recorder_open: AtomicBool,
    /// Where a shortcut pressed for the recorder goes, see
    /// [`ListenerHealth::offer_to_recorder`].
    recorder: Mutex<Option<tokio::sync::mpsc::UnboundedSender<Vec<String>>>>,
}

impl ListenerHealth {
    /// Number of keyboard devices the evdev backend currently has open. Always
    /// zero on the portal backend, which reads no devices at all.
    pub fn keyboards_open(&self) -> usize {
        self.keyboards_open.load(Ordering::Relaxed)
    }

    /// Input devices that exist but could not be opened because of file
    /// permissions.
    pub fn devices_denied(&self) -> usize {
        self.devices_denied.load(Ordering::Relaxed)
    }

    /// Input event devices present on the system, readable or not.
    pub fn devices_total(&self) -> usize {
        self.devices_total.load(Ordering::Relaxed)
    }

    /// True once the evdev backend has completed at least one device scan.
    pub fn has_scanned(&self) -> bool {
        self.scanned.load(Ordering::Relaxed)
    }

    /// True on platforms where a global listener is implemented at all.
    pub fn is_supported(&self) -> bool {
        self.supported.load(Ordering::Relaxed)
    }

    pub fn backend(&self) -> Backend {
        self.backend.lock().ok().and_then(|b| *b).unwrap_or(Backend::Starting)
    }

    /// Why the portal backend was not used. `None` means it was.
    pub fn portal_error(&self) -> Option<String> {
        self.portal_error.lock().ok().and_then(|e| e.clone())
    }

    /// The desktop has a shortcuts portal and it turned VoxCtrl away, rather
    /// than there being no portal at all. Telling the user to switch desktops
    /// would be useless advice in this state.
    pub fn portal_refused(&self) -> bool {
        self.portal_refused.load(Ordering::Relaxed)
    }

    /// Why the X11 backend was not used. `None` means it was, or was never
    /// reached because something better answered first.
    pub fn x11_error(&self) -> Option<String> {
        self.x11_error.lock().ok().and_then(|e| e.clone())
    }

    /// Windows only: the currently focused window belongs to a more
    /// privileged process than VoxCtrl's own, so its keyboard hook cannot see
    /// keys typed there. Always false on every other backend.
    pub fn elevated_window_focused(&self) -> bool {
        self.elevated_window_focused.load(Ordering::Relaxed)
    }

    /// Gesture styles the running backend can deliver.
    pub fn gestures(&self) -> &'static [GestureType] {
        self.backend().gestures()
    }

    /// Everything registered right now, the stop key included while it is held.
    pub fn bound_shortcuts(&self) -> Vec<BoundShortcut> {
        let read = |list: &Mutex<Vec<BoundShortcut>>| list.lock().map(|s| s.clone()).unwrap_or_default();
        [read(&self.bound_shortcuts), read(&self.transient_shortcuts)].concat()
    }

    /// Hotkeys can fire right now.
    pub fn is_active(&self) -> bool {
        if !self.is_supported() {
            return true;
        }
        match self.backend() {
            // An elevated foreground window blinds the hook by construction
            // (UIPI), not because anything failed — so this is the one case
            // where WindowsHook is not simply active.
            Backend::WindowsHook => !self.elevated_window_focused(),
            Backend::Portal | Backend::X11 | Backend::MintDbus => true,
            Backend::Evdev => self.keyboards_open() > 0,
            // Still deciding which backend to use — don't report a problem yet.
            Backend::Starting => true,
            Backend::None => false,
        }
    }

    /// VoxCtrl has fallen back to reading input devices and cannot: the portal
    /// is unavailable *and* the keyboard is unreadable. This is the one state
    /// that needs the user to do something outside the app.
    pub fn permission_blocked(&self) -> bool {
        self.backend() == Backend::None && self.devices_denied() > 0
    }

    /// Shortcuts are working without VoxCtrl seeing any key but its own.
    ///
    /// This drives a padlock and a "VoxCtrl does not read your keyboard" claim
    /// in the Hotkeys tab, so it is a promise, not a diagnostic. It is true only
    /// where something else owns the key grab and hands VoxCtrl whole shortcuts:
    /// the XDG portal, and a Mint custom keybinding that invokes VoxCtrl over
    /// D-Bus.
    ///
    /// `Backend::WindowsHook` is deliberately not in that set, and used to be.
    /// A `WH_KEYBOARD_LL` hook is called for every keystroke on the machine,
    /// exactly like the evdev and X11 backends — which is why it sits with them
    /// in [`Backend::sees_raw_keys`]. The two are exact opposites by
    /// construction; `every_backend_either_sees_keys_or_is_private` holds them
    /// to it.
    pub fn is_private(&self) -> bool {
        matches!(self.backend(), Backend::Portal | Backend::MintDbus)
    }

    /// Where [`Self::offer_to_recorder`] sends the keys of a pressed shortcut.
    pub fn set_recorder(&self, tx: tokio::sync::mpsc::UnboundedSender<Vec<String>>) {
        if let Ok(mut r) = self.recorder.lock() {
            *r = Some(tx);
        }
    }

    pub fn set_recorder_open(&self, open: bool) {
        self.recorder_open.store(open, Ordering::SeqCst);
    }

    /// Hand a pressed shortcut to the open recorder. True when it was taken,
    /// and must then not count as a gesture.
    ///
    /// Where the desktop owns the key grab, a combination VoxCtrl already has
    /// registered never reaches its windows: the recorder sees Ctrl of
    /// Ctrl+Space and nothing else. The desktop's own report of the shortcut is
    /// the only sign of what was pressed.
    pub fn offer_to_recorder(&self, keys: &[String]) -> bool {
        if !self.recorder_open.load(Ordering::SeqCst) {
            return false;
        }
        self.recorder.lock().ok().is_some_and(|r| r.as_ref().is_some_and(|tx| tx.send(keys.to_vec()).is_ok()))
    }

    pub fn set_supported(&self, supported: bool) {
        self.supported.store(supported, Ordering::Relaxed);
    }

    pub fn set_backend(&self, backend: Backend) {
        if let Ok(mut b) = self.backend.lock() {
            *b = Some(backend);
        }
    }

    pub fn set_portal_error(&self, error: String) {
        if let Ok(mut e) = self.portal_error.lock() {
            *e = Some(error);
        }
    }

    pub fn clear_portal_error(&self) {
        if let Ok(mut e) = self.portal_error.lock() {
            *e = None;
        }
    }

    pub fn set_x11_error(&self, error: String) {
        if let Ok(mut e) = self.x11_error.lock() {
            *e = Some(error);
        }
    }

    pub fn set_portal_refused(&self, refused: bool) {
        self.portal_refused.store(refused, Ordering::Relaxed);
    }

    /// Record the outcome of the Windows watchdog's periodic elevation check.
    pub fn set_elevated_window_focused(&self, focused: bool) {
        self.elevated_window_focused.store(focused, Ordering::Relaxed);
    }

    pub fn set_bound_shortcuts(&self, shortcuts: Vec<BoundShortcut>) {
        if let Ok(mut s) = self.bound_shortcuts.lock() {
            *s = shortcuts;
        }
    }

    /// What was bound for the shortcuts held only while VoxCtrl needs them.
    pub fn set_transient_shortcuts(&self, shortcuts: Vec<BoundShortcut>) {
        if let Ok(mut s) = self.transient_shortcuts.lock() {
            *s = shortcuts;
        }
    }

    /// A backend that was running has stopped and cannot recover on its own.
    pub fn set_backend_failed(&self, reason: String) {
        self.set_backend(Backend::None);
        self.set_portal_error(reason);
        self.set_bound_shortcuts(Vec::new());
    }

    pub fn set_keyboards_open(&self, n: usize) {
        self.keyboards_open.store(n, Ordering::Relaxed);
    }

    pub fn record_scan(&self, total: usize, denied: usize) {
        self.devices_total.store(total, Ordering::Relaxed);
        self.devices_denied.store(denied, Ordering::Relaxed);
        self.scanned.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_platform_never_reports_a_problem() {
        let h = ListenerHealth::default();
        h.record_scan(0, 0);
        assert!(h.is_active(), "platforms without a listener must not warn");
        assert!(!h.permission_blocked());
    }

    #[test]
    fn the_portal_backend_is_active_without_reading_any_device() {
        let h = ListenerHealth::default();
        h.set_supported(true);
        h.set_backend(Backend::Portal);
        h.record_scan(6, 6); // every device denied — and it does not matter

        assert!(h.is_active());
        assert!(h.is_private());
        assert!(!h.permission_blocked(), "the portal needs no device permissions, so nothing is blocked");
    }

    #[test]
    fn no_portal_and_no_readable_keyboard_is_a_permission_problem() {
        let h = ListenerHealth::default();
        h.set_supported(true);
        h.set_portal_error("no such interface".to_string());
        h.set_backend(Backend::None);
        h.record_scan(6, 6);
        h.set_keyboards_open(0);

        assert!(!h.is_active());
        assert!(!h.is_private());
        assert!(h.permission_blocked());
    }

    #[test]
    fn the_evdev_fallback_is_active_but_not_private() {
        let h = ListenerHealth::default();
        h.set_supported(true);
        h.set_portal_error("no such interface".to_string());
        h.set_backend(Backend::Evdev);
        h.record_scan(6, 2);
        h.set_keyboards_open(1);

        assert!(h.is_active());
        assert!(!h.is_private(), "reading evdev means seeing every keystroke");
        assert!(!h.permission_blocked());
    }

    #[test]
    fn a_machine_with_no_input_devices_is_not_a_permission_problem() {
        // Headless CI or a VM is broken in a different way; telling the user to
        // fix permissions would be wrong.
        let h = ListenerHealth::default();
        h.set_supported(true);
        h.set_backend(Backend::None);
        h.record_scan(0, 0);
        assert!(!h.permission_blocked());
    }

    #[test]
    fn nothing_is_reported_before_a_backend_is_chosen() {
        let h = ListenerHealth::default();
        h.set_supported(true);
        assert_eq!(h.backend(), Backend::Starting);
        assert!(h.is_active(), "startup must not flash a failure");
        assert!(!h.permission_blocked());
    }

    #[test]
    fn a_refused_portal_is_distinguished_from_a_missing_one() {
        // "Your desktop has no shortcuts portal" and "your desktop refused us"
        // need different advice, so they cannot collapse into one state.
        let h = ListenerHealth::default();
        h.set_supported(true);
        h.set_portal_error("An app id is required".to_string());
        h.set_portal_refused(true);
        h.set_backend(Backend::None);

        assert!(h.portal_refused());
        assert!(!h.is_active());

        let missing = ListenerHealth::default();
        missing.set_supported(true);
        missing.set_portal_error("no such interface".to_string());
        missing.set_backend(Backend::None);
        assert!(!missing.portal_refused());
    }

    #[test]
    fn registering_the_dictation_shortcuts_again_keeps_the_stop_key_listed() {
        let h = ListenerHealth::default();
        let bound = |id: &str| BoundShortcut {
            binding_ids: vec![id.into()],
            requested: None,
            trigger_description: String::new(),
            bound: true,
        };
        let listed = |h: &ListenerHealth| -> Vec<String> {
            h.bound_shortcuts().into_iter().flat_map(|s| s.binding_ids).collect()
        };
        h.set_bound_shortcuts(vec![bound("dictate")]);
        h.set_transient_shortcuts(vec![bound("stop")]);
        h.set_bound_shortcuts(vec![bound("dictate"), bound("agent")]);
        assert_eq!(listed(&h), ["dictate", "agent", "stop"]);

        h.set_transient_shortcuts(Vec::new());
        assert_eq!(listed(&h), ["dictate", "agent"]);
    }

    #[test]
    fn a_lost_portal_session_stops_reporting_as_active() {
        let h = ListenerHealth::default();
        h.set_supported(true);
        h.set_backend(Backend::Portal);
        h.set_bound_shortcuts(vec![BoundShortcut {
            binding_ids: vec!["a".into()],
            requested: Some("LOGO+space".into()),
            trigger_description: "Meta+Space".into(),
            bound: true,
        }]);
        assert!(h.is_active());

        h.set_backend_failed("the portal session ended".to_string());
        assert!(!h.is_active());
        assert!(h.bound_shortcuts().is_empty());
    }

    #[test]
    fn the_x11_backend_is_active_and_serves_every_gesture() {
        let h = ListenerHealth::default();
        h.set_supported(true);
        h.set_portal_error("no such interface".to_string());
        h.set_backend(Backend::X11);

        assert!(h.is_active());
        assert!(!h.is_private(), "raw X11 key events are every keystroke");
        assert!(!h.permission_blocked(), "X11 raw events need no device permission, so nothing is blocked");
        assert_eq!(h.gestures().len(), 4);
        assert!(h.backend().sees_raw_keys());
    }

    #[test]
    fn a_press_only_backend_advertises_toggle_and_nothing_else() {
        // A Cinnamon custom shortcut runs a command on key-down and reports no
        // release: a hold has no end and a tap cannot be told from a hold. The
        // settings UI offers exactly what this returns, so getting it wrong
        // means offering a gesture that silently does nothing.
        let h = ListenerHealth::default();
        h.set_supported(true);
        h.set_backend(Backend::MintDbus);

        assert_eq!(h.gestures(), &[GestureType::Toggle]);
        assert!(h.is_active());
        assert!(h.is_private(), "the desktop holds the grab, VoxCtrl reads nothing");
        assert!(!h.backend().sees_raw_keys(), "a bare modifier cannot be registered as a desktop accelerator");
    }

    #[test]
    fn a_backend_that_watches_keys_itself_never_hides_a_gesture() {
        // Hiding a style on these would take away something that works.
        for backend in [Backend::X11, Backend::Evdev, Backend::WindowsHook, Backend::Portal] {
            assert_eq!(backend.gestures().len(), 4, "{backend:?} lost a gesture");
        }
    }

    #[test]
    fn every_backend_either_sees_keys_or_is_private() {
        // The invariant that `is_private()` exists to express: a backend either
        // reads raw keystrokes or it is handed whole shortcuts, never both and
        // never neither. `WindowsHook` was once in both sets at once, so the
        // Hotkeys tab showed a padlock and "VoxCtrl does not read your
        // keyboard" over a hook that is called for every key on the machine.
        // Deciding a new backend's privacy is now a choice this test forces.
        for backend in [Backend::Portal, Backend::X11, Backend::MintDbus, Backend::Evdev, Backend::WindowsHook] {
            let h = ListenerHealth::default();
            h.set_supported(true);
            h.set_backend(backend);
            assert_eq!(
                backend.sees_raw_keys(),
                !h.is_private(),
                "{backend:?} claims to both read every key and read none"
            );
        }
    }

    #[test]
    fn the_windows_hook_is_not_private() {
        // Pinned separately from the invariant above so that flipping it back
        // fails with a message that says what is wrong rather than only that
        // two sets disagree.
        let h = ListenerHealth::default();
        h.set_supported(true);
        h.set_backend(Backend::WindowsHook);

        assert!(h.is_active());
        assert!(!h.is_private(), "a WH_KEYBOARD_LL hook is called for every keystroke on the machine");
        assert!(h.backend().sees_raw_keys());
    }

    #[test]
    fn an_elevated_foreground_window_blinds_the_windows_hook() {
        // UIPI, not a failure: the hook stays installed and healthy, but
        // Windows never delivers it a key while a more-privileged window has
        // focus. Nothing else here would ever notice that on its own.
        let h = ListenerHealth::default();
        h.set_supported(true);
        h.set_backend(Backend::WindowsHook);
        assert!(h.is_active(), "no elevated window yet, so shortcuts should fire");

        h.set_elevated_window_focused(true);
        assert!(!h.is_active(), "an elevated foreground window must stop reporting active");

        h.set_elevated_window_focused(false);
        assert!(h.is_active(), "clearing the flag once focus moves back must restore active");
    }

    #[test]
    fn an_undecided_or_broken_backend_still_offers_every_gesture() {
        // Neither is a verdict about what this machine can do, and an empty
        // gesture list would leave the settings UI with nothing to show.
        for backend in [Backend::Starting, Backend::None] {
            assert_eq!(backend.gestures().len(), 4, "{backend:?} narrowed the choices");
        }
    }
}
