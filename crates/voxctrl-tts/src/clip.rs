//! Voice clips: reading a `.wav`, cutting a long one where the speaker
//! pauses, and writing one back.
//!
//! The server has no audio library, so the few WAV forms recorders write are
//! read here: PCM of 8 to 32 bits and 32- or 64-bit float, any channels.

use anyhow::{bail, Context, Result};

/// A recording mixed down to one channel.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub samples: Vec<f32>,
    pub rate: u32,
}

impl Clip {
    pub fn read(path: &std::path::Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
        Self::from_wav(&bytes)
    }

    pub fn from_wav(bytes: &[u8]) -> Result<Self> {
        const UNREADABLE: &str = "VoxCtrl can't read this .wav file. Save it as a 16-bit PCM .wav and try again.";
        if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
            bail!("This is not a .wav file.");
        }
        let u16_at = |b: &[u8], at: usize| u16::from_le_bytes([b[at], b[at + 1]]);
        let (mut format, mut channels, mut rate, mut bits) = (0u16, 0usize, 0u32, 0u16);
        let mut at = 12;
        while at + 8 <= bytes.len() {
            let len = u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]]) as usize;
            let body = &bytes[at + 8..];
            // A recorder that was cut off, or that streams, leaves a length
            // past the end or none: what is there is the audio.
            let whole = &body[..len.min(body.len())];
            match &bytes[at..at + 4] {
                b"fmt " if whole.len() >= 16 => {
                    format = u16_at(whole, 0);
                    channels = u16_at(whole, 2) as usize;
                    rate = u32::from_le_bytes([whole[4], whole[5], whole[6], whole[7]]);
                    bits = u16_at(whole, 14);
                    if format == 0xFFFE && whole.len() >= 26 {
                        format = u16_at(whole, 24);
                    }
                }
                b"data" => {
                    let data = if len == 0 { body } else { whole };
                    let one: fn(&[u8]) -> f32 = match (format, bits) {
                        (1, 8) => |b| (f32::from(b[0]) - 128.0) / 128.0,
                        (1, 16) => |b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0,
                        (1, 24) => |b| (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0,
                        (1, 32) => |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0,
                        (3, 32) => |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                        (3, 64) => |b| f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as f32,
                        _ => bail!(UNREADABLE),
                    };
                    if channels == 0 || !(8_000..=192_000).contains(&rate) {
                        bail!(UNREADABLE);
                    }
                    let width = usize::from(bits / 8);
                    let samples: Vec<f32> = data
                        .chunks_exact(width * channels)
                        .map(|frame| frame.chunks_exact(width).map(one).sum::<f32>() / channels as f32)
                        .map(|s| if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 })
                        .collect();
                    if samples.is_empty() {
                        bail!("This .wav file has no sound in it.");
                    }
                    return Ok(Self { samples, rate });
                }
                _ => {}
            }
            at = at.saturating_add(8 + len + len % 2);
        }
        bail!(UNREADABLE)
    }

    pub fn seconds(&self) -> f32 {
        self.samples.len() as f32 / self.rate as f32
    }

    /// At most `max` seconds of it: a longer clip ends in the last pause
    /// between half of `max` and `max`, so that no word is cut in half and
    /// the words written down for it fit. A pause is a moment about as quiet
    /// as the quietest one. The same clip is always cut in the same place.
    pub fn cut_to(mut self, max: f32) -> Self {
        let rate = self.rate as usize;
        let most = (max * self.rate as f32) as usize;
        if self.samples.len() <= most {
            return self;
        }
        let (window, step) = (rate / 5, rate / 50);
        let first = most / 2;
        let energy: Vec<f64> = (first..=most - window)
            .step_by(step)
            .map(|at| self.samples[at..at + window].iter().map(|s| f64::from(*s) * f64::from(*s)).sum())
            .collect();
        let quietest = energy.iter().copied().fold(f64::INFINITY, f64::min);
        // Within 6 dB of the quietest, or below -46 dBFS.
        let pause = (quietest * 4.0).max(window as f64 * 0.005 * 0.005);
        let last = energy.iter().rposition(|e| *e <= pause).unwrap_or(energy.len() - 1);
        self.samples.truncate(first + step * last + window / 2);
        self
    }

    /// As a 16-bit mono `.wav`.
    pub fn to_wav(&self) -> Vec<u8> {
        let pcm: Vec<u8> = self.samples.iter().flat_map(|s| ((s * 32767.0) as i16).to_le_bytes()).collect();
        crate::synth::pcm16_to_wav(&pcm, self.rate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(format: u16, bits: u16, channels: u16, data: &[u8]) -> Vec<u8> {
        let mut w = b"RIFF\0\0\0\0WAVELIST\x03\0\0\0abc\0fmt \x10\0\0\0".to_vec();
        w.extend(format.to_le_bytes());
        w.extend(channels.to_le_bytes());
        w.extend(16_000u32.to_le_bytes());
        w.extend([0; 6]);
        w.extend(bits.to_le_bytes());
        w.extend(b"data");
        w.extend((data.len() as u32).to_le_bytes());
        w.extend(data);
        w
    }

    #[test]
    fn the_forms_recorders_write_are_read() {
        let half = |bytes: Vec<u8>, format, bits| {
            let clip = Clip::from_wav(&wav(format, bits, 1, &bytes)).unwrap();
            assert_eq!(clip.rate, 16_000);
            assert!((clip.samples[0] - 0.5).abs() < 0.001, "{format}/{bits}: {:?}", clip.samples);
        };
        half(vec![192], 1, 8);
        half(16_384i16.to_le_bytes().to_vec(), 1, 16);
        half(vec![0, 0, 0x40], 1, 24);
        half(0x4000_0000i32.to_le_bytes().to_vec(), 1, 32);
        half(0.5f32.to_le_bytes().to_vec(), 3, 32);
        half(0.5f64.to_le_bytes().to_vec(), 3, 64);
        // Two channels become one.
        let stereo: Vec<u8> = [16_384i16, 0].iter().flat_map(|s| s.to_le_bytes()).collect();
        assert_eq!(Clip::from_wav(&wav(1, 16, 2, &stereo)).unwrap().samples, vec![0.25]);
    }

    #[test]
    fn what_cannot_be_read_says_so() {
        assert!(Clip::from_wav(b"ID3").unwrap_err().to_string().contains("not a .wav"));
        assert!(Clip::from_wav(&wav(85, 0, 1, &[1, 2])).unwrap_err().to_string().contains("16-bit PCM"));
        assert!(Clip::from_wav(&wav(1, 16, 1, &[])).unwrap_err().to_string().contains("no sound"));
        // A broken header must not panic.
        let whole = wav(1, 16, 1, &[1, 2, 3, 4]);
        for n in 0..whole.len() {
            let _ = Clip::from_wav(&whole[..n]);
        }
    }

    #[test]
    fn a_long_clip_ends_in_a_pause() {
        let rate = 16_000;
        let mut samples: Vec<f32> = (0..rate * 14).map(|i| (i as f32 * 0.2).sin() * 0.3).collect();
        samples[rate * 7..rate * 7 + rate / 2].fill(0.0);
        let clip = Clip { samples, rate: rate as u32 };
        let cut = clip.clone().cut_to(10.0);
        assert!((7.0..7.5).contains(&cut.seconds()), "{}", cut.seconds());
        assert_eq!(cut.clone().cut_to(10.0), cut, "a short one is left alone");
        assert_eq!(Clip::from_wav(&cut.to_wav()).unwrap().samples.len(), cut.samples.len());
    }
}
