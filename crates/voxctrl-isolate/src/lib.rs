//! Voice isolation: keep one person's voice in a recording and remove
//! everyone else's.
//!
//! The model is [VoxLock](https://github.com/arbazsiddiqui/voxlock)
//! (Apache-2.0), a 27M-parameter causal band-split RNN target-speaker
//! extractor fine-tuned from the REAL-TSE challenge baseline. It comes as two
//! ONNX graphs: `enroll` turns three seconds of the target's voice into a
//! voice (three tensors), and `chunk` takes the recording plus that voice and
//! returns the target alone, frame by frame.
//!
//! ```no_run
//! # fn main() -> anyhow::Result<()> {
//! use voxctrl_isolate::{Isolator, Precision};
//! let isolator = Isolator::load(std::path::Path::new("/models/voxlock"), Precision::Int8, 1, true)?;
//! # let sample = vec![0.0; 16_000 * 10]; let recording = vec![0.0; 16_000 * 5];
//! let voice = isolator.enroll(&sample)?;          // 16 kHz mono, at least 3 s
//! let mine = isolator.isolate(&voice, &recording)?; // same length as the input
//! # Ok(()) }
//! ```

pub mod frames;
pub mod model;

use std::path::Path;
use std::sync::Mutex;

use anyhow::{anyhow, Context, Result};
use ort::session::builder::{GraphOptimizationLevel, SessionBuilder};
use ort::session::{Session, SessionInputValue};
use ort::value::Tensor;

pub use frames::{SAMPLE_LEN, SAMPLE_RATE};
pub use model::{Precision, REVISION};

/// Re-exported for callers that only need to name it in an error.
pub type Error = anyhow::Error;

/// One enrolled voice: what the enrollment graph made of a sample. Cheap to
/// share between threads; build it once per speaker and keep it.
pub struct Voice {
    enroll_n: Tensor<f32>,
    k: Tensor<f32>,
    v: Tensor<f32>,
}

impl std::fmt::Debug for Voice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Voice")
    }
}

/// The two graphs, loaded. Each graph runs one call at a time; the state of a
/// call (the LSTM's `h` and `c`, the overlap-add buffers) is its own, so
/// concurrent callers only take turns and never see each other's audio.
pub struct Isolator {
    /// Where the graphs run: "CPU", or the GPU provider's name.
    device: &'static str,
    enroll: Mutex<Session>,
    chunk: Mutex<Session>,
    /// The LSTM state's shape, read from the chunk graph: `[layers, 32, 256]`.
    state_shape: Vec<usize>,
}

impl Isolator {
    /// Load the graphs for `precision` from `dir` (see [`model::download`]).
    /// `threads` is ONNX Runtime's intra-op thread count; 0 lets it choose.
    /// `gpu` asks for this build's GPU provider ([`gpu_backend`]); when there
    /// is none, or it cannot start, the graphs run on the CPU and
    /// [`device`](Self::device) says so.
    pub fn load(dir: &Path, precision: Precision, threads: usize, gpu: bool) -> Result<Self> {
        let [enroll, chunk] = precision.files();
        let (enroll, on_gpu) = build_session(&dir.join(enroll.name), threads, gpu)?;
        let (chunk, chunk_on_gpu) = build_session(&dir.join(chunk.name), threads, on_gpu)?;
        let device = match (on_gpu && chunk_on_gpu, gpu_backend()) {
            (true, Some(name)) => name,
            _ => "CPU",
        };
        let state_shape = chunk
            .inputs()
            .iter()
            .find(|i| i.name() == "h")
            .and_then(|i| match i.dtype() {
                ort::value::ValueType::Tensor { shape, .. } => {
                    shape.iter().map(|&d| usize::try_from(d).ok()).collect::<Option<Vec<_>>>()
                }
                _ => None,
            })
            .ok_or_else(|| anyhow!("the chunk graph has no fixed-shape 'h' input: not a VoxLock 1.2 model"))?;
        Ok(Self { device, enroll: Mutex::new(enroll), chunk: Mutex::new(chunk), state_shape })
    }

