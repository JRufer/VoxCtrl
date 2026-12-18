//! Text scrubbing applied to every string that survives into a report.
//!
//! Two things leak through strings that were never meant to carry them: the
//! path to the user's home directory (which on every platform contains their
//! account name) and the account name itself, which turns up in device names,
//! error messages and log lines. Both are stripped from every value the report
//! keeps, on top of whatever the per-field rules in [`crate::redact`] already
//! do — belt and braces, because the field rules can only know about fields
//! that exist today, and a log line is not a field at all.

use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::LazyLock;

use regex::Regex;

/// The identifiers to remove from report text.
///
/// Built once and passed down rather than read from the environment inside the
/// scrubber, so the tests can exercise it with a home directory and a user name
/// that are not the ones running the test suite.
#[derive(Debug, Clone, Default)]
pub struct Scrubber {
    home: Option<String>,
    user: Option<String>,
    /// Whole words to replace, longest first, each with what replaces it: the
    /// machine's hostname, the words of the account's real name, and names
    /// chosen in VoxCtrl's own settings (the agent's name, target labels, a
    /// voice someone added). See [`Scrubber::with_word`].
    words: Vec<Word>,
    /// Voice ids that ship with VoxCtrl. Any other voice in the settings is one
    /// the user added and named, so its name stays out of the report.
    known_voices: Vec<String>,
}

#[derive(Debug, Clone)]
struct Word {
    text: String,
    pattern: Regex,
    replacement: &'static str,
}

