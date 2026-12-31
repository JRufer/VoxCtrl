//! The Answer delivery: a question about this computer that VoxCtrl answers
//! itself, out loud or on screen. Nothing leaves the computer.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use chrono::{Datelike, Local, NaiveDateTime};
use serde::{Deserialize, Serialize};

use crate::models::{DeliveryResult, OutputTarget, TestResult};
use crate::targets::DeliveryTarget;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Question {
    Time,
    Date,
    WeekNumber,
    Battery,
    DiskSpace,
    Memory,
    Uptime,
    IpAddress,
    /// Reads back the text selected in the focused window.
    Selection,
    /// "What can I say?": opens the list of commands.
    Commands,
}

impl Question {
    const ALL: [Self; 10] = [
        Self::Time,
        Self::Date,
        Self::WeekNumber,
        Self::Battery,
        Self::DiskSpace,
        Self::Memory,
        Self::Uptime,
        Self::IpAddress,
        Self::Selection,
        Self::Commands,
    ];

    /// The name `targets.toml` stores.
    pub fn name(self) -> &'static str {
        match self {
            Self::Time => "time",
            Self::Date => "date",
            Self::WeekNumber => "week_number",
            Self::Battery => "battery",
            Self::DiskSpace => "disk_space",
            Self::Memory => "memory",
            Self::Uptime => "uptime",
            Self::IpAddress => "ip_address",
            Self::Selection => "selection",
            Self::Commands => "commands",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|q| q.name() == name)
    }

    /// The answer, as a sentence to say or show.
    pub async fn answer(self) -> Result<String, String> {
        let now = Local::now().naive_local();
        Ok(match self {
            Self::Time => time_sentence(now),
            Self::Date => now.format("It's %A, %B %-d, %Y.").to_string(),
            Self::WeekNumber => format!("It's week {}.", now.iso_week().week()),
            Self::Battery => battery_sentence(facts::battery()),
            Self::DiskSpace => {
                let home = dirs::home_dir().ok_or("The home folder could not be found.")?;
                let (free, total) = facts::disk(&home).ok_or("The disk could not be read.")?;
                format!("{} of {} is free on this disk.", size(free), size(total))
            }
            Self::Memory => {
                let (free, total) = facts::memory().ok_or("The memory in use could not be read.")?;
                format!("{} of {} of memory is in use.", size(total.saturating_sub(free)), size(total))
            }
            Self::Uptime => {
                let up = facts::uptime().ok_or("The time since it started could not be read.")?;
                format!("This computer has been on for {}.", duration_words(up))
            }
            Self::IpAddress => match local_address() {
                Some(ip) => format!("This computer's address on your network is {ip}."),
                None => "This computer isn't connected to a network.".into(),
            },
            Self::Selection => match voxctrl_inject::selected_text().await {
                Ok(voxctrl_inject::Selected::Text(text)) => text,
                Ok(voxctrl_inject::Selected::Nothing) => return Err("Select some text first.".into()),
                Ok(voxctrl_inject::Selected::Unavailable(_)) => {
                    return Err("The selected text can't be read in this window.".into())
                }
                Err(e) => return Err(format!("The selected text could not be read: {e:#}")),
            },
            Self::Commands => return Err("The list of commands opens in the app.".into()),
        })
    }
}

/// "It's 3:05 PM.", or "It's 15:05." where the system's clock runs to 24.
fn time_sentence(now: NaiveDateTime) -> String {
    now.format(if facts::clock_24h() { "It's %-H:%M." } else { "It's %-I:%M %p." }).to_string()
}

fn battery_sentence(battery: Option<(u8, bool)>) -> String {
    match battery {
        Some((percent, true)) => format!("The battery is at {percent} percent and plugged in."),
        Some((percent, false)) => format!("The battery is at {percent} percent."),
        None => "This computer has no battery.".into(),
    }
}

/// Bytes as a person says them, in the units disks are sold in.
fn size(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    let (n, unit) = if gb >= 999.5 { (gb / 1000.0, "terabyte") } else { (gb, "gigabyte") };
    let n = if n >= 10.0 { format!("{n:.0}") } else { format!("{n:.1}").trim_end_matches(".0").to_string() };
    format!("{n} {unit}{}", if n == "1" { "" } else { "s" })
}

