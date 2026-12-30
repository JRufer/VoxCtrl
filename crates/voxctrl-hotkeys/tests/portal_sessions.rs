//! What happens to the shortcuts when VoxCtrl's portal sessions come and go,
//! against a stand-in portal that behaves as KDE's does:
//!
//! - a shortcut is on or off by application and id, whichever session asked
//!   for it, so closing a session switches off every id it had bound even when
//!   a newer session has bound the same one;
//! - a press is reported on every session the application has open.

#![cfg(target_os = "linux")]

use std::collections::{HashMap, HashSet};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use voxctrl_hotkeys::{Backend, GestureKind, ListenerHealth};
use voxctrl_routing::{GestureType, HotkeyBinding, TTS_STOP_BINDING_ID};
use zbus5::zvariant::{ObjectPath, OwnedValue, Value};
use zbus5::{interface, message::Header};

// The `#[interface]` macro writes its paths as `zbus::...`; this crate is
// pulled in under another name (it must not clash with the workspace's zbus 4).
#[allow(unused_imports)]
mod zbus {
    pub use zbus5::*;
}

const DESKTOP: &str = "/org/freedesktop/portal/desktop";

#[derive(Default)]
struct Desktop {
    /// Open sessions, oldest first, with the shortcut ids each one bound.
    sessions: Vec<(String, Vec<String>)>,
    /// Ids the desktop currently grabs keys for.
    active: HashSet<String>,
    /// How many of the next sessions to refuse, as a portal that is restarting does.
    refuse: usize,
}

type Shared = Arc<Mutex<Desktop>>;

struct Portal(Shared);

struct Session {
    desktop: Shared,
    path: String,
}

#[interface(name = "org.freedesktop.portal.Session")]
impl Session {
    async fn close(&self, #[zbus(connection)] conn: &zbus5::Connection) {
        {
            let mut d = self.desktop.lock().unwrap();
            if let Some(i) = d.sessions.iter().position(|(p, _)| *p == self.path) {
                let (_, ids) = d.sessions.remove(i);
                for id in ids {
                    d.active.remove(&id);
                }
            }
        }
        let _ = conn.object_server().remove::<Session, _>(self.path.as_str()).await;
    }
}

fn token_of(opts: &HashMap<String, Value<'_>>, key: &str) -> String {
    match opts.get(key) {
        Some(Value::Str(s)) => s.to_string(),
        _ => "t".into(),
    }
}

fn child(kind: &str, hdr: &Header<'_>, token: &str) -> String {
    let who = hdr.sender().map(|s| s.as_str().trim_start_matches(':').replace('.', "_")).unwrap_or_default();
    format!("{DESKTOP}/{kind}/{who}/{token}")
}

/// Deliver a request's outcome after its method reply, as the real portal does.
fn respond(conn: &zbus5::Connection, request: String, results: HashMap<String, OwnedValue>) {
    let conn = conn.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        let _ = zbus5::block_on(conn.emit_signal(
            None::<&str>,
            request,
            "org.freedesktop.portal.Request",
            "Response",
            &(0u32, results),
        ));
    });
}

#[interface(name = "org.freedesktop.portal.GlobalShortcuts")]
impl Portal {
    #[zbus(property)]
    fn version(&self) -> u32 {
        1
    }

