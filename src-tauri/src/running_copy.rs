//! Hand a second launch over to the copy of VoxCtrl that is already running.
//!
//! `tauri-plugin-single-instance` does this too, but only once Tauri is being
//! set up, which is after the shortcuts, the microphone and the sockets have
//! been started. By then the second copy had registered the same shortcuts with
//! the desktop, and exiting switched them off: KDE keeps one entry per
//! application and shortcut, whichever process asked. Opening VoxCtrl from the
//! menu while it was running therefore killed every shortcut until it was
//! restarted. So this asks first, before anything else is started. The plugin
//! stays: it is what answers here, and it settles two copies started at once.

use std::time::Duration;

/// What the plugin calls itself on the bus: the bundle identifier plus this.
const BUS_NAME: &str = "ai.voxctrl.app.SingleInstance";
const OBJECT_PATH: &str = "/ai/voxctrl/app/SingleInstance";
const INTERFACE: &str = "org.SingleInstance.DBus";

/// How long the running copy may take to open its window before this launch
/// gives up waiting for it. It exits either way.
const ANSWER_WITHIN: Duration = Duration::from_secs(5);

/// Is another copy running? If so it has been told about this launch, and the
/// caller must exit without starting anything.
pub fn hand_over() -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    // A thread of its own: the blocking D-Bus calls run a small runtime, which
    // is not allowed on a thread that is already inside one.
    let spawned = std::thread::Builder::new().name("running-copy".into()).spawn(move || {
        let running = is_running();
        let _ = tx.send(running);
        if running {
            let _ = tx.send(tell());
        }
    });
    if spawned.is_err() || !rx.recv_timeout(ANSWER_WITHIN).unwrap_or(false) {
        return false;
    }
    if !rx.recv_timeout(ANSWER_WITHIN).unwrap_or(false) {
        tracing::warn!("VoxCtrl is already running but did not answer this launch");
    }
    true
}

fn is_running() -> bool {
    let ask = || -> zbus::Result<bool> {
        let bus = zbus::blocking::Connection::session()?;
        let proxy = zbus::blocking::fdo::DBusProxy::new(&bus)?;
        Ok(proxy.name_has_owner(zbus::names::BusName::try_from(BUS_NAME)?)?)
    };
    ask().unwrap_or(false)
}

fn tell() -> bool {
    let call = || -> zbus::Result<()> {
        let bus = zbus::blocking::Connection::session()?;
        let argv: Vec<String> = std::env::args().collect();
        let cwd = std::env::current_dir().unwrap_or_default().to_string_lossy().into_owned();
        bus.call_method(Some(BUS_NAME), OBJECT_PATH, Some(INTERFACE), "ExecuteCallback", &(argv, cwd))?;
        Ok(())
    };
    call().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bus_name_is_the_one_the_plugin_takes() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let name = format!("{}.SingleInstance", conf["identifier"].as_str().unwrap());
        assert_eq!(BUS_NAME, name);
        assert_eq!(OBJECT_PATH, format!("/{}", name.replace('.', "/").replace('-', "_")));
    }
}