fn duration_words(up: Duration) -> String {
    let minutes = up.as_secs() / 60;
    let count = |n: u64, unit: &str| format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
    let parts = [(minutes / 1440, "day"), (minutes / 60 % 24, "hour"), (minutes % 60, "minute")];
    let said: Vec<String> = parts.iter().filter(|(n, _)| *n > 0).take(2).map(|(n, u)| count(*n, u)).collect();
    if said.is_empty() {
        "less than a minute".into()
    } else {
        said.join(" and ")
    }
}

/// The address other computers on the network reach this one at. Connecting a
/// UDP socket only picks the route: nothing is sent.
fn local_address() -> Option<std::net::IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    socket.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_unspecified() && !ip.is_loopback())
}

#[cfg(target_os = "linux")]
mod facts {
    use std::path::Path;
    use std::time::Duration;

    /// Percent, and whether it is plugged in.
    pub fn battery() -> Option<(u8, bool)> {
        battery_in(Path::new("/sys/class/power_supply"))
    }

    pub(super) fn battery_in(supplies: &Path) -> Option<(u8, bool)> {
        let read = |p: std::path::PathBuf| std::fs::read_to_string(p).map(|s| s.trim().to_string()).ok();
        std::fs::read_dir(supplies).ok()?.flatten().find_map(|supply| {
            let dir = supply.path();
            // A wireless mouse has a battery too, with the scope "Device".
            if read(dir.join("type"))? != "Battery" || read(dir.join("scope")).is_some_and(|s| s == "Device") {
                return None;
            }
            let percent = read(dir.join("capacity"))?.parse().ok()?;
            Some((percent, read(dir.join("status")).is_some_and(|s| s != "Discharging")))
        })
    }

    /// Free and total bytes of the disk `path` is on.
    pub fn disk(path: &Path) -> Option<(u64, u64)> {
        let path = std::ffi::CString::new(path.as_os_str().to_str()?).ok()?;
        let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        // SAFETY: `path` is a C string, and `stat` is read only if the call filled it.
        let stat = unsafe {
            if libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) != 0 {
                return None;
            }
            stat.assume_init()
        };
        let block = stat.f_frsize as u64;
        Some((stat.f_bavail as u64 * block, stat.f_blocks as u64 * block))
    }

    /// Available and total bytes of memory.
    pub fn memory() -> Option<(u64, u64)> {
        let info = std::fs::read_to_string("/proc/meminfo").ok()?;
        let kib = |key: &str| {
            info.lines().find_map(|l| l.strip_prefix(key)?.trim().trim_end_matches(" kB").parse::<u64>().ok())
        };
        Some((kib("MemAvailable:")? * 1024, kib("MemTotal:")? * 1024))
    }

    pub fn uptime() -> Option<Duration> {
        let up = std::fs::read_to_string("/proc/uptime").ok()?;
        up.split_whitespace().next()?.parse().ok().map(Duration::from_secs_f64)
    }

    /// Going by the language set for times. The few places that write AM and
    /// PM are listed; everywhere else counts to 24.
    pub fn clock_24h() -> bool {
        let set = |k| std::env::var(k).ok().filter(|v| !v.is_empty());
        let locale = set("LC_ALL").or_else(|| set("LC_TIME")).or_else(|| set("LANG")).unwrap_or_default();
        !super::counts_to_12(&locale)
    }
}

#[cfg(target_os = "windows")]
mod facts {
    pub use voxctrl_winput::computer::{battery, clock_24h, disk, memory, uptime};
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
mod facts {
    pub fn battery() -> Option<(u8, bool)> {
        None
    }
    pub fn disk(_: &std::path::Path) -> Option<(u64, u64)> {
        None
    }
    pub fn memory() -> Option<(u64, u64)> {
        None
    }
    pub fn uptime() -> Option<std::time::Duration> {
        None
    }
    pub fn clock_24h() -> bool {
        false
    }
}

/// Whether people with this locale (`en_US.UTF-8`) write 3:05 PM.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn counts_to_12(locale: &str) -> bool {
    let name = locale.split('.').next().unwrap_or("");
    let region = name.split('_').nth(1).unwrap_or("");
    matches!(name, "" | "C" | "POSIX") || matches!(region, "US" | "CA" | "AU" | "NZ" | "IN" | "PH" | "PK" | "EG" | "SA")
}