impl Scrubber {
    /// Read the current user's home directory, account name, real name and
    /// the machine's hostname.
    pub fn from_env() -> Self {
        let home = dirs::home_dir().map(|p| p.to_string_lossy().into_owned());
        // USERNAME is what Windows sets; USER is what a POSIX shell sets. The
        // last path component of the home directory is the fallback, because a
        // GUI session started by the desktop may export neither.
        let user = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .ok()
            .filter(|u| !u.is_empty())
            .or_else(|| dirs::home_dir().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())));
        let mut scrubber = Self::new(home, user.clone());
        if let Some(host) = machine_hostname() {
            scrubber = scrubber.with_hostname(&host);
        }
        // "Josh's AirPods" names its owner without containing the account name.
        if let (Some(user), Ok(passwd)) = (&user, std::fs::read_to_string("/etc/passwd")) {
            for word in real_name_words(&passwd, user) {
                scrubber = scrubber.with_word(&word, "<name>");
            }
        }
        scrubber
    }

    pub fn new(home: Option<String>, user: Option<String>) -> Self {
        // A one- or two-character account name would match half the text in the
        // report, so it is left alone: replacing it would destroy the report
        // without hiding anything a three-letter string was ever hiding.
        let user = user.filter(|u| u.chars().count() >= 3);
        let home = home.filter(|h| !h.is_empty() && h != "/");
        Self { home, user, words: Vec::new(), known_voices: Vec::new() }
    }

    /// Also replace the machine's hostname, and its first label on its own
    /// (`jane-laptop.lan` turns up as `jane-laptop` too).
    pub fn with_hostname(self, host: &str) -> Self {
        let host = host.trim().trim_end_matches('.');
        if host.eq_ignore_ascii_case("localhost") {
            return self;
        }
        let short = host.split('.').next().unwrap_or(host).to_string();
        self.with_word(host, "<hostname>").with_word(&short, "<hostname>")
    }

    /// Also replace `word` wherever it stands as a whole word, ignoring case.
    ///
    /// Whole words, unlike the account name, because these are often ordinary
    /// words: an agent called "Echo" must not turn "echo cancellation" into
    /// "<agent name> cancellation" any more than it has to, and must never turn
    /// "echoes" into "<agent name>es". Words under three characters are
    /// skipped for the same reason as a short account name.
    pub fn with_word(mut self, word: &str, replacement: &'static str) -> Self {
        let word = word.trim();
        if word.chars().count() < 3 || word.eq_ignore_ascii_case("default") {
            return self;
        }
        if self.words.iter().any(|w| w.text.eq_ignore_ascii_case(word)) {
            return self;
        }
        let edge = |c: Option<char>| if c.is_some_and(|c| c.is_alphanumeric() || c == '_') { r"\b" } else { "" };
        let pattern = format!("(?i){}{}{}", edge(word.chars().next()), regex::escape(word), edge(word.chars().last()));
        let Ok(pattern) = Regex::new(&pattern) else {
            return self;
        };
        self.words.push(Word { text: word.to_string(), pattern, replacement });
        // Longest first, so "Jane Doe" is replaced before "Jane" can split it.
        self.words.sort_by_key(|w| std::cmp::Reverse(w.text.chars().count()));
        self
    }

    /// The voice ids VoxCtrl ships with. Any other voice in the settings is
    /// reported as `<custom voice>`.
    pub fn with_known_voices<I, S>(mut self, voices: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.known_voices.extend(voices.into_iter().map(Into::into));
        self
    }

    pub fn is_known_voice(&self, voice: &str) -> bool {
        self.known_voices.iter().any(|v| v.eq_ignore_ascii_case(voice.trim()))
    }

    /// Replace the home directory with `~`, the account name with `<user>`,
    /// and each word added with [`Scrubber::with_word`] with its replacement.
    ///
    /// The first two are case-insensitive: Windows paths come back from
    /// different APIs with different capitalisation of the same directory, and
    /// a case-sensitive pass would miss `C:\USERS\Jane` while catching
    /// `C:\Users\Jane`.
    pub fn scrub(&self, text: &str) -> String {
        let mut out = text.to_string();
        if let Some(home) = &self.home {
            out = replace_ignore_case(&out, home, "~");
            // Windows paths reach us in both slash conventions; the JSON in a
            // config file usually carries forward slashes even on Windows.
            let flipped: String = home.replace('\\', "/");
            if flipped != *home {
                out = replace_ignore_case(&out, &flipped, "~");
            }
        }
        // Before the account name, which is often part of them
        // (`jane-laptop`, "Jane Doe").
        for word in &self.words {
            out = word.pattern.replace_all(&out, word.replacement).into_owned();
        }
        if let Some(user) = &self.user {
            out = replace_ignore_case(&out, user, "<user>");
        }
        out
    }

    /// [`Scrubber::scrub`], plus what only free-form text can carry.
    ///
    /// A log line is not a setting: no per-field rule applies to it, and an
    /// error message quotes whatever it was handed: the full URL of a request
    /// that failed, the address that refused a connection, the model folder on
    /// a second disk. So on top of the names, every log line has
    ///
    /// * URLs reduced to scheme, kind of host and port, as the settings are
    ///   (`https://<remote host>:8642`). Only the public hosts VoxCtrl itself
    ///   downloads from keep their name and path, never a query string;
    /// * IP addresses reduced to `<private address>` or `<public address>`,
    ///   and `name.domain:port` to `<remote host>:port`;
    /// * email addresses replaced with `<email>`;
    /// * absolute paths outside the home directory and the system's own
    ///   directories replaced with `<custom path>`. Paths under the home
    ///   directory are kept as `~/…`: VoxCtrl's own files live there, and which
    ///   of them failed to open is usually the bug.
    pub fn scrub_log(&self, text: &str) -> String {
        let out = scrub_urls(text);
        let out = EMAIL.replace_all(&out, "<email>");
        let out = self.scrub(&out);
        let out = scrub_ip_addresses(&out);
        let out = HOST_PORT.replace_all(&out, |c: &regex::Captures| format!("<remote host>:{}", &c[2])).into_owned();
        scrub_paths(&out)
    }
}

/// Hosts VoxCtrl itself downloads from or links to. A URL on one of these
/// names a model, a release or an issue, not the user, so it stays readable.
const PUBLIC_HOSTS: &[&str] = &[
    "github.com",
    "api.github.com",
    "objects.githubusercontent.com",
    "raw.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "huggingface.co",
    "hf.co",
    "cdn-lfs.huggingface.co",
    "cdn-lfs.hf.co",
    "cdn-lfs-us-1.hf.co",
];

static URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\b[a-z][a-z0-9+.-]*://[^\s'"<>()\[\]{}`,|]+"#).unwrap());

static EMAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b[a-z0-9._%+-]+@[a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,}\b").unwrap());

