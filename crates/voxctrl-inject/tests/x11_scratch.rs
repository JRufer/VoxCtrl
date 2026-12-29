//! "Scratch that" end to end on a private X server: a stand-in text field that
//! pastes, selects, copies and deletes on the usual keys.

#![cfg(target_os = "linux")]

use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use voxctrl_inject::{inject_dictation, replace_selection, scratch_last, selected_text, Scratched, Selected};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{COPY_DEPTH_FROM_PARENT, CURRENT_TIME};

struct Xvfb(Child);

impl Xvfb {
    fn start() -> Option<Self> {
        let display = format!(":{}", 900 + (std::process::id() % 90));
        let child = Command::new("Xvfb")
            .args([&display, "-screen", "0", "64x64x24", "-nolisten", "tcp", "-noreset"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let server = Xvfb(child);
        std::env::set_var("DISPLAY", &display);
        std::env::remove_var("WAYLAND_DISPLAY");
        for _ in 0..100 {
            if RustConnection::connect(None).is_ok() {
                return Some(server);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }
}

impl Drop for Xvfb {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The text, with the cursor always at its end, and how much of the end is
/// selected.
#[derive(Default)]
struct Field {
    text: Vec<char>,
    selected: usize,
    copies: usize,
}

type Shared = Arc<Mutex<Field>>;

fn atom(conn: &RustConnection, name: &str) -> u32 {
    conn.intern_atom(false, name.as_bytes()).unwrap().reply().unwrap().atom
}

/// A focused window of `class` holding a text field.
fn spawn_field(class: &str) -> Shared {
    let field = Shared::default();
    let shared = field.clone();
    let class = format!("{class}\0{class}\0");
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (conn, screen) = RustConnection::connect(None).unwrap();
        let root = conn.setup().roots[screen].root;
        let win = conn.generate_id().unwrap();
        let events = CreateWindowAux::new().event_mask(EventMask::KEY_PRESS);
        conn.create_window(COPY_DEPTH_FROM_PARENT, win, root, 0, 0, 32, 32, 0, WindowClass::INPUT_OUTPUT, 0, &events)
            .unwrap();
        conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, class.as_bytes()).unwrap();
        conn.map_window(win).unwrap();
        conn.set_input_focus(InputFocus::POINTER_ROOT, win, CURRENT_TIME).unwrap();
        let active = atom(&conn, "_NET_ACTIVE_WINDOW");
        conn.change_property32(PropMode::REPLACE, root, active, AtomEnum::WINDOW, &[win]).unwrap();
        let (clip, utf8, targets, prop) =
            (atom(&conn, "CLIPBOARD"), atom(&conn, "UTF8_STRING"), atom(&conn, "TARGETS"), atom(&conn, "FIELD"));
        let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
        let keymap = conn.get_keyboard_mapping(min, max - min + 1).unwrap().reply().unwrap();
        let keysym = |code: u8| keymap.keysyms[(code - min) as usize * keymap.keysyms_per_keycode as usize];
        ready_tx.send(()).unwrap();

        let mut copied = String::new();
        while let Ok(event) = conn.wait_for_event() {
            let mut field = shared.lock().unwrap();
            match event {
                Event::KeyPress(k) => {
                    let held = |mask: KeyButMask| u16::from(k.state) & u16::from(mask) != 0;
                    match keysym(k.detail) {
                        // v: paste
                        0x76 if held(KeyButMask::CONTROL) => {
                            conn.convert_selection(win, clip, utf8, prop, CURRENT_TIME).unwrap();
                        }
                        // Left
                        0xff51 if held(KeyButMask::SHIFT) => {
                            field.selected = (field.selected + 1).min(field.text.len())
                        }
                        // Right
                        0xff53 => field.selected = 0,
                        // Insert: copy
                        0xff63 if held(KeyButMask::CONTROL) && field.selected > 0 => {
                            copied = field.text[field.text.len() - field.selected..].iter().collect();
                            field.copies += 1;
                            conn.set_selection_owner(win, clip, CURRENT_TIME).unwrap();
                        }
                        // BackSpace
                        0xff08 => {
                            let left = field.text.len().saturating_sub(field.selected.max(1));
                            field.text.truncate(left);
                            field.selected = 0;
                        }
                        _ => {}
                    }
                }
                Event::SelectionNotify(e) if e.property != 0 => {
                    let got = conn.get_property(true, win, prop, AtomEnum::ANY, 0, 1 << 16).unwrap().reply().unwrap();
                    let kept = field.text.len() - field.selected;
                    field.text.truncate(kept);
                    field.selected = 0;
                    field.text.extend(String::from_utf8_lossy(&got.value).chars());
                }
                Event::SelectionRequest(r) => {
                    if r.target == targets {
                        conn.change_property32(
                            PropMode::REPLACE,
                            r.requestor,
                            r.property,
                            AtomEnum::ATOM,
                            &[targets, utf8],
                        )
                        .unwrap();
                    } else {
                        conn.change_property8(PropMode::REPLACE, r.requestor, r.property, utf8, copied.as_bytes())
                            .unwrap();
                    }
                    let done = SelectionNotifyEvent {
                        response_type: SELECTION_NOTIFY_EVENT,
                        sequence: 0,
                        time: r.time,
                        requestor: r.requestor,
                        selection: r.selection,
                        target: r.target,
                        property: r.property,
                    };
                    conn.send_event(false, r.requestor, EventMask::NO_EVENT, done).unwrap();
                }
                _ => {}
            }
            conn.flush().unwrap();
        }
    });
    ready_rx.recv().unwrap();
    field
}

/// The field's text once it is `wanted`, or whatever it is after a while.
fn text_becoming(field: &Shared, wanted: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let now: String = field.lock().unwrap().text.iter().collect();
        if now == wanted || Instant::now() > deadline {
            return now;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// One test, because the display, the clipboard and the remembered dictations
/// all belong to the process.
#[tokio::test]
async fn a_dictation_is_taken_back_only_while_it_is_still_there() {
    let Some(_x) = Xvfb::start() else {
        eprintln!("Xvfb not available; skipping");
        return;
    };
    voxctrl_inject::set_paste_mode(true);
    voxctrl_inject::set_paste_shortcut("ctrl+v");

    let field = spawn_field("editor");
    field.lock().unwrap().text = "Dear Ann, ".chars().collect();
    assert!(matches!(scratch_last().await.unwrap(), Scratched::Kept(_)), "nothing was dictated");

    let _users = voxctrl_clipboard::set_text("the user's own copy").unwrap();
    inject_dictation("See you at six. ").await.unwrap();
    inject_dictation("Naïve “quotes” 👩‍💻é. ").await.unwrap();
    inject_dictation("ok").await.unwrap();
    let all = "Dear Ann, See you at six. Naïve “quotes” 👩‍💻é. ok";
    assert_eq!(text_becoming(&field, all), all);

    // Shorter than the first look, so it goes in one step.
    assert_eq!(scratch_last().await.unwrap(), Scratched::Removed);
    let two = "Dear Ann, See you at six. Naïve “quotes” 👩‍💻é. ";
    assert_eq!(text_becoming(&field, two), two);

    // This field moves by code point, not by what looks like one character, so
    // the selection comes out short of the emoji: not the same, not deleted.
    assert!(matches!(scratch_last().await.unwrap(), Scratched::Kept(_)));
    assert_eq!(text_becoming(&field, two), two);
    assert_eq!(field.lock().unwrap().selected, 0, "the selection is let go");
    assert_eq!(voxctrl_clipboard::current_text().as_deref(), Some("the user's own copy"));

    // A long one, in more than one batch of keys.
    let long = "a long dictation that goes on ".repeat(12);
    inject_dictation(&long).await.unwrap();
    assert_eq!(text_becoming(&field, &format!("{two}{long}")), format!("{two}{long}"));
    assert_eq!(scratch_last().await.unwrap(), Scratched::Removed);
    assert_eq!(text_becoming(&field, two), two);
    assert_eq!(voxctrl_clipboard::current_text().as_deref(), Some("the user's own copy"));

    // Typed something since: only the first few characters are looked at.
    inject_dictation("Bring the keys. ").await.unwrap();
    let typed = format!("{two}Bring the keys. Thanks");
    text_becoming(&field, &format!("{two}Bring the keys. "));
    field.lock().unwrap().text.extend("Thanks".chars());
    let copies = field.lock().unwrap().copies;
    assert!(matches!(scratch_last().await.unwrap(), Scratched::Kept(_)));
    assert_eq!(text_becoming(&field, &typed), typed);
    assert_eq!(field.lock().unwrap().copies, copies + 1);

    // Selected text: read, replaced while it is still selected, and put back.
    assert_eq!(selected_text().await.unwrap(), Selected::Nothing);
    field.lock().unwrap().selected = "Thanks".len();
    assert_eq!(selected_text().await.unwrap(), Selected::Text("Thanks".into()));
    assert!(!replace_selection("Something else", "Cheers").await.unwrap());
    assert_eq!(text_becoming(&field, &typed), typed);
    assert!(replace_selection("Thanks", "Many thanks").await.unwrap());
    let edited = format!("{two}Bring the keys. Many thanks");
    assert_eq!(text_becoming(&field, &edited), edited);
    assert_eq!(scratch_last().await.unwrap(), Scratched::Removed);
    assert_eq!(text_becoming(&field, &typed), typed);
    assert_eq!(voxctrl_clipboard::current_text().as_deref(), Some("the user's own copy"));

    // Another window: not a key is pressed.
    let terminal = spawn_field("xterm");
    terminal.lock().unwrap().text = "$ ".chars().collect();
    assert!(matches!(scratch_last().await.unwrap(), Scratched::Kept(_)));
    assert_eq!(text_becoming(&terminal, "$ "), "$ ");

    terminal.lock().unwrap().selected = 2;
    assert!(matches!(selected_text().await.unwrap(), Selected::Unavailable(_)));
    terminal.lock().unwrap().selected = 0;

    // A terminal is backspaced without a look.
    inject_dictation("list the files ").await.unwrap();
    assert_eq!(text_becoming(&terminal, "$ list the files "), "$ list the files ");
    assert_eq!(scratch_last().await.unwrap(), Scratched::Removed);
    assert_eq!(text_becoming(&terminal, "$ "), "$ ");
    assert_eq!(terminal.lock().unwrap().copies, 0);
}