/// What an Answer command hands to the app.
#[derive(Debug, Clone, PartialEq)]
pub enum Answered {
    Say {
        label: String,
        text: String,
        speak: bool,
        show: bool,
    },
    /// Open the list of commands.
    ShowCommands,
}

pub type AnswerCallback = Arc<dyn Fn(Answered) + Send + Sync + 'static>;
static ANSWER_CALLBACK: OnceLock<AnswerCallback> = OnceLock::new();

pub fn set_answer_callback(callback: AnswerCallback) {
    let _ = ANSWER_CALLBACK.set(callback);
}

pub struct AnswerTarget(pub(crate) OutputTarget);

#[async_trait::async_trait]
impl DeliveryTarget for AnswerTarget {
    async fn deliver(&self, _text: &str) -> DeliveryResult {
        let Some(question) = self.0.question else {
            return DeliveryResult::err("Choose what this command answers.");
        };
        let Some(callback) = ANSWER_CALLBACK.get() else {
            return DeliveryResult::err("Answers are only given by the app.");
        };
        if question == Question::Commands {
            callback(Answered::ShowCommands);
            return DeliveryResult::ok(String::new());
        }
        match question.answer().await {
            Ok(text) => {
                callback(Answered::Say {
                    label: self.0.label.clone(),
                    text: text.clone(),
                    speak: self.0.answer_mode != "show",
                    show: self.0.answer_mode != "speak",
                });
                DeliveryResult::ok(text)
            }
            Err(e) => DeliveryResult::err(e),
        }
    }

    async fn test(&self) -> TestResult {
        match self.0.question {
            Some(q) => TestResult { reachable: true, detail: q.name().replace('_', " ") },
            None => TestResult { reachable: false, detail: "Nothing chosen".into() },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_sentences() {
        assert_eq!(battery_sentence(Some((80, true))), "The battery is at 80 percent and plugged in.");
        assert_eq!(battery_sentence(None), "This computer has no battery.");
        assert_eq!(size(1_500_000_000_000), "1.5 terabytes");
        assert_eq!(size(1_000_200_000_000), "1 terabyte");
        assert_eq!(size(212_400_000_000), "212 gigabytes");
        assert_eq!(size(3_250_000_000), "3.2 gigabytes");
        assert_eq!(duration_words(Duration::from_secs(30)), "less than a minute");
        assert_eq!(duration_words(Duration::from_secs(3_660)), "1 hour and 1 minute");
        assert_eq!(duration_words(Duration::from_secs(2 * 86_400 + 5 * 3_600 + 60)), "2 days and 5 hours");
    }

    #[test]
    fn the_clock_follows_the_locale() {
        assert!(counts_to_12("en_US.UTF-8") && counts_to_12("C.UTF-8") && counts_to_12(""));
        assert!(!counts_to_12("de_DE.UTF-8") && !counts_to_12("en_GB.UTF-8"));
    }

    #[test]
    fn names_round_trip() {
        for q in Question::ALL {
            assert_eq!(Question::from_name(q.name()), Some(q));
            assert_eq!(serde_json::to_value(q).unwrap(), q.name());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_mouse_battery_is_not_the_computers() {
        let dir = tempfile::tempdir().unwrap();
        let supply = |name: &str, files: &[(&str, &str)]| {
            let d = dir.path().join(name);
            std::fs::create_dir(&d).unwrap();
            files.iter().for_each(|(f, v)| std::fs::write(d.join(f), format!("{v}\n")).unwrap());
        };
        supply("mouse", &[("type", "Battery"), ("scope", "Device"), ("capacity", "15"), ("status", "Discharging")]);
        supply("AC", &[("type", "Mains")]);
        assert_eq!(facts::battery_in(dir.path()), None);
        supply("BAT0", &[("type", "Battery"), ("capacity", "64"), ("status", "Discharging")]);
        assert_eq!(facts::battery_in(dir.path()), Some((64, false)));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn this_computer_answers() {
        for q in [Question::Time, Question::Date, Question::DiskSpace, Question::Memory, Question::Uptime] {
            let said = q.answer().await.unwrap();
            assert!(said.ends_with('.'), "{said}");
        }
    }
}