    /// Where the graphs run: "CPU", "CUDA", "CoreML" or "WebGPU".
    pub fn device(&self) -> &'static str {
        self.device
    }

    /// Enroll a voice from a sample of its speaker: 16 kHz mono, at least
    /// three seconds. A longer sample gives its loudest three seconds within
    /// the first thirty.
    pub fn enroll(&self, sample: &[f32]) -> Result<Voice> {
        let sample = frames::fit_sample(sample)?;
        let input = Tensor::from_array(([1_usize, frames::SAMPLE_LEN], sample)).context("build the sample tensor")?;
        let mut session = self.enroll.lock().unwrap_or_else(|p| p.into_inner());
        let out = session.run(vec![("enroll", SessionInputValue::from(input))]).context("run the enrollment graph")?;
        let take = |name: &str| -> Result<Tensor<f32>> {
            let (shape, data) = out[name]
                .try_extract_tensor::<f32>()
                .with_context(|| format!("read the enrollment output '{name}'"))?;
            let dims: Vec<usize> = shape.iter().map(|&d| d as usize).collect();
            Tensor::from_array((dims, data.to_vec())).with_context(|| format!("keep '{name}'"))
        };
        Ok(Voice { enroll_n: take("enroll_n")?, k: take("k")?, v: take("v")? })
    }

    /// The recording with only `voice` left in it: 16 kHz mono in, the same
    /// length out.
    pub fn isolate(&self, voice: &Voice, audio: &[f32]) -> Result<Vec<f32>> {
        self.isolate_until(voice, audio, || false)
    }

    /// [`isolate`](Self::isolate) that gives up, with an [`Error`] that is
    /// [`Stopped`], as soon as `stop` returns true. It is asked between
    /// batches of frames, about every 0.8 s of audio, so a pass nobody needs
    /// any more (a live pass a dictation is waiting behind) ends quickly.
    pub fn isolate_until(&self, voice: &Voice, audio: &[f32], stop: impl Fn() -> bool) -> Result<Vec<f32>> {
        let mut stream = self.stream();
        stream.push(self, voice, audio, &stop)?;
        stream.finish(self, voice, &stop)
    }

    /// Isolation for a recording that arrives in pieces, run as it arrives:
    /// see [`Streaming`].
    pub fn stream(&self) -> Streaming {
        let state_len: usize = self.state_shape.iter().product();
        Streaming { h: vec![0.0; state_len], c: vec![0.0; state_len], frames: frames::Stream::default() }
    }

    /// One batch of frames through the chunk graph, carrying `h` and `c`. The
    /// graph is held only for the batch, so recordings isolating at the same
    /// time take turns batch by batch instead of one waiting for another to end.
    fn run_frames(&self, voice: &Voice, h: &mut Vec<f32>, c: &mut Vec<f32>, wav: &[f32], k: usize) -> Result<Vec<f32>> {
        let feed: Vec<(&str, SessionInputValue)> = vec![
            ("wav", Tensor::from_array(([1_usize, wav.len()], wav.to_vec()))?.into()),
            ("enroll_n", (&voice.enroll_n).into()),
            ("k", (&voice.k).into()),
            ("v", (&voice.v).into()),
            ("h", Tensor::from_array((self.state_shape.clone(), std::mem::take(h)))?.into()),
            ("c", Tensor::from_array((self.state_shape.clone(), std::mem::take(c)))?.into()),
        ];
        let mut session = self.chunk.lock().unwrap_or_else(|p| p.into_inner());
        let out = session.run(feed).context("run the isolation graph")?;
        let (_, fr) = out["frames"].try_extract_tensor::<f32>().context("read the isolated frames")?;
        let frames = fr.to_vec();
        *h = out["h_out"].try_extract_tensor::<f32>().context("read h")?.1.to_vec();
        *c = out["c_out"].try_extract_tensor::<f32>().context("read c")?.1.to_vec();
        debug_assert_eq!(frames.len(), k * frames::NFFT);
        Ok(frames)
    }
}