static IPV4: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b\d{1,3}(?:\.\d{1,3}){3}\b").unwrap());

/// IPv6 candidates, where a word can begin. Loose on purpose: a candidate
/// only counts once it parses and has two groups, so a timestamp such as
/// `20:52:56` and a Rust path such as `voxctrl::agent` are left alone.
static IPV6: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(^|[^0-9a-z_:.])((?:[0-9a-f]{1,4})?(?::[0-9a-f]{0,4}){2,7}(?:%[a-z0-9]+)?)").unwrap()
});

/// `name.domain:port` without a scheme: the shape a connection error takes.
/// Only names ending in a network suffix count, so a source location such as
/// `http.rs:944` (which a panic line carries) is not mistaken for one.
static HOST_PORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b((?:[a-z0-9-]+\.)+(?:lan|local|home|internal|intranet|corp|localdomain|arpa|net|com|org|io|dev|cloud|app|xyz|me|us|uk|de|fr|nl|ca|au)):(\d{2,5})\b",
    )
    .unwrap()
});

/// An absolute path where a path can begin: the start of a line, or after
/// whitespace, a quote, a bracket, `=` or a comma.
static UNIX_PATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?m)(^|[\s'"(\[=,])(/[^\s'"()\[\],;]*)"#).unwrap());

static WINDOWS_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)(^|[\s'"(\[=,])([a-z]:[\\/][^\s'"()\[\],;]*)"#).unwrap());

static UNC_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(^|[\s'"(\[=,])(\\\\[^\s\\'"]+\\[^\s'"()\[\],;]*)"#).unwrap());

/// First path segments that belong to the operating system or to an HTTP API
/// route rather than to a person. Everything else outside the home directory
/// (`/mnt/…`, `/media/…`, `/data/…`, another user's `/home/…`) is where
/// someone chose to put something.
const KEPT_PATH_ROOTS: &[&str] = &[
    "usr", "opt", "etc", "proc", "sys", "dev", "run", "tmp", "var", "lib", "lib32", "lib64", "bin", "sbin", "snap",
    "nix", "app", "gnu", "boot", // the system
    "v1", "v2", "v3", "api", "health", "pc", "ws", "metrics", "admin", "realtime", // API routes
];

/// `c:\program` covers `Program Files`, `Program Files (x86)` and
/// `ProgramData`: a path stops at a space, so `C:\Program Files\…` arrives
/// here as `C:\Program`.
const KEPT_WINDOWS_ROOTS: &[&str] = &[r"c:\windows", r"c:\program"];

fn scrub_urls(text: &str) -> String {
    URL.replace_all(text, |c: &regex::Captures| {
        let found = &c[0];
        // A URL at the end of a sentence takes the full stop with it.
        let url = found.trim_end_matches(['.', ';', ':', '!', '?']);
        let tail = &found[url.len()..];
        format!("{}{tail}", summarize_url(url))
    })
    .into_owned()
}

fn summarize_url(url: &str) -> String {
    if let Some((scheme, rest)) = url.split_once("://") {
        let rest = rest.split(['?', '#']).next().unwrap_or_default();
        let (authority, path) = rest.split_once('/').map_or((rest, ""), |(a, p)| (a, p));
        let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        if PUBLIC_HOSTS.iter().any(|known| host.eq_ignore_ascii_case(known)) {
            let path = if path.is_empty() { String::new() } else { format!("/{path}") };
            return format!("{}://{}{path}", scheme.to_ascii_lowercase(), host.to_ascii_lowercase());
        }
    }
    crate::redact::summarize_endpoint(url)
}

fn scrub_ip_addresses(text: &str) -> String {
    let out = IPV4.replace_all(text, |c: &regex::Captures| match c[0].parse::<Ipv4Addr>() {
        Ok(ip) if ip.is_loopback() || ip.is_unspecified() => c[0].to_string(),
        Ok(ip) if ip.is_private() || ip.is_link_local() || is_shared(ip) => "<private address>".into(),
        Ok(_) => "<public address>".into(),
        Err(_) => c[0].to_string(),
    });
    IPV6.replace_all(&out, |c: &regex::Captures| {
        let (lead, found) = (&c[1], &c[2]);
        let bare = found.split('%').next().unwrap_or(found);
        let groups = bare.split(':').filter(|g| !g.is_empty()).count();
        let replacement = match bare.parse::<Ipv6Addr>() {
            Ok(ip) if groups < 2 || ip.is_loopback() || ip.is_unspecified() => found.to_string(),
            Ok(ip) => {
                let first = ip.segments()[0];
                // fc00::/7 unique-local, fe80::/10 link-local.
                if first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80 {
                    "<private address>".into()
                } else {
                    "<public address>".into()
                }
            }
            Err(_) => found.to_string(),
        };
        format!("{lead}{replacement}")
    })
    .into_owned()
}

/// 100.64.0.0/10: carrier-grade NAT, and the range Tailscale hands out.
fn is_shared(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (64..=127).contains(&b)
}

fn scrub_paths(text: &str) -> String {
    let out = UNIX_PATH.replace_all(text, |c: &regex::Captures| {
        let path = &c[2];
        let root = path.trim_start_matches('/').split('/').next().unwrap_or_default();
        if root.is_empty() || KEPT_PATH_ROOTS.contains(&root) {
            c[0].to_string()
        } else {
            format!("{}<custom path>", &c[1])
        }
    });
    let out = WINDOWS_PATH.replace_all(&out, |c: &regex::Captures| {
        let lower = c[2].to_ascii_lowercase().replace('/', "\\");
        if KEPT_WINDOWS_ROOTS.iter().any(|root| lower.starts_with(root)) {
            c[0].to_string()
        } else {
            format!("{}<custom path>", &c[1])
        }
    });
    UNC_PATH.replace_all(&out, |c: &regex::Captures| format!("{}<network path>", &c[1])).into_owned()
}

/// This machine's name, as the kernel or Windows reports it.
fn machine_hostname() -> Option<String> {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
}

/// The words of `user`'s real name, from the comment field of their
/// `/etc/passwd` entry (`jane:x:1000:1000:Jane Doe,,,:/home/jane:/bin/bash`).
pub(crate) fn real_name_words(passwd: &str, user: &str) -> Vec<String> {
    let Some(entry) = passwd.lines().find(|line| line.split(':').next() == Some(user)) else {
        return Vec::new();
    };
    let gecos = entry.split(':').nth(4).unwrap_or_default();
    let full = gecos.split(',').next().unwrap_or_default().trim();
    let mut words: Vec<String> = full
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
        .filter(|w| w.chars().count() >= 3)
        .collect();
    if full.split_whitespace().count() > 1 {
        words.push(full.to_string());
    }
    words
}

/// `str::replace`, but matching without regard to case.
fn replace_ignore_case(haystack: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return haystack.to_string();
    }
    let lower_hay = haystack.to_lowercase();
    let lower_needle = needle.to_lowercase();

    // Lowercasing can change a string's byte length (ẞ → ss), which would make
    // indices from the lowered copy meaningless against the original. Both of
    // our needles are paths and account names, so this is vanishingly rare —
    // but "vanishingly rare" is not "never", and getting it wrong would splice
    // a report mid-character. Fall back to an exact match instead.
    if lower_hay.len() != haystack.len() {
        return haystack.replace(needle, replacement);
    }

    let mut out = String::with_capacity(haystack.len());
    let mut cursor = 0usize;
    while let Some(found) = lower_hay[cursor..].find(&lower_needle) {
        let start = cursor + found;
        let end = start + lower_needle.len();
        if !haystack.is_char_boundary(start) || !haystack.is_char_boundary(end) {
            break;
        }
        out.push_str(&haystack[cursor..start]);
        out.push_str(replacement);
        cursor = end;
    }
    out.push_str(&haystack[cursor..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scrubber() -> Scrubber {
        Scrubber::new(Some("/home/jane".into()), Some("jane".into()))
    }

    #[test]
    fn the_home_directory_becomes_a_tilde() {
        assert_eq!(
            scrubber().scrub("model dir is /home/jane/.local/share/voxctrl/models"),
            "model dir is ~/.local/share/voxctrl/models"
        );
    }

    #[test]
    fn an_account_name_outside_a_path_is_replaced_too() {
        // The account name turns up in places that are not paths at all —
        // an ALSA device called "jane's headset", a log line naming a D-Bus
        // connection. The home-directory rule alone would miss every one.
        assert_eq!(scrubber().scrub("device: jane's headset"), "device: <user>'s headset");
    }

    #[test]
    fn windows_paths_are_matched_whatever_their_capitalisation() {
        let s = Scrubber::new(Some(r"C:\Users\Jane".into()), Some("Jane".into()));
        assert_eq!(
            s.scrub(r"failed to open C:\USERS\JANE\AppData\Local\voxctrl"),
            r"failed to open ~\AppData\Local\voxctrl"
        );
    }

    #[test]
    fn a_windows_home_is_matched_with_forward_slashes_as_well() {
        // Config files written by the app carry forward slashes even on
        // Windows, so the same directory has to be caught in both spellings.
        let s = Scrubber::new(Some(r"C:\Users\Jane".into()), Some("Jane".into()));
        assert_eq!(s.scrub("C:/Users/Jane/voices"), "~/voices");
    }

    #[test]
    fn a_very_short_account_name_is_left_alone() {
        // "jo" appears inside "join", "major", "jog". Replacing it would
        // shred the report and hide nothing that two letters were hiding.
        let s = Scrubber::new(Some("/home/jo".into()), Some("jo".into()));
        assert_eq!(s.scrub("failed to join the audio thread"), "failed to join the audio thread");
        // The home directory is still stripped; only the bare-name rule is off.
        assert_eq!(s.scrub("/home/jo/models"), "~/models");
    }

    #[test]
    fn nothing_known_means_nothing_changed() {
        let s = Scrubber::new(None, None);
        assert_eq!(s.scrub("/home/jane/x"), "/home/jane/x");
    }
    fn log_scrubber() -> Scrubber {
        Scrubber::new(Some("/home/jane".into()), Some("jane".into()))
            .with_hostname("jane-thinkpad.lan")
            .with_word("Jane Doe", "<name>")
            .with_word("Doe", "<name>")
            .with_word("Carl", "<agent name>")
            .with_word("work-slack", "<target>")
    }

    /// Lines shaped like ones VoxCtrl really writes (the messages are copied
    /// from the call sites), each carrying something that is not the reporter's
    /// to publish.
    const LEAKY_LOG: &str = "\
2026-12-18T10:00:00.123+00:00 [WARN] voxctrl_agent: Carl is not reachable at https://agent.doe-family.example:8642 (connection refused). Check the agent address, that Carl's API server is on
2026-12-18T10:00:01+00:00 [INFO] voxctrl_agent: Carl reachable at http://192.168.1.20:8642
2026-12-18T10:00:02+00:00 [WARN] voxctrl::pipeline: Remote speech engine failed (error sending request for url (https://speech.doe.dev/v1/audio/transcriptions?token=hunter2)); transcribing with the fallback engine
2026-12-18T10:00:03+00:00 [INFO] voxctrl_audio: Startup test: Default input device (Jane Doe's AirPods Pro) is active and functional.
2026-12-18T10:00:04+00:00 [INFO] voxctrl_inference::whisper_cpp: Loading whisper.cpp model: /mnt/bigdisk/models/ggml-base.bin
2026-12-18T10:00:05+00:00 [WARN] voxctrl: D-Bus asked for unknown binding 'work-slack'; using the current target
2026-12-18T10:00:06+00:00 [WARN] voxctrl: A check of the speech server failed (tcp connect error: [fd7a:115c:a1e0::5]:8000 and fe80::1%eth0 and 2001:db8::7 and 8.8.8.8); checking again
2026-12-18T10:00:07+00:00 [WARN] voxctrl: Account: could not renew: no account for jane.doe@example.com
2026-12-18T10:00:08+00:00 [WARN] voxctrl: mDNS answer from jane-thinkpad and jane-thinkpad.lan, server nas.lan:5000
2026-12-18T10:00:09+00:00 [WARN] voxctrl: Could not write D:\\Voices\\mum.wav or \\\\nas\\share\\x.wav
";

    #[test]
    fn a_log_line_keeps_nothing_that_names_the_reporter_or_their_network() {
        let out = log_scrubber().scrub_log(LEAKY_LOG);
        for leak in [
            "doe-family",
            "Carl",
            "192.168.1.20",
            "speech.doe.dev",
            "hunter2",
            "Jane",
            "Doe",
            "bigdisk",
            "work-slack",
            "fd7a",
            "fe80",
            "2001:db8",
            "8.8.8.8",
            "@example.com",
            "thinkpad",
            "nas.lan",
            "Voices",
            "mum",
            "nas\\share",
        ] {
            assert!(!out.contains(leak), "{leak} survived:\n{out}");
        }
        // What was left still explains the bug.
        for kept in [
            "<agent name> is not reachable at https://<remote host>:8642 (connection refused).",
            "<agent name> reachable at http://<private address>:8642",
            "(https://<remote host>)",
            "Default input device (<name>'s AirPods Pro)",
            "Loading whisper.cpp model: <custom path>",
            "unknown binding '<target>'",
            "[<private address>]:8000 and <private address> and <public address> and <public address>",
            "no account for <email>",
            "answer from <hostname> and <hostname>, server <remote host>:5000",
            "Could not write <custom path> or <network path>",
        ] {
            assert!(out.contains(kept), "expected {kept:?} in:\n{out}");
        }
    }

    #[test]
    fn a_log_line_keeps_what_is_not_personal() {
        let line = "\
2026-12-18T10:00:00.123+00:00 [INFO] voxctrl_isolate::model: Reading hotkeys from /dev/input/event4
2026-12-18T10:00:00+00:00 [INFO] voxctrl_inference::parakeet: Downloading Parakeet file: https://huggingface.co/istupakov/parakeet-tdt/resolve/main/encoder.onnx?download=true
2026-12-18T10:00:00+00:00 [ERROR] voxctrl: panic at crates/voxctrl-server/src/http.rs:944:13
2026-12-18T10:00:00+00:00 [WARN] voxctrl_agent: Hermes answered HTTP 404 to /v1/capabilities; local server http://127.0.0.1:8000 and http://localhost:11434 and [::1]:9000
2026-12-18T10:00:00+00:00 [INFO] voxctrl: Loading from /home/jane/.local/share/voxctrl/models and /usr/share/voxctrl and /run/user/1000/voxctrl.sock
2026-12-18T10:00:00+00:00 [INFO] voxctrl: Loading from C:\\Program Files\\VoxCtrl\\x.dll took 1.5 s, 5 MB/s, version 1.0.46";
        let out = log_scrubber().scrub_log(line);
        for kept in [
            "2026-12-18T10:00:00.123+00:00",
            "voxctrl_isolate::model",
            "/dev/input/event4",
            "https://huggingface.co/istupakov/parakeet-tdt/resolve/main/encoder.onnx",
            "crates/voxctrl-server/src/http.rs:944:13",
            "Hermes answered HTTP 404 to /v1/capabilities",
            "http://localhost:8000 and http://localhost:11434 and [::1]:9000",
            "~/.local/share/voxctrl/models and /usr/share/voxctrl and /run/user/1000/voxctrl.sock",
            "C:\\Program Files\\VoxCtrl\\x.dll took 1.5 s, 5 MB/s, version 1.0.46",
        ] {
            assert!(out.contains(kept), "expected {kept:?} in:\n{out}");
        }
        assert!(!out.contains("download=true"), "a query string survived:\n{out}");
    }

    #[test]
    fn a_chosen_name_is_replaced_only_as_a_whole_word() {
        let s = Scrubber::new(None, None).with_word("Echo", "<agent name>");
        assert_eq!(
            s.scrub("Echo said hi; echoes and echo cancellation"),
            "<agent name> said hi; echoes and <agent name> cancellation"
        );
    }

    #[test]
    fn the_real_name_comes_from_the_password_file() {
        let passwd = "root:x:0:0:root:/root:/bin/bash\njane:x:1000:1000:Jane Doe,,,:/home/jane:/bin/bash\n";
        assert_eq!(real_name_words(passwd, "jane"), vec!["Jane", "Doe", "Jane Doe"]);
        assert!(real_name_words(passwd, "nobody").is_empty());
    }
}
