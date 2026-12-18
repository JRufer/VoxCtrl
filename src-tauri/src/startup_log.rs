use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::Context;
use tracing_subscriber::Layer;

pub static STARTUP_COMPLETE: AtomicBool = AtomicBool::new(false);

struct MessageVisitor {
    message: String,
}

impl tracing::field::Visit for MessageVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{:?}", value);
        }
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.message = value.to_string();
        }
    }
}

pub struct StartupErrorLayer {
    writer: Mutex<Writer>,
}

/// Most a single run of the app writes to the log. A device that fails in a
/// loop (an ALSA stream returning `POLLERR` on every poll, say) logs the
/// same warning as fast as it can: one such night filled a log to 1.8 TB.
/// Past this, the run writes one line saying so and nothing more.
pub const MAX_RUN_BYTES: u64 = 16 * 1024 * 1024;

/// A line repeated back to back is written once, then counted, with a line
/// giving the count when something else is logged or every this many copies.
const REPEAT_SUMMARY_EVERY: u64 = 100_000;

struct Writer {
    file: File,
    written: u64,
    /// Target and message of the last line written, and how many times it
    /// has come again since.
    last: Option<(String, String)>,
    repeats: u64,
    full: bool,
}

impl Writer {
    fn write_line(&mut self, timestamp: &str, level: &str, target: &str, msg: &str) {
        if self.full {
            return;
        }
        if self.last.as_ref().is_some_and(|(t, m)| t == target && m == msg) {
            self.repeats += 1;
            if self.repeats.is_multiple_of(REPEAT_SUMMARY_EVERY) {
                let note =
                    format!("{timestamp} [{level}] {target}: (the line above repeated {} times)\n", self.repeats);
                self.repeats = 0;
                self.put(&note);
            }
            return;
        }
        self.flush_repeats(timestamp);
        self.last = Some((target.to_string(), msg.to_string()));
        self.put(&format!("{timestamp} [{level}] {target}: {msg}\n"));
    }

    fn flush_repeats(&mut self, timestamp: &str) {
        if self.repeats > 0 {
            let target = self.last.as_ref().map_or("", |(t, _)| t.as_str()).to_string();
            let note = format!("{timestamp} [INFO] {target}: (the line above repeated {} more times)\n", self.repeats);
            self.repeats = 0;
            self.put(&note);
        }
    }

    fn put(&mut self, line: &str) {
        if self.written + line.len() as u64 > MAX_RUN_BYTES {
            self.full = true;
            let _ = self.file.write_all(
                format!(
                    "{} [WARN] voxctrl_app_lib::startup_log: this log is full for this run of VoxCtrl; nothing more is written until it restarts\n",
                    chrono::Utc::now().to_rfc3339()
                )
                .as_bytes(),
            );
            let _ = self.file.flush();
            return;
        }
        self.written += line.len() as u64;
        let _ = self.file.write_all(line.as_bytes());
        let _ = self.file.flush();
    }
}

/// Past this size the log is cut back to its last [`KEEP_BYTES`] when the app
/// starts. It is opened for appending and was never trimmed, so on a machine
/// that logs a warning now and then it grew for as long as VoxCtrl was
/// installed. Bug reports only ever read its last 64 KB.
pub const MAX_LOG_BYTES: u64 = 1024 * 1024;
pub const KEEP_BYTES: usize = 256 * 1024;

/// Cut the log at `path` back to its last `keep` bytes, starting at a line,
/// if it is larger than `max`. Errors are ignored: a log that cannot be
/// trimmed is still better appended to than not opened.
pub fn trim_log(path: &std::path::Path, max: u64, keep: usize) {
    let Ok(meta) = std::fs::metadata(path) else { return };
    if meta.len() <= max {
        return;
    }
    // Only the end is read: the whole file can be far larger than memory
    // (a log that reached 1.8 TB was never trimmed, because reading it whole
    // failed).
    let Ok(mut file) = File::open(path) else { return };
    let from = meta.len().saturating_sub(keep as u64);
    if file.seek(SeekFrom::Start(from)).is_err() {
        return;
    }
    let mut bytes = Vec::with_capacity(keep);
    if file.take(keep as u64).read_to_end(&mut bytes).is_err() {
        return;
    }
    // Begin after the first line break inside the kept part, so no line is cut in two.
    let start = if from == 0 { 0 } else { bytes.iter().position(|&b| b == b'\n').map_or(0, |i| i + 1) };
    let partial = path.with_extension("log.part");
    if std::fs::write(&partial, &bytes[start..]).is_ok() {
        let _ = std::fs::rename(&partial, path);
    }
}

