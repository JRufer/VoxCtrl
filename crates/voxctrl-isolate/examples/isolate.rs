//! Try voice isolation on files, without the server:
//!
//! ```sh
//! cargo run --release -p voxctrl-isolate --example isolate -- \
//!     <model dir> <your voice sample> <recording> <output> [int8|int8-full|fp16|fp32]
//! ```
//!
//! Files are 16 kHz mono: 16-bit PCM `.wav`, or raw little-endian `.f32`.
//! The model folder must hold the precision's two files; the server
//! downloads them to `~/.local/share/voxctrl/models/voxlock/<revision>/`.
//!
//! It isolates the recording whole, then again as it would arrive while
//! someone talks (100 ms at a time), and says how long was left to do once
//! it ended and how far the two results differ.

use std::path::Path;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use voxctrl_isolate::{Isolator, Precision};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 4 {
        bail!("usage: isolate <model dir> <voice sample> <recording> <output> [precision]");
    }
    let precision = match args.get(4) {
        Some(p) => Precision::parse(p).context("precision is int8, int8-full, fp16 or fp32")?,
        None => Precision::Int8,
    };
    let isolator = Isolator::load(Path::new(&args[0]), precision, 1, true)?;
    println!("running on {}", isolator.device());
    let sample = read(&args[1])?;
    let recording = read(&args[2])?;

    let t = Instant::now();
    let voice = isolator.enroll(&sample)?;
    let enroll_ms = t.elapsed().as_millis();
    let t = Instant::now();
    let out = isolator.isolate(&voice, &recording)?;
    let secs = recording.len() as f64 / 16_000.0;
    let took = t.elapsed().as_secs_f64();
    println!("enroll {enroll_ms} ms; isolated {secs:.1} s in {took:.2} s (real-time factor {:.2})", took / secs);

    // The same recording as it would arrive from a microphone, 100 ms at a
    // time: how long is left once it ends, and is the result the same?
    let mut stream = isolator.stream();
    for piece in recording.chunks(1_600) {
        stream.push(&isolator, &voice, piece, &|| false)?;
    }
    let t = Instant::now();
    let streamed = stream.finish(&isolator, &voice, &|| false)?;
    let worst = streamed.iter().zip(&out).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    println!(
        "isolated while arriving: {:.0} ms left after the end; largest difference from the whole-recording result {worst:.1e}",
        t.elapsed().as_secs_f64() * 1000.0
    );
    write(&args[3], &out)
}

fn read(path: &str) -> Result<Vec<f32>> {
    let bytes = std::fs::read(path).with_context(|| format!("read {path}"))?;
    if path.ends_with(".f32") {
        return Ok(bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect());
    }
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        bail!("{path}: not a WAV file");
    }
    // Walk the chunks for `fmt ` and `data`.
    let (mut at, mut fmt, mut data) = (12, None, None);
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let len = u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]]) as usize;
        let body = &bytes[at + 8..(at + 8 + len).min(bytes.len())];
        match id {
            b"fmt " => fmt = Some(body),
            b"data" => data = Some(body),
            _ => {}
        }
        at += 8 + len + (len & 1);
    }
    let (fmt, data) = (fmt.context("no fmt chunk")?, data.context("no data chunk")?);
    let channels = u16::from_le_bytes([fmt[2], fmt[3]]);
    let rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
    let bits = u16::from_le_bytes([fmt[14], fmt[15]]);
    if channels != 1 || rate != 16_000 || bits != 16 {
        bail!("{path}: needs 16 kHz mono 16-bit PCM (got {rate} Hz, {channels} channels, {bits} bits)");
    }
    Ok(data.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32_768.0).collect())
}

fn write(path: &str, samples: &[f32]) -> Result<()> {
    let bytes: Vec<u8> = if path.ends_with(".f32") {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    } else {
        let data: Vec<u8> =
            samples.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes()).collect();
        let mut wav = Vec::with_capacity(44 + data.len());
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&16_000u32.to_le_bytes());
        wav.extend_from_slice(&32_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend(data);
        wav
    };
    std::fs::write(path, bytes).with_context(|| format!("write {path}"))
}