    async fn create_session(
        &self,
        options: HashMap<String, Value<'_>>,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &zbus5::Connection,
    ) -> zbus5::fdo::Result<ObjectPath<'static>> {
        {
            let mut d = self.0.lock().unwrap();
            if d.refuse > 0 {
                d.refuse -= 1;
                return Err(zbus5::fdo::Error::Failed("not now".into()));
            }
        }
        let request = child("request", &hdr, &token_of(&options, "handle_token"));
        let session = child("session", &hdr, &token_of(&options, "session_handle_token"));
        self.0.lock().unwrap().sessions.push((session.clone(), Vec::new()));
        conn.object_server().at(session.as_str(), Session { desktop: self.0.clone(), path: session.clone() }).await?;
        let results = HashMap::from([("session_handle".to_string(), Value::from(session).try_into().unwrap())]);
        respond(conn, request.clone(), results);
        Ok(ObjectPath::try_from(request).unwrap())
    }

    async fn bind_shortcuts(
        &self,
        session: ObjectPath<'_>,
        shortcuts: Vec<(String, HashMap<String, Value<'_>>)>,
        _parent: &str,
        options: HashMap<String, Value<'_>>,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &zbus5::Connection,
    ) -> zbus5::fdo::Result<ObjectPath<'static>> {
        let request = child("request", &hdr, &token_of(&options, "handle_token"));
        let ids: Vec<String> = shortcuts.into_iter().map(|(id, _)| id).collect();
        {
            let mut d = self.0.lock().unwrap();
            d.active.extend(ids.iter().cloned());
            if let Some((_, bound)) = d.sessions.iter_mut().find(|(p, _)| p == session.as_str()) {
                *bound = ids;
            }
        }
        respond(conn, request.clone(), HashMap::new());
        Ok(ObjectPath::try_from(request).unwrap())
    }
}

struct Bus(Child);

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn binding(id: &str, label: &str, keys: &[&str], gesture: GestureType) -> HotkeyBinding {
    HotkeyBinding {
        id: id.to_string(),
        label: label.to_string(),
        keys: keys.iter().map(|k| k.to_string()).collect(),
        gesture,
        target_id: "t".to_string(),
        target_ids: vec!["t".to_string()],
        tap_ms: 300,
        hold_threshold_ms: 0,
        disabled: false,
        openai_enabled: Some(false),
        openai_model: None,
        openai_mode: None,
        openai_prompt: None,
        openai_system_prompt: None,
        s1_mini_enabled: None,
    }
}

const TOGGLE: &str = "voxctrl_key_leftctrl_key_space";
const HOLD: &str = "voxctrl_key_leftmeta_key_space";