/// One recording being isolated while it is still arriving: [`push`] each
/// piece as it comes in, [`finish`] when it ends. The result is the same as
/// [`Isolator::isolate`] on the whole recording, but only the last fraction of
/// a second is left to run when the recording ends.
///
/// [`push`]: Streaming::push
/// [`finish`]: Streaming::finish
pub struct Streaming {
    h: Vec<f32>,
    c: Vec<f32>,
    frames: frames::Stream,
}

impl std::fmt::Debug for Streaming {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Streaming({} samples)", self.frames.len())
    }
}

impl Streaming {
    /// Samples pushed so far.
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Add the next piece of the recording and isolate what it completes.
    /// `iso` and `voice` must be the same on every call.
    pub fn push(&mut self, iso: &Isolator, voice: &Voice, audio: &[f32], stop: &dyn Fn() -> bool) -> Result<()> {
        let (h, c) = (&mut self.h, &mut self.c);
        self.frames.push(audio, &mut |wav: &[f32], k: usize| {
            if stop() {
                return Err(Stopped.into());
            }
            iso.run_frames(voice, h, c, wav, k)
        })
    }

    /// The recording has ended: isolate the rest and return all of it.
    pub fn finish(self, iso: &Isolator, voice: &Voice, stop: &dyn Fn() -> bool) -> Result<Vec<f32>> {
        let Streaming { mut h, mut c, frames } = self;
        frames.finish(&mut |wav: &[f32], k: usize| {
            if stop() {
                return Err(Stopped.into());
            }
            iso.run_frames(voice, &mut h, &mut c, wav, k)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("voice isolation was stopped")
    }
}

impl std::error::Error for Stopped {}

/// The GPU execution provider this build can use for voice isolation, if
/// any: "CUDA", "CoreML" or "WebGPU".
pub const fn gpu_backend() -> Option<&'static str> {
    if cfg!(feature = "cuda") {
        Some("CUDA")
    } else if cfg!(feature = "coreml") {
        Some("CoreML")
    } else if cfg!(feature = "webgpu") {
        Some("WebGPU")
    } else {
        None
    }
}

/// Register this build's GPU provider on `builder` when `gpu` is asked;
/// the flag says whether it was.
#[cfg(any(feature = "cuda", feature = "coreml", feature = "webgpu"))]
fn with_gpu(builder: SessionBuilder, gpu: bool) -> (SessionBuilder, bool) {
    if !gpu {
        return (builder, false);
    }
    #[cfg(feature = "cuda")]
    let ep = ort::ep::CUDA::default().build().error_on_failure();
    #[cfg(all(feature = "coreml", not(feature = "cuda")))]
    let ep = ort::ep::CoreML::default().build().error_on_failure();
    #[cfg(all(feature = "webgpu", not(any(feature = "cuda", feature = "coreml"))))]
    let ep = ort::ep::WebGPU::default().build().error_on_failure();
    let name = gpu_backend().unwrap_or("GPU");
    match builder.with_execution_providers([ep]) {
        Ok(with_ep) => {
            tracing::debug!("Voice isolation: {name} execution provider registered");
            (with_ep, true)
        }
        Err(e) => {
            tracing::warn!("Voice isolation: {name} execution provider unavailable ({e}); running on the CPU");
            (e.recover(), false)
        }
    }
}

#[cfg(not(any(feature = "cuda", feature = "coreml", feature = "webgpu")))]
fn with_gpu(builder: SessionBuilder, _gpu: bool) -> (SessionBuilder, bool) {
    (builder, false)
}

/// A session for `path`, on the GPU when `gpu` is asked and this build has
/// one; the flag returned says whether the GPU provider was registered.
fn build_session(path: &Path, threads: usize, gpu: bool) -> Result<(Session, bool)> {
    let env = voxctrl_ort::environment().map_err(|e| anyhow!("ONNX Runtime environment: {e}"))?;
    let mut builder = Session::builder(env)
        .map_err(|e| anyhow!("ort session builder: {e}"))?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|e| anyhow!("set optimization level: {e}"))?;
    if threads > 0 {
        builder = builder.with_intra_threads(threads).map_err(|e| anyhow!("set intra threads: {e}"))?;
    }
    let (mut builder, on_gpu) = with_gpu(builder, gpu);
    let session = builder.commit_from_file(path).with_context(|| format!("load {}", path.display()))?;
    Ok((session, on_gpu))
}

