//! Echo cancellation for a hands-free conversation with the agent
//! (`features.hands_free_echo_cancel`, docs/voice-commands.md "Talking with
//! the agent hands-free").
//!
//! While the agent's reply plays from the speakers, the microphone hears it.
//! Without help the reply would be transcribed as the person's next turn, so
//! the microphone is muted while it plays, and nobody can talk over it. With
//! PipeWire's echo canceller the reply is taken out of the microphone's audio
//! and the person can still be heard: talking over the reply stops it.
//!
//! VoxCtrl doesn't change the person's audio setup for this. For the length
//! of the conversation it runs its own PipeWire client (`pipewire -c` with a
//! config that loads `libpipewire-module-echo-cancel` in monitor mode: the
//! reference is whatever the default output plays, so the reply is cancelled
//! wherever it is played), and records the cancelled microphone with `parec`.
//! Both stop with the conversation's recording. The canceller listens through
//! the system's default microphone.
//!
//! Needs PipeWire 0.3.60 or newer (monitor mode) with its PulseAudio server,
//! and `parec` (pulseaudio-utils). [`support`] says why when it can't run.

use std::time::Duration;

/// PipeWire's version with echo-cancel monitor mode.
const MIN_PIPEWIRE: (u32, u32, u32) = (0, 3, 60);
/// The echo-cancelled microphone's node name.
const SOURCE_NAME: &str = "voxctrl_echo_cancel_source";

/// Whether echo cancellation can run here; the reason in words when not.
pub fn support() -> Result<(), String> {
    imp::support()
}

/// A running echo canceller and the recording of its output.
pub struct EchoCancel {
    inner: imp::Running,
}

impl EchoCancel {
    /// Start the canceller and wait (up to a few seconds) for its microphone
    /// to be there. Blocking: call it off the audio thread.
    pub fn start() -> anyhow::Result<Self> {
        Ok(EchoCancel { inner: imp::Running::start()? })
    }

    /// Echo-cancelled samples (16 kHz mono) recorded since the last call.
    /// `None` once the canceller has stopped by itself.
    pub fn take(&self) -> Option<Vec<f32>> {
        self.inner.take()
    }
}

/// The audio thread's view of the canceller for one recording: started in the
/// background when the conversation begins, then fed from until the recording
/// stops (dropping it stops the canceller).
#[derive(Default)]
pub(crate) enum Session {
    #[default]
    Off,
    Starting(crossbeam_channel::Receiver<anyhow::Result<EchoCancel>>),
    Live(EchoCancel),
    /// It could not start, or stopped: the reply is muted instead.
    Failed,
}