/// Press and release a shortcut, and return what the gesture engine made of it.
async fn press(
    conn: &zbus5::Connection,
    desktop: &Shared,
    rx: &mut voxctrl_hotkeys::GestureReceiver,
    id: &str,
) -> Vec<GestureKind> {
    for signal in ["Activated", "Deactivated"] {
        let to: Vec<String> = {
            let d = desktop.lock().unwrap();
            if !d.active.contains(id) {
                return Vec::new();
            }
            d.sessions.iter().map(|(p, _)| p.clone()).collect()
        };
        for session in to {
            let body = (ObjectPath::try_from(session).unwrap(), id, 0u64, HashMap::<String, Value<'_>>::new());
            conn.emit_signal(None::<&str>, DESKTOP, "org.freedesktop.portal.GlobalShortcuts", signal, &body)
                .await
                .unwrap();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let mut got = Vec::new();
    while let Ok(event) = rx.try_recv() {
        got.push(event.kind);
    }
    got
}

#[tokio::test(flavor = "multi_thread")]
async fn shortcuts_keep_working_as_sessions_come_and_go() {
    use std::io::{BufRead, BufReader};
    let Ok(mut daemon) = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        eprintln!("dbus-daemon not available; skipping");
        return;
    };
    let mut address = String::new();
    BufReader::new(daemon.stdout.take().unwrap()).read_line(&mut address).unwrap();
    let _bus = Bus(daemon);
    let address = address.trim().to_string();
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &address);
    // The backend tidies ~/.config/kglobalshortcutsrc; keep it off the real one.
    std::env::set_var("HOME", std::env::temp_dir().join("voxctrl-no-such-home"));

    let desktop = Shared::default();
    let conn = zbus5::connection::Builder::address(address.as_str())
        .unwrap()
        .name("org.freedesktop.portal.Desktop")
        .unwrap()
        .serve_at(DESKTOP, Portal(desktop.clone()))
        .unwrap()
        .build()
        .await
        .unwrap();

    let hold = binding("hold", "Dictate", &["KEY_LEFTMETA", "KEY_SPACE"], GestureType::Hold);
    let toggle = |label| binding("toggle", label, &["KEY_LEFTCTRL", "KEY_SPACE"], GestureType::Toggle);

    let (tx, mut rx) = voxctrl_hotkeys::channel();
    let health = Arc::new(ListenerHealth::default());
    let listener = voxctrl_hotkeys::start_listener(vec![hold.clone()], tx, None, health.clone());
    for _ in 0..100 {
        if health.backend() == Backend::Portal {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(health.backend(), Backend::Portal, "{health:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;

    let whole = vec![GestureKind::Start, GestureKind::Stop];
    assert_eq!(press(&conn, &desktop, &mut rx, HOLD).await, whole);

    // A second shortcut is added. The first one did not change and must live.
    let reload = |b: Vec<HotkeyBinding>| {
        listener.reloader_tx.send(b).unwrap();
        tokio::time::sleep(Duration::from_millis(1000))
    };
    reload(vec![toggle("Tap to talk"), hold.clone()]).await;
    assert_eq!(press(&conn, &desktop, &mut rx, HOLD).await, whole, "the shortcut that was not edited died");
    assert_eq!(press(&conn, &desktop, &mut rx, TOGGLE).await, [GestureKind::Start]);
    assert_eq!(press(&conn, &desktop, &mut rx, TOGGLE).await, [GestureKind::Stop]);

    // Only a name changes, so both shortcuts are in the old and the new set.
    reload(vec![toggle("Dictate"), hold.clone()]).await;
    assert_eq!(press(&conn, &desktop, &mut rx, HOLD).await, whole, "renaming a shortcut killed them");
    assert_eq!(press(&conn, &desktop, &mut rx, TOGGLE).await, [GestureKind::Start]);
    assert_eq!(press(&conn, &desktop, &mut rx, TOGGLE).await, [GestureKind::Stop]);

    // While VoxCtrl speaks it holds a second session for the stop key.
    let stop = binding(TTS_STOP_BINDING_ID, "Stop", &["KEY_ESC"], GestureType::Hold);
    reload(vec![toggle("Dictate"), hold.clone(), stop.clone()]).await;
    assert_eq!(desktop.lock().unwrap().sessions.len(), 2);
    let listed = || health.bound_shortcuts().iter().map(|s| s.binding_ids[0].clone()).collect::<Vec<_>>();
    assert_eq!(listed(), ["toggle", "hold", TTS_STOP_BINDING_ID]);
    assert_eq!(press(&conn, &desktop, &mut rx, TOGGLE).await, [GestureKind::Start], "one press counted twice");
    assert_eq!(press(&conn, &desktop, &mut rx, TOGGLE).await, [GestureKind::Stop]);
    assert_eq!(press(&conn, &desktop, &mut rx, "voxctrl_key_esc").await, whole);

    // The dictation shortcuts are registered again meanwhile.
    reload(vec![toggle("Dictate now"), hold.clone(), stop]).await;
    assert_eq!(listed(), ["toggle", "hold", TTS_STOP_BINDING_ID], "the stop key is held but no longer listed");

    reload(vec![toggle("Dictate"), hold.clone()]).await;
    assert_eq!(listed(), ["toggle", "hold"]);
    assert_eq!(desktop.lock().unwrap().sessions.len(), 1);
    assert_eq!(press(&conn, &desktop, &mut rx, HOLD).await, whole);

    // The portal refuses for a while, in the middle of an edit. VoxCtrl says so
    // and gets the shortcuts back by itself once the portal answers.
    desktop.lock().unwrap().refuse = 3;
    reload(vec![toggle("Talk"), hold.clone()]).await;
    let until = async |wanted: Backend| {
        for _ in 0..160 {
            if health.backend() == wanted {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("never became {wanted:?}: {health:?}");
    };
    until(Backend::None).await;
    until(Backend::Portal).await;
    assert_eq!(desktop.lock().unwrap().refuse, 0);
    assert_eq!(press(&conn, &desktop, &mut rx, HOLD).await, whole);

    // "Approve shortcuts" replaces the listener: the old one ends, and does not
    // report its own end as the state of the new one.
    drop(listener);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(health.backend(), Backend::Portal, "{health:?}");
}