impl StartupErrorLayer {
    pub fn new(path: std::path::PathBuf) -> std::io::Result<Self> {
        trim_log(&path, MAX_LOG_BYTES, KEEP_BYTES);
        let file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Self { writer: Mutex::new(Writer { file, written: 0, last: None, repeats: 0, full: false }) })
    }
}

impl<S: Subscriber> Layer<S> for StartupErrorLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let metadata = event.metadata();
        let level = metadata.level();

        let mut visitor = MessageVisitor { message: String::new() };
        event.record(&mut visitor);

        let msg = visitor.message;

        // Apply strict filtering rules to prevent any user text from leaking into the log.
        let lower_msg = msg.to_lowercase();
        if lower_msg.contains("received transcription")
            || lower_msg.contains("delivered target_id")
            || lower_msg.contains("transcribe")
            || lower_msg.contains("transcription")
            || lower_msg.contains("speaking")
            || lower_msg.contains("speak")
            || lower_msg.contains("openai")
            || lower_msg.contains("payload")
            || lower_msg.contains("status-tick")
        {
            return;
        }

        let is_error_or_warn = *level == tracing::Level::ERROR || *level == tracing::Level::WARN;
        let is_startup = !STARTUP_COMPLETE.load(Ordering::SeqCst);

        if is_error_or_warn || (is_startup && *level == tracing::Level::INFO) {
            let timestamp = chrono::Utc::now().to_rfc3339();
            if let Ok(mut writer) = self.writer.lock() {
                writer.write_line(&timestamp, level.as_str(), metadata.target(), &msg);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_log_is_cut_back_to_whole_lines_and_a_small_one_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("startup_errors.log");
        let lines: String = (0..1000).map(|i| format!("line {i:04}\n")).collect();
        std::fs::write(&path, &lines).unwrap();

        trim_log(&path, lines.len() as u64, 100);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), lines, "not over the limit: untouched");

        trim_log(&path, 1000, 100);
        let kept = std::fs::read_to_string(&path).unwrap();
        assert!(kept.len() <= 100, "{}", kept.len());
        assert!(kept.starts_with("line "), "starts at a whole line: {kept:?}");
        assert!(kept.ends_with("line 0999\n"));
        assert!(!dir.path().join("startup_errors.log.part").exists());
    }

    #[test]
    fn a_log_far_larger_than_memory_is_still_cut_back() {
        // Sparse: 64 GB on paper, a few bytes on disk. Reading it whole is
        // what used to fail and leave it as it was.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("startup_errors.log");
        let file = File::create(&path).unwrap();
        file.set_len(64 << 30).unwrap();
        drop(file);
        let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"older line\nnewest line\n").unwrap();
        drop(file);

        trim_log(&path, MAX_LOG_BYTES, 16);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "newest line\n");
    }

    fn writer(dir: &tempfile::TempDir) -> (Writer, std::path::PathBuf) {
        let path = dir.path().join("startup_errors.log");
        let file = std::fs::OpenOptions::new().create(true).append(true).open(&path).unwrap();
        (Writer { file, written: 0, last: None, repeats: 0, full: false }, path)
    }

    #[test]
    fn a_line_repeated_back_to_back_is_written_once_and_counted() {
        let dir = tempfile::tempdir().unwrap();
        let (mut w, path) = writer(&dir);
        for _ in 0..1000 {
            w.write_line("t", "WARN", "voxctrl_audio", "Audio stream error: POLLERR");
        }
        w.write_line("t", "WARN", "voxctrl_audio", "something else");
        let log = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            log,
            "t [WARN] voxctrl_audio: Audio stream error: POLLERR\n\
             t [INFO] voxctrl_audio: (the line above repeated 999 more times)\n\
             t [WARN] voxctrl_audio: something else\n"
        );
    }

    #[test]
    fn one_run_stops_writing_at_its_limit() {
        let dir = tempfile::tempdir().unwrap();
        let (mut w, path) = writer(&dir);
        let long = "x".repeat(1000);
        for i in 0..(MAX_RUN_BYTES / 1000 + 100) {
            w.write_line("t", "WARN", "a", &format!("{i} {long}"));
        }
        let len = std::fs::metadata(&path).unwrap().len();
        assert!(len <= MAX_RUN_BYTES + 200, "{len}");
        assert!(std::fs::read_to_string(&path).unwrap().trim_end().ends_with("until it restarts"));
    }
}