impl Session {
    /// Start the canceller in the background, once per recording.
    pub(crate) fn start(&mut self) {
        if !matches!(self, Session::Off) {
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        std::thread::Builder::new()
            .name("echo-cancel-start".into())
            .spawn(move || {
                let _ = tx.send(EchoCancel::start());
            })
            .ok();
        *self = Session::Starting(rx);
    }

    /// The recording's audio for this chunk: the echo-cancelled microphone
    /// once the canceller is live (it replaces `chunk`), else `chunk` itself.
    /// The second value says whether the audio is echo-cancelled.
    pub(crate) fn audio(&mut self, chunk: Vec<f32>) -> (Vec<f32>, bool) {
        if let Session::Starting(rx) = self {
            match rx.try_recv() {
                Ok(Ok(ec)) => {
                    tracing::info!("Echo cancellation on: talking over the agent's reply stops it");
                    // What it recorded while starting is older than `chunk`.
                    let _ = ec.take();
                    *self = Session::Live(ec);
                }
                Ok(Err(e)) => {
                    tracing::warn!("Echo cancellation could not start ({e:#}); the reply mutes the microphone");
                    *self = Session::Failed;
                }
                Err(crossbeam_channel::TryRecvError::Empty) => {}
                Err(crossbeam_channel::TryRecvError::Disconnected) => *self = Session::Failed,
            }
        }
        if let Session::Live(ec) = self {
            match ec.take() {
                Some(samples) => return (samples, true),
                None => {
                    tracing::warn!("Echo cancellation stopped; the reply mutes the microphone");
                    *self = Session::Failed;
                }
            }
        }
        (chunk, false)
    }
}

/// "pipewire\nCompiled with libpipewire 1.0.5\nLinked with libpipewire 1.0.5"
/// → the linked (else compiled) version.
fn parse_pipewire_version(out: &str) -> Option<(u32, u32, u32)> {
    let line = out
        .lines()
        .find(|l| l.starts_with("Linked with"))
        .or_else(|| out.lines().find(|l| l.contains("libpipewire")))?;
    let version = line.split_whitespace().last()?;
    let mut parts = version.split('.').map(|p| p.trim().parse::<u32>().ok());
    Some((parts.next()??, parts.next()??, parts.next().flatten().unwrap_or(0)))
}

/// The client config that loads the canceller. Monitor mode: the reference is
/// the default output's monitor, so nothing has to be played to a special sink.
fn client_config() -> String {
    format!(
        r#"# Written by VoxCtrl for a hands-free conversation; removed when it ends.
context.properties = {{
    log.level = 0
}}
context.spa-libs = {{
    audio.convert.* = audioconvert/libspa-audioconvert
    support.*       = support/libspa-support
}}
context.modules = [
    {{ name = libpipewire-module-rt args = {{ }} flags = [ ifexists nofail ] }}
    {{ name = libpipewire-module-protocol-native }}
    {{ name = libpipewire-module-client-node }}
    {{ name = libpipewire-module-adapter }}
    {{ name = libpipewire-module-echo-cancel
        args = {{
            monitor.mode = true
            audio.channels = 1
            audio.position = [ MONO ]
            capture.props = {{
                node.name = "voxctrl_echo_cancel_capture"
                node.description = "VoxCtrl echo cancel (microphone)"
            }}
            source.props = {{
                node.name = "{SOURCE_NAME}"
                node.description = "VoxCtrl echo-cancelled microphone"
                priority.session = 1
                priority.driver = 1
            }}
            sink.props = {{
                node.name = "voxctrl_echo_cancel_reference"
                node.description = "VoxCtrl echo cancel (what is playing)"
            }}
        }}
    }}
]
"#
    )
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::io::Read;
    use std::process::{Child, Command, Stdio};

    fn run(cmd: &str, args: &[&str]) -> Option<String> {
        let out = Command::new(cmd).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    pub fn support() -> Result<(), String> {
        let Some(version) = run("pipewire", &["--version"]) else {
            return Err("Needs PipeWire, which wasn't found.".into());
        };
        match parse_pipewire_version(&version) {
            Some(v) if v >= MIN_PIPEWIRE => {}
            Some((a, b, c)) => return Err(format!("Needs PipeWire 0.3.60 or newer; this is {a}.{b}.{c}.")),
            None => return Err("Couldn't tell which PipeWire this is.".into()),
        }
        let server = run("pactl", &["info"]).unwrap_or_default();
        if !server.contains("PipeWire") {
            return Err("Needs PipeWire's PulseAudio server (pipewire-pulse) and pactl.".into());
        }
        if run("parec", &["--version"]).is_none() {
            return Err("Needs parec (the pulseaudio-utils package).".into());
        }
        Ok(())
    }

    pub struct Running {
        pipewire: Child,
        parec: Child,
        rx: crossbeam_channel::Receiver<Vec<f32>>,
        conf: std::path::PathBuf,
    }

    impl Running {
        pub fn start() -> anyhow::Result<Self> {
            support().map_err(|e| anyhow::anyhow!(e))?;
            let dir =
                std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
            let conf = dir.join(format!("voxctrl-echo-cancel-{}.conf", std::process::id()));
            std::fs::write(&conf, client_config())?;
            let mut pipewire = Command::new("pipewire")
                .arg("-c")
                .arg(&conf)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            // Wait for the cancelled microphone to appear.
            let deadline = std::time::Instant::now() + Duration::from_secs(4);
            loop {
                if let Ok(Some(status)) = pipewire.try_wait() {
                    let _ = std::fs::remove_file(&conf);
                    anyhow::bail!("the PipeWire echo canceller exited ({status})");
                }
                let sources = run("pactl", &["list", "short", "sources"]).unwrap_or_default();
                if sources.lines().any(|l| l.split_whitespace().nth(1) == Some(SOURCE_NAME)) {
                    break;
                }
                if std::time::Instant::now() > deadline {
                    let _ = pipewire.kill();
                    let _ = pipewire.wait();
                    let _ = std::fs::remove_file(&conf);
                    anyhow::bail!("the echo-cancelled microphone didn't appear");
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let parec = Command::new("parec")
                .args([
                    &format!("--device={SOURCE_NAME}"),
                    "--format=float32le",
                    "--rate=16000",
                    "--channels=1",
                    "--raw",
                    "--latency-msec=30",
                    "--client-name=VoxCtrl",
                    "--stream-name=Hands-free conversation",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn();
            let mut parec = match parec {
                Ok(p) => p,
                Err(e) => {
                    let _ = pipewire.kill();
                    let _ = pipewire.wait();
                    let _ = std::fs::remove_file(&conf);
                    return Err(e.into());
                }
            };
            let mut stdout = parec.stdout.take().expect("piped above");
            let (tx, rx) = crossbeam_channel::unbounded();
            std::thread::Builder::new().name("echo-cancel-read".into()).spawn(move || {
                let mut buf = [0u8; 4 * 320];
                let mut held: Vec<u8> = Vec::new();
                loop {
                    match stdout.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            held.extend_from_slice(&buf[..n]);
                            let whole = held.len() / 4 * 4;
                            let samples: Vec<f32> = held[..whole]
                                .chunks_exact(4)
                                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                                .collect();
                            held.drain(..whole);
                            if tx.send(samples).is_err() {
                                break;
                            }
                        }
                    }
                }
            })?;
            Ok(Running { pipewire, parec, rx, conf })
        }

        pub fn take(&self) -> Option<Vec<f32>> {
            let mut out = Vec::new();
            loop {
                match self.rx.try_recv() {
                    Ok(samples) => out.extend(samples),
                    Err(crossbeam_channel::TryRecvError::Empty) => return Some(out),
                    Err(crossbeam_channel::TryRecvError::Disconnected) => {
                        return (!out.is_empty()).then_some(out);
                    }
                }
            }
        }
    }

    impl Drop for Running {
        fn drop(&mut self) {
            for child in [&mut self.parec, &mut self.pipewire] {
                let _ = child.kill();
                let _ = child.wait();
            }
            let _ = std::fs::remove_file(&self.conf);
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    pub fn support() -> Result<(), String> {
        Err("Echo cancellation uses PipeWire, so it is only on Linux.".into())
    }

    pub struct Running;

    impl Running {
        pub fn start() -> anyhow::Result<Self> {
            anyhow::bail!("echo cancellation is only on Linux")
        }

        pub fn take(&self) -> Option<Vec<f32>> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_pipewire_versions() {
        let out = "pipewire\nCompiled with libpipewire 1.0.5\nLinked with libpipewire 1.0.5\n";
        assert_eq!(parse_pipewire_version(out), Some((1, 0, 5)));
        let old = "pipewire\nCompiled with libpipewire 0.3.48\nLinked with libpipewire 0.3.48\n";
        assert!(parse_pipewire_version(old).unwrap() < MIN_PIPEWIRE);
        assert!(parse_pipewire_version("0.3.60").is_none());
        assert_eq!(parse_pipewire_version("Compiled with libpipewire 0.3.65"), Some((0, 3, 65)));
    }

    #[test]
    fn the_client_config_loads_the_canceller_in_monitor_mode() {
        let conf = client_config();
        assert!(conf.contains("libpipewire-module-echo-cancel"));
        assert!(conf.contains("monitor.mode = true"));
        assert!(conf.contains(SOURCE_NAME));
    }
}
