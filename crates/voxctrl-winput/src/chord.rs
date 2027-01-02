//! Shortcuts the user writes down ("ctrl+shift+t"), for the Press Keys output
//! command, and the media keys the System Control command presses.

/// A key by every name the platforms know it under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChordKey {
    /// What the user writes.
    pub written: &'static str,
    /// The evdev name, as hotkey bindings are stored.
    pub name: &'static str,
    /// The Linux evdev keycode.
    pub code: u8,
    /// The X11 keysym, and its name for `wtype` and `xdotool`.
    pub keysym: (u32, &'static str),
    /// The Windows virtual key, and whether it is an extended one.
    pub vk: (u16, bool),
}

/// One key pressed with modifiers held, or a modifier pressed on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
    pub held: Vec<ChordKey>,
    pub key: ChordKey,
}

const fn k(
    written: &'static str,
    name: &'static str,
    code: u8,
    keysym: (u32, &'static str),
    vk: (u16, bool),
) -> ChordKey {
    ChordKey { written, name, code, keysym, vk }
}

const MODIFIERS: &[ChordKey] = &[
    k("ctrl", "KEY_LEFTCTRL", 29, (0xffe3, "Control_L"), (0x11, false)),
    k("shift", "KEY_LEFTSHIFT", 42, (0xffe1, "Shift_L"), (0x10, false)),
    k("alt", "KEY_LEFTALT", 56, (0xffe9, "Alt_L"), (0x12, false)),
    k("super", "KEY_LEFTMETA", 125, (0xffeb, "Super_L"), (0x5b, true)),
];

#[rustfmt::skip]
const KEYS: &[ChordKey] = &[
    k("a", "KEY_A", 30, (0x61, "a"), (0x41, false)),
    k("b", "KEY_B", 48, (0x62, "b"), (0x42, false)),
    k("c", "KEY_C", 46, (0x63, "c"), (0x43, false)),
    k("d", "KEY_D", 32, (0x64, "d"), (0x44, false)),
    k("e", "KEY_E", 18, (0x65, "e"), (0x45, false)),
    k("f", "KEY_F", 33, (0x66, "f"), (0x46, false)),
    k("g", "KEY_G", 34, (0x67, "g"), (0x47, false)),
    k("h", "KEY_H", 35, (0x68, "h"), (0x48, false)),
    k("i", "KEY_I", 23, (0x69, "i"), (0x49, false)),
    k("j", "KEY_J", 36, (0x6a, "j"), (0x4a, false)),
    k("k", "KEY_K", 37, (0x6b, "k"), (0x4b, false)),
    k("l", "KEY_L", 38, (0x6c, "l"), (0x4c, false)),
    k("m", "KEY_M", 50, (0x6d, "m"), (0x4d, false)),
    k("n", "KEY_N", 49, (0x6e, "n"), (0x4e, false)),
    k("o", "KEY_O", 24, (0x6f, "o"), (0x4f, false)),
    k("p", "KEY_P", 25, (0x70, "p"), (0x50, false)),
    k("q", "KEY_Q", 16, (0x71, "q"), (0x51, false)),
    k("r", "KEY_R", 19, (0x72, "r"), (0x52, false)),
    k("s", "KEY_S", 31, (0x73, "s"), (0x53, false)),
    k("t", "KEY_T", 20, (0x74, "t"), (0x54, false)),
    k("u", "KEY_U", 22, (0x75, "u"), (0x55, false)),
    k("v", "KEY_V", 47, (0x76, "v"), (0x56, false)),
    k("w", "KEY_W", 17, (0x77, "w"), (0x57, false)),
    k("x", "KEY_X", 45, (0x78, "x"), (0x58, false)),
    k("y", "KEY_Y", 21, (0x79, "y"), (0x59, false)),
    k("z", "KEY_Z", 44, (0x7a, "z"), (0x5a, false)),
    k("0", "KEY_0", 11, (0x30, "0"), (0x30, false)),
    k("1", "KEY_1", 2, (0x31, "1"), (0x31, false)),
    k("2", "KEY_2", 3, (0x32, "2"), (0x32, false)),
    k("3", "KEY_3", 4, (0x33, "3"), (0x33, false)),
    k("4", "KEY_4", 5, (0x34, "4"), (0x34, false)),
    k("5", "KEY_5", 6, (0x35, "5"), (0x35, false)),
    k("6", "KEY_6", 7, (0x36, "6"), (0x36, false)),
    k("7", "KEY_7", 8, (0x37, "7"), (0x37, false)),
    k("8", "KEY_8", 9, (0x38, "8"), (0x38, false)),
    k("9", "KEY_9", 10, (0x39, "9"), (0x39, false)),
    k("f1", "KEY_F1", 59, (0xffbe, "F1"), (0x70, false)),
    k("f2", "KEY_F2", 60, (0xffbf, "F2"), (0x71, false)),
    k("f3", "KEY_F3", 61, (0xffc0, "F3"), (0x72, false)),
    k("f4", "KEY_F4", 62, (0xffc1, "F4"), (0x73, false)),
    k("f5", "KEY_F5", 63, (0xffc2, "F5"), (0x74, false)),
    k("f6", "KEY_F6", 64, (0xffc3, "F6"), (0x75, false)),
    k("f7", "KEY_F7", 65, (0xffc4, "F7"), (0x76, false)),
    k("f8", "KEY_F8", 66, (0xffc5, "F8"), (0x77, false)),
    k("f9", "KEY_F9", 67, (0xffc6, "F9"), (0x78, false)),
    k("f10", "KEY_F10", 68, (0xffc7, "F10"), (0x79, false)),
    k("f11", "KEY_F11", 87, (0xffc8, "F11"), (0x7a, false)),
    k("f12", "KEY_F12", 88, (0xffc9, "F12"), (0x7b, false)),
    k("enter", "KEY_ENTER", 28, (0xff0d, "Return"), (0x0d, false)),
    k("escape", "KEY_ESC", 1, (0xff1b, "Escape"), (0x1b, false)),
    k("tab", "KEY_TAB", 15, (0xff09, "Tab"), (0x09, false)),
    k("space", "KEY_SPACE", 57, (0x20, "space"), (0x20, false)),
    k("backspace", "KEY_BACKSPACE", 14, (0xff08, "BackSpace"), (0x08, false)),
    k("delete", "KEY_DELETE", 111, (0xffff, "Delete"), (0x2e, true)),
    k("insert", "KEY_INSERT", 110, (0xff63, "Insert"), (0x2d, true)),
    k("home", "KEY_HOME", 102, (0xff50, "Home"), (0x24, true)),
    k("end", "KEY_END", 107, (0xff57, "End"), (0x23, true)),
    k("pageup", "KEY_PAGEUP", 104, (0xff55, "Page_Up"), (0x21, true)),
    k("pagedown", "KEY_PAGEDOWN", 109, (0xff56, "Page_Down"), (0x22, true)),
    k("left", "KEY_LEFT", 105, (0xff51, "Left"), (0x25, true)),
    k("up", "KEY_UP", 103, (0xff52, "Up"), (0x26, true)),
    k("right", "KEY_RIGHT", 106, (0xff53, "Right"), (0x27, true)),
    k("down", "KEY_DOWN", 108, (0xff54, "Down"), (0x28, true)),
    k("printscreen", "KEY_SYSRQ", 99, (0xff61, "Print"), (0x2c, true)),
    k("minus", "KEY_MINUS", 12, (0x2d, "minus"), (0xbd, false)),
    k("equal", "KEY_EQUAL", 13, (0x3d, "equal"), (0xbb, false)),
    k("comma", "KEY_COMMA", 51, (0x2c, "comma"), (0xbc, false)),
    k("period", "KEY_DOT", 52, (0x2e, "period"), (0xbe, false)),
    k("slash", "KEY_SLASH", 53, (0x2f, "slash"), (0xbf, false)),
    k("backslash", "KEY_BACKSLASH", 43, (0x5c, "backslash"), (0xdc, false)),
    k("semicolon", "KEY_SEMICOLON", 39, (0x3b, "semicolon"), (0xba, false)),
    k("apostrophe", "KEY_APOSTROPHE", 40, (0x27, "apostrophe"), (0xde, false)),
    k("grave", "KEY_GRAVE", 41, (0x60, "grave"), (0xc0, false)),
    k("leftbracket", "KEY_LEFTBRACE", 26, (0x5b, "bracketleft"), (0xdb, false)),
    k("rightbracket", "KEY_RIGHTBRACE", 27, (0x5d, "bracketright"), (0xdd, false)),
    k("mute", "KEY_MUTE", 113, (0x1008ff12, "XF86AudioMute"), (0xad, true)),
    k("volumedown", "KEY_VOLUMEDOWN", 114, (0x1008ff11, "XF86AudioLowerVolume"), (0xae, true)),
    k("volumeup", "KEY_VOLUMEUP", 115, (0x1008ff13, "XF86AudioRaiseVolume"), (0xaf, true)),
    k("playpause", "KEY_PLAYPAUSE", 164, (0x1008ff14, "XF86AudioPlay"), (0xb3, true)),
    k("nexttrack", "KEY_NEXTSONG", 163, (0x1008ff17, "XF86AudioNext"), (0xb0, true)),
    k("previoustrack", "KEY_PREVIOUSSONG", 165, (0x1008ff16, "XF86AudioPrev"), (0xb1, true)),
];

/// The other ways people write a key.
fn canonical(word: &str) -> &str {
    match word {
        "control" => "ctrl",
        "win" | "windows" | "meta" | "cmd" => "super",
        "option" => "alt",
        "return" => "enter",
        "esc" => "escape",
        "del" => "delete",
        "ins" => "insert",
        "pgup" => "pageup",
        "pgdn" | "pgdown" => "pagedown",
        "print" | "prtsc" => "printscreen",
        "-" => "minus",
        "=" | "plus" => "equal",
        "," => "comma",
        "." => "period",
        "/" => "slash",
        "\\" => "backslash",
        ";" => "semicolon",
        "'" => "apostrophe",
        "`" => "grave",
        "[" => "leftbracket",
        "]" => "rightbracket",
        other => other,
    }
}

impl Chord {
    /// One shortcut, such as `ctrl+shift+t`. `Err` says what is wrong with it.
    pub fn parse(written: &str) -> Result<Self, String> {
        let lower = written.trim().to_lowercase();
        let mut held: Vec<ChordKey> = Vec::new();
        let mut key = None;
        for word in lower.split('+').map(|w| canonical(w.trim())) {
            if key.is_some() {
                return Err(format!(
                    "“{written}” has something after its key. Write the modifiers first: ctrl+shift+t."
                ));
            }
            if let Some(m) = MODIFIERS.iter().find(|m| m.written == word) {
                if !held.contains(m) {
                    held.push(*m);
                }
            } else if let Some(found) = KEYS.iter().find(|k| k.written == word) {
                key = Some(*found);
            } else {
                return Err(format!("“{word}” in “{written}” is not a key VoxCtrl knows."));
            }
        }
        // "super" alone opens the start menu.
        match key.or_else(|| held.pop()) {
            Some(key) => Ok(Self { held, key }),
            None => Err("Write the shortcut to press, such as ctrl+shift+t.".into()),
        }
    }

    /// Shortcuts pressed one after another, separated by spaces: `ctrl+k ctrl+s`.
    pub fn parse_sequence(written: &str) -> Result<Vec<Self>, String> {
        // "ctrl + t" is one shortcut however it is spaced.
        let mut joined = written.trim().to_string();
        for spaced in [" +", "+ "] {
            while joined.contains(spaced) {
                joined = joined.replace(spaced, "+");
            }
        }
        if joined.is_empty() {
            return Err("Write the shortcut to press, such as ctrl+shift+t.".into());
        }
        joined.split_whitespace().map(Self::parse).collect()
    }

    /// The evdev names of every key pressed.
    pub fn key_names(&self) -> Vec<&'static str> {
        self.held.iter().chain([&self.key]).map(|k| k.name).collect()
    }

    /// Every press (`true`) and release (`false`), in order.
    pub fn events(&self) -> Vec<(ChordKey, bool)> {
        let down = self.held.iter().map(|k| (*k, true));
        let up = self.held.iter().rev().map(|k| (*k, false));
        down.chain([(self.key, true), (self.key, false)]).chain(up).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(written: &str) -> Vec<&'static str> {
        Chord::parse(written).unwrap().key_names()
    }

    #[test]
    fn shortcuts_are_read_as_people_write_them() {
        assert_eq!(names("Ctrl+Shift+T"), ["KEY_LEFTCTRL", "KEY_LEFTSHIFT", "KEY_T"]);
        assert_eq!(names("win + print"), ["KEY_LEFTMETA", "KEY_SYSRQ"]);
        assert_eq!(names("ctrl+-"), ["KEY_LEFTCTRL", "KEY_MINUS"]);
        assert_eq!(names("F5"), ["KEY_F5"]);
        assert_eq!(names("super"), ["KEY_LEFTMETA"]);
    }

    #[test]
    fn several_shortcuts_follow_each_other() {
        assert_eq!(Chord::parse_sequence("ctrl+k ctrl+s").unwrap().len(), 2);
        assert_eq!(Chord::parse_sequence(" ctrl  +  k ").unwrap().len(), 1);
    }

    #[test]
    fn what_is_not_a_shortcut_is_explained() {
        for bad in ["", "ctrl+", "ctrl+banana", "t+ctrl", "hello"] {
            assert!(Chord::parse_sequence(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn modifiers_are_held_around_the_key() {
        let events: Vec<_> =
            Chord::parse("ctrl+shift+t").unwrap().events().into_iter().map(|(k, down)| (k.written, down)).collect();
        assert_eq!(
            events,
            [("ctrl", true), ("shift", true), ("t", true), ("t", false), ("shift", false), ("ctrl", false)]
        );
    }

    #[test]
    fn no_key_is_listed_twice() {
        for (i, a) in KEYS.iter().enumerate() {
            for b in &KEYS[i + 1..] {
                assert!(a.written != b.written && a.name != b.name && a.code != b.code, "{a:?} {b:?}");
                assert!(a.keysym != b.keysym && a.vk.0 != b.vk.0, "{a:?} {b:?}");
            }
        }
    }
}
