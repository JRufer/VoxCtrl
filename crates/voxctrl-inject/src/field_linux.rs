//! The text field that has keyboard focus, through the accessibility bus
//! (AT-SPI): what is in it, where the cursor is, and putting a rewrite in.
//!
//! AT-SPI is how screen readers see other apps' widgets, on X11 and Wayland
//! alike. VoxCtrl finds the active window, the focused object in it, and
//! reads that object's text. It never sends a keystroke to read anything.
//! Apps expose their widgets only while accessibility is switched on
//! (`org.a11y.Status.IsEnabled`), which [`enable`] does; Qt and GTK 4 apps
//! notice at once, Firefox and Chromium-based apps at their next start.
//! See docs/agents.md, "The text field".

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use tracing::debug;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::Connection;
use zbus5 as zbus;

const REGISTRY: &str = "org.a11y.atspi.Registry";
const ROOT: &str = "/org/a11y/atspi/accessible/root";
const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const TEXT: &str = "org.a11y.atspi.Text";
const EDITABLE_TEXT: &str = "org.a11y.atspi.EditableText";
const COLLECTION: &str = "org.a11y.atspi.Collection";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

// AtspiStateType bits.
const STATE_ACTIVE: u32 = 1;
const STATE_DEFUNCT: u32 = 6;
const STATE_EDITABLE: u32 = 7;
const STATE_FOCUSED: u32 = 12;
const STATE_SHOWING: u32 = 25;
// AtspiRole.
const ROLE_PASSWORD_TEXT: u32 = 40;

/// One call to an app that does not answer in this time is given up on, so
/// a hung app cannot hold up the agent.
const CALL_TIMEOUT: Duration = Duration::from_millis(400);
/// Objects looked at, at most, when an app cannot be searched for its focus.
const WALK_LIMIT: usize = 4000;

/// An object on the accessibility bus: the app's bus name and its path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handle {
    bus: String,
    path: OwnedObjectPath,
}

impl Handle {
    /// An object no app has.
    pub fn detached() -> Self {
        Self { bus: String::new(), path: OwnedObjectPath::try_from("/").expect("a valid path") }
    }
}

/// Switch accessibility on for this session, if it is off, so apps expose
/// their text fields. Done once; later calls do nothing.
pub async fn enable() {
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Err(e) = try_enable().await {
        debug!("accessibility could not be switched on: {e:#}");
    }
}

async fn try_enable() -> Result<()> {
    let session = Connection::session().await?;
    let reply = timed(session.call_method(
        Some("org.a11y.Bus"),
        "/org/a11y/bus",
        Some(PROPERTIES),
        "Get",
        &("org.a11y.Status", "IsEnabled"),
    ))
    .await?;
    let on: OwnedValue = reply.body().deserialize()?;
    if bool::try_from(&*on).unwrap_or(false) {
        return Ok(());
    }
    timed(session.call_method(
        Some("org.a11y.Bus"),
        "/org/a11y/bus",
        Some(PROPERTIES),
        "Set",
        &("org.a11y.Status", "IsEnabled", Value::from(true)),
    ))
    .await?;
    tracing::info!("Switched accessibility on, so the agent can read the focused text field");
    Ok(())
}

async fn timed<T>(call: impl std::future::Future<Output = zbus::Result<T>>) -> Result<T> {
    tokio::time::timeout(CALL_TIMEOUT, call).await.map_err(|_| anyhow!("no answer in time"))?.map_err(Into::into)
}

async fn a11y_bus() -> Result<Connection> {
    let session = Connection::session().await?;
    let reply =
        timed(session.call_method(Some("org.a11y.Bus"), "/org/a11y/bus", Some("org.a11y.Bus"), "GetAddress", &()))
            .await
            .context("no accessibility bus")?;
    let address: String = reply.body().deserialize()?;
    Ok(zbus::connection::Builder::address(address.as_str())?.build().await?)
}

async fn call<B, R>(conn: &Connection, obj: &Handle, iface: &str, method: &str, body: &B) -> Result<R>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
    R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    let reply = timed(conn.call_method(Some(obj.bus.as_str()), obj.path.as_str(), Some(iface), method, body)).await?;
    Ok(reply.body().deserialize()?)
}

async fn property<R>(conn: &Connection, obj: &Handle, iface: &str, name: &str) -> Result<R>
where
    R: TryFrom<OwnedValue, Error = zbus::zvariant::Error>,
{
    let value: OwnedValue = call(conn, obj, PROPERTIES, "Get", &(iface, name)).await?;
    Ok(R::try_from(value)?)
}

async fn children(conn: &Connection, obj: &Handle) -> Result<Vec<Handle>> {
    let list: Vec<(String, OwnedObjectPath)> = call(conn, obj, ACCESSIBLE, "GetChildren", &()).await?;
    Ok(list.into_iter().map(|(bus, path)| Handle { bus, path }).collect())
}

async fn states(conn: &Connection, obj: &Handle) -> Result<u64> {
    let words: Vec<u32> = call(conn, obj, ACCESSIBLE, "GetState", &()).await?;
    Ok(words.iter().take(2).enumerate().fold(0u64, |acc, (i, w)| acc | (u64::from(*w) << (32 * i))))
}

fn has(states: u64, bit: u32) -> bool {
    states & (1u64 << bit) != 0
}

/// The top-level windows that are active: normally exactly one.
async fn active_windows(conn: &Connection) -> Result<Vec<Handle>> {
    let root = Handle { bus: REGISTRY.into(), path: OwnedObjectPath::try_from(ROOT)? };
    let mut active = Vec::new();
    for app in children(conn, &root).await? {
        let Ok(windows) = children(conn, &app).await else { continue };
        for window in windows {
            if states(conn, &window).await.is_ok_and(|s| has(s, STATE_ACTIVE)) {
                active.push(window);
            }
        }
    }
    Ok(active)
}