#[cfg(test)]
mod tests {
    //! These need the model. Point `VOXCTRL_ISOLATE_MODEL_DIR` at a folder
    //! holding `enroll.onnx` and `chunk_int8.onnx` to run them; without it
    //! they pass without checking anything, so CI needs no 74 MB download.
    use super::*;

    fn isolator() -> Option<Isolator> {
        let dir = std::env::var_os("VOXCTRL_ISOLATE_MODEL_DIR")?;
        // VOXCTRL_ISOLATE_PRECISION picks another precision than int8 (the
        // files of that precision must be in the folder).
        let precision = std::env::var("VOXCTRL_ISOLATE_PRECISION")
            .ok()
            .map_or(Precision::Int8, |p| Precision::parse(&p).expect("a known precision"));
        Some(Isolator::load(Path::new(&dir), precision, 1, false).expect("load VoxLock"))
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    /// A voiced, vowel-like buzz: a 120 Hz pulse train through two resonances.
    /// Not speech, but enough to drive the graphs end to end.
    fn buzz(n: usize, f0: f32) -> Vec<f32> {
        (0..n)
            .map(|i| {
                let t = i as f32 / 16_000.0;
                let env = 0.5 + 0.5 * (2.0 * std::f32::consts::PI * 3.0 * t).sin();
                env * 0.2
                    * ((2.0 * std::f32::consts::PI * f0 * t).sin()
                        + 0.5 * (2.0 * std::f32::consts::PI * 700.0 * t).sin()
                        + 0.3 * (2.0 * std::f32::consts::PI * 1_200.0 * t).sin())
            })
            .collect()
    }

    #[test]
    fn output_has_the_input_length_and_is_finite() {
        let Some(iso) = isolator() else { return };
        let voice = iso.enroll(&buzz(16_000 * 4, 120.0)).unwrap();
        for n in [300, 16_000, 16_000 * 3 + 77] {
            let out = iso.isolate(&voice, &buzz(n, 120.0)).unwrap();
            assert_eq!(out.len(), n);
            assert!(out.iter().all(|s| s.is_finite()));
        }
    }

    #[test]
    fn digital_silence_stays_silent() {
        let Some(iso) = isolator() else { return };
        let voice = iso.enroll(&buzz(16_000 * 4, 120.0)).unwrap();
        let out = iso.isolate(&voice, &vec![0.0; 16_000 * 2]).unwrap();
        assert!(rms(&out) < 1e-3, "rms {}", rms(&out));
    }

    #[test]
    fn isolating_while_the_audio_arrives_gives_the_whole_recording_result() {
        let Some(iso) = isolator() else { return };
        let voice = iso.enroll(&buzz(16_000 * 4, 120.0)).unwrap();
        let audio = buzz(16_000 * 5 + 333, 120.0);
        let whole = iso.isolate(&voice, &audio).unwrap();
        let mut stream = iso.stream();
        for chunk in audio.chunks(1_600) {
            stream.push(&iso, &voice, chunk, &|| false).unwrap();
        }
        let streamed = stream.finish(&iso, &voice, &|| false).unwrap();
        assert_eq!(streamed.len(), whole.len());
        let worst = streamed.iter().zip(&whole).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(worst < 1e-5, "largest difference {worst}");
    }

    #[test]
    fn a_pass_told_to_stop_stops() {
        let Some(iso) = isolator() else { return };
        let voice = iso.enroll(&buzz(16_000 * 4, 120.0)).unwrap();
        let err = iso.isolate_until(&voice, &buzz(16_000 * 3, 120.0), || true).unwrap_err();
        assert!(err.downcast_ref::<Stopped>().is_some());
    }

    #[test]
    fn a_sample_under_three_seconds_is_refused() {
        let Some(iso) = isolator() else { return };
        assert!(iso.enroll(&vec![0.1; 16_000 * 2]).is_err());
    }
}
