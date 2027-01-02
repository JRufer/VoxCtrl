//! The System Control delivery: sound, media, the screen lock and screenshots,
//! done by VoxCtrl itself so a command needs no script.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SystemAction {
    Mute,
    VolumeUp,
    VolumeDown,
    SetVolume,
    PlayPause,
    NextTrack,
    PreviousTrack,
    LockScreen,
    Screenshot,
}

impl SystemAction {
    /// The name `targets.toml` stores.
    pub fn name(self) -> &'static str {
        match self {
            Self::Mute => "mute",
            Self::VolumeUp => "volume_up",
            Self::VolumeDown => "volume_down",
            Self::SetVolume => "set_volume",
            Self::PlayPause => "play_pause",
            Self::NextTrack => "next_track",
            Self::PreviousTrack => "previous_track",
            Self::LockScreen => "lock_screen",
            Self::Screenshot => "screenshot",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [
            Self::Mute,
            Self::VolumeUp,
            Self::VolumeDown,
            Self::SetVolume,
            Self::PlayPause,
            Self::NextTrack,
            Self::PreviousTrack,
            Self::LockScreen,
            Self::Screenshot,
        ]
        .into_iter()
        .find(|a| a.name() == name)
    }

    /// The media key that does the same, where there is one.
    #[cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]
    fn media_key(self) -> Option<&'static str> {
        Some(match self {
            Self::Mute => "mute",
            Self::VolumeUp => "volumeup",
            Self::VolumeDown => "volumedown",
            Self::PlayPause => "playpause",
            Self::NextTrack => "nexttrack",
            Self::PreviousTrack => "previoustrack",
            Self::SetVolume | Self::LockScreen | Self::Screenshot => return None,
        })
    }

    /// The programs that do it on Linux, best first.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    fn linux_programs(self, percent: u8) -> Vec<Vec<String>> {
        const WP: &str = "@DEFAULT_AUDIO_SINK@";
        const PA: &str = "@DEFAULT_SINK@";
        let level = format!("{percent}%");
        let lines: Vec<Vec<&str>> = match self {
            Self::Mute => vec![vec!["wpctl", "set-mute", WP, "toggle"], vec!["pactl", "set-sink-mute", PA, "toggle"]],
            Self::VolumeUp => {
                vec![vec!["wpctl", "set-volume", "-l", "1.0", WP, "5%+"], vec!["pactl", "set-sink-volume", PA, "+5%"]]
            }
            Self::VolumeDown => {
                vec![vec!["wpctl", "set-volume", WP, "5%-"], vec!["pactl", "set-sink-volume", PA, "-5%"]]
            }
            Self::SetVolume => {
                vec![vec!["wpctl", "set-volume", WP, &level], vec!["pactl", "set-sink-volume", PA, &level]]
            }
            Self::PlayPause => vec![vec!["playerctl", "play-pause"]],
            Self::NextTrack => vec![vec!["playerctl", "next"]],
            Self::PreviousTrack => vec![vec!["playerctl", "previous"]],
            Self::LockScreen => vec![vec!["loginctl", "lock-session"], vec!["xdg-screensaver", "lock"]],
            Self::Screenshot => {
                vec![vec!["spectacle", "--region"], vec!["gnome-screenshot", "--interactive"], vec!["flameshot", "gui"]]
            }
        };
        lines.into_iter().map(|l| l.into_iter().map(str::to_string).collect()).collect()
    }

    /// Do it. `text` is only read for the volume to set.
    pub async fn run(self, text: &str) -> Result<(), String> {
        let percent =
            if self == Self::SetVolume { spoken_percent(text).ok_or("Say a volume from 0 to 100.")? } else { 0 };
        self.run_here(percent).await
    }

    #[cfg(target_os = "linux")]
    async fn run_here(self, percent: u8) -> Result<(), String> {
        let programs = self.linux_programs(percent);
        for line in &programs {
            if voxctrl_config::find_in_path(&line[0]).is_none() {
                continue;
            }
            let mut cmd = voxctrl_config::host_env::host_command(&line[0]);
            cmd.args(&line[1..]);
            match crate::targets::start_and_watch(cmd).await {
                Ok(()) => return Ok(()),
                Err(e) => tracing::warn!("System control: {e}"),
            }
        }
        if let Some(key) = self.media_key() {
            return press(key).await;
        }
        let names: Vec<&str> = programs.iter().map(|p| p[0].as_str()).collect();
        Err(format!("It needs one of these programs, installed and working: {}.", names.join(", ")))
    }

    #[cfg(target_os = "windows")]
    async fn run_here(self, percent: u8) -> Result<(), String> {
        if let Some(key) = self.media_key() {
            return press(key).await;
        }
        match self {
            Self::LockScreen => voxctrl_winput::lock_screen().map_err(|e| e.to_string()),
            Self::Screenshot => press("super+shift+s").await,
            // Windows has no volume shortcut with a level; each key press is
            // two points, so go to silence and count up.
            _ => {
                press(&"volumedown ".repeat(50)).await?;
                press(&"volumeup ".repeat(usize::from(percent) / 2)).await
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    async fn run_here(self, _: u8) -> Result<(), String> {
        Err("System control is not available on this platform.".into())
    }
}

#[cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]
async fn press(keys: &str) -> Result<(), String> {
    if keys.trim().is_empty() {
        return Ok(());
    }
    let chords = voxctrl_inject::Chord::parse_sequence(keys)?;
    voxctrl_inject::press_chords(&chords).await.map_err(|e| e.to_string())
}

/// A whole number from 0 to 100 in what was said: "40", "to 40%.", "forty five
/// percent". `None` when there is none, more than one, or it is out of range.
pub(crate) fn spoken_percent(text: &str) -> Option<u8> {
    const ONES: [&str; 20] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 8] = ["twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
    const AROUND: [&str; 9] = ["to", "at", "percent", "per", "cent", "please", "volume", "the", "level"];

    let lower = text.to_lowercase();
    // A minus or a decimal point makes it a different number, not a smaller one.
    let trimmed = lower.trim().trim_end_matches(['.', '!', '?', ',']);
    let words: Vec<&str> = trimmed
        .split(|c: char| c.is_whitespace() || c == '%' || c == '-')
        .filter(|w| !w.is_empty() && !AROUND.contains(w))
        .collect();
    if trimmed.trim_start_matches("to ").starts_with('-') {
        return None;
    }
    let ones = |w: &str| ONES.iter().position(|o| *o == w).map(|n| n as u32);
    let tens = |w: &str| TENS.iter().position(|t| *t == w).map(|n| (n as u32 + 2) * 10);
    let number = match words.as_slice() {
        ["full" | "max" | "maximum"] | ["hundred"] | ["one" | "a", "hundred"] => 100,
        ["half"] => 50,
        [one] if one.bytes().all(|b| b.is_ascii_digit()) => one.parse().ok()?,
        [one] => ones(one).or_else(|| tens(one))?,
        [ten, one] => tens(ten)? + ones(one).filter(|n| (1..10).contains(n))?,
        _ => return None,
    };
    u8::try_from(number).ok().filter(|n| *n <= 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_volume_is_read_from_digits_and_words() {
        for (said, want) in [
            ("40", 40),
            ("to 40%.", 40),
            ("at forty percent", 40),
            ("forty-five", 45),
            ("sixty two percent please", 62),
            ("one hundred", 100),
            ("half", 50),
            ("zero.", 0),
        ] {
            assert_eq!(spoken_percent(said), Some(want), "{said}");
        }
    }

    #[test]
    fn anything_else_is_no_volume() {
        for said in ["", "101", "a lot", "4.5", "40 50", "-5", "twenty eleven", "999999999999"] {
            assert_eq!(spoken_percent(said), None, "{said}");
        }
    }

    #[test]
    fn every_action_keeps_its_name() {
        for name in ["mute", "volume_up", "set_volume", "play_pause", "lock_screen", "screenshot"] {
            let action = SystemAction::from_name(name).unwrap();
            assert_eq!(serde_json::to_value(action).unwrap(), name);
        }
        assert_eq!(SystemAction::from_name("format_disk"), None);
    }

    #[test]
    fn every_action_has_a_way_on_linux() {
        assert_eq!(
            SystemAction::SetVolume.linux_programs(40)[0],
            ["wpctl", "set-volume", "@DEFAULT_AUDIO_SINK@", "40%"]
        );
        for a in [SystemAction::Mute, SystemAction::LockScreen, SystemAction::Screenshot, SystemAction::PlayPause] {
            assert!(!a.linux_programs(0).is_empty());
        }
    }
}