/// The focused object under `window`: asked of the app when it can search
/// itself (GTK, Firefox, Chromium), otherwise found by walking what is shown.
async fn focused_in(conn: &Connection, window: &Handle) -> Option<Handle> {
    // A MatchRule: states FOCUSED (match all), no attributes, roles or
    // interfaces, not inverted.
    let rule = (
        vec![1i32 << STATE_FOCUSED, 0i32],
        1i32,
        HashMap::<String, String>::new(),
        0i32,
        Vec::<i32>::new(),
        0i32,
        Vec::<String>::new(),
        0i32,
        false,
    );
    let matches: Result<Vec<(String, OwnedObjectPath)>> =
        call(conn, window, COLLECTION, "GetMatches", &(rule, 1u32, 1i32, true)).await;
    if let Ok(list) = matches {
        if let Some((bus, path)) = list.into_iter().next() {
            return Some(Handle { bus, path });
        }
    }
    let mut queue = VecDeque::from([window.clone()]);
    let mut seen = 0;
    while let Some(obj) = queue.pop_front() {
        seen += 1;
        if seen > WALK_LIMIT {
            debug!("gave up looking for the focused object after {WALK_LIMIT} objects");
            return None;
        }
        let Ok(s) = states(conn, &obj).await else { continue };
        if has(s, STATE_FOCUSED) && &obj != window {
            return Some(obj);
        }
        if obj != *window && !has(s, STATE_SHOWING) {
            continue;
        }
        if let Ok(kids) = children(conn, &obj).await {
            queue.extend(kids);
        }
    }
    None
}

/// What the focused field holds: its text, the cursor in characters, and the
/// object, for [`replace`]. `None` when nothing focused is an editable text
/// field, it is a password field, or accessibility is off.
pub async fn read() -> Option<(String, usize, Handle)> {
    enable().await;
    match try_read().await {
        Ok(found) => found,
        Err(e) => {
            debug!("the focused field could not be read: {e:#}");
            None
        }
    }
}

async fn try_read() -> Result<Option<(String, usize, Handle)>> {
    let conn = a11y_bus().await?;
    for window in active_windows(&conn).await? {
        let Some(obj) = focused_in(&conn, &window).await else { continue };
        let s = states(&conn, &obj).await?;
        if !has(s, STATE_EDITABLE) || has(s, STATE_DEFUNCT) {
            debug!("the focused object is not an editable text field");
            return Ok(None);
        }
        let role: u32 = call(&conn, &obj, ACCESSIBLE, "GetRole", &()).await?;
        if role == ROLE_PASSWORD_TEXT {
            return Ok(None);
        }
        let text = text_of(&conn, &obj).await?;
        let caret: i32 = property(&conn, &obj, TEXT, "CaretOffset").await.unwrap_or(-1);
        let count = text.chars().count();
        let cursor = usize::try_from(caret).map_or(count, |c| c.min(count));
        return Ok(Some((text, cursor, obj)));
    }
    Ok(None)
}

async fn text_of(conn: &Connection, obj: &Handle) -> Result<String> {
    let count: i32 = property(conn, obj, TEXT, "CharacterCount").await?;
    call(conn, obj, TEXT, "GetText", &(0i32, count.max(0))).await
}

/// Put `with` in place of the characters `start..end` of the field `obj`,
/// which must still be focused and still hold `expected`. The range is
/// selected and the text goes in the way dictation does (so the app sees an
/// ordinary paste and can undo it); an app that will not take a selection
/// has the text changed directly.
pub async fn replace(obj: &Handle, expected: &str, start: usize, end: usize, with: &str) -> Result<()> {
    let conn = a11y_bus().await?;
    let s = states(&conn, obj).await.context("the field is gone")?;
    if !has(s, STATE_FOCUSED) {
        bail!("the text field no longer has the focus");
    }
    if text_of(&conn, obj).await? != expected {
        bail!("the text changed since");
    }
    let (from, to) = (i32::try_from(start)?, i32::try_from(end)?);
    if select(&conn, obj, from, to).await {
        crate::inject_text(with).await?;
        return Ok(());
    }
    debug!("the field would not take a selection; changing its text directly");
    let done = if start == 0 && end == expected.chars().count() {
        call::<_, bool>(&conn, obj, EDITABLE_TEXT, "SetTextContents", &(with,)).await?
    } else {
        call::<_, bool>(&conn, obj, EDITABLE_TEXT, "DeleteText", &(from, to)).await?
            && call::<_, bool>(
                &conn,
                obj,
                EDITABLE_TEXT,
                "InsertText",
                &(from, with, i32::try_from(with.chars().count())?),
            )
            .await?
    };
    if !done {
        bail!("the app did not let the text be changed");
    }
    Ok(())
}

async fn select(conn: &Connection, obj: &Handle, from: i32, to: i32) -> bool {
    let count: i32 = call(conn, obj, TEXT, "GetNSelections", &()).await.unwrap_or(0);
    let set: Result<bool> = if count > 0 {
        call(conn, obj, TEXT, "SetSelection", &(0i32, from, to)).await
    } else {
        call(conn, obj, TEXT, "AddSelection", &(from, to)).await
    };
    if !set.unwrap_or(false) {
        return false;
    }
    // Some apps say yes and select nothing: check.
    let got: Result<(i32, i32)> = call(conn, obj, TEXT, "GetSelection", &(0i32,)).await;
    matches!(got, Ok((a, b)) if (a.min(b), a.max(b)) == (from, to))
}
