//! The Windows tray icon, drawn at the size it is shown. The artwork the other
//! desktops get is a detailed 640-pixel picture, which Windows squeezes into 16
//! to 32 pixels: its ring, wave and network blur together.

/// What the icon shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Ready,
    Recording,
    Offline,
    /// One of [`FRAMES`] steps of a band moving up the microphone.
    Processing(usize),
}

pub const FRAMES: usize = 6;

type Rgb = [u8; 3];

const RED: [Rgb; 2] = [[255, 77, 77], [205, 20, 20]];
const BLUE: [Rgb; 2] = [[0, 212, 255], [0, 120, 180]];
const AMBER: [Rgb; 2] = [[255, 176, 32], [217, 119, 6]];
const INK: [Rgb; 2] = [[255, 255, 255], [26, 26, 26]];

/// The colour at a point of a 16 by 16 drawing, or `None` where it is clear.
/// Edges that matter sit on whole numbers, to be sharp at 16 pixels.
fn colour_at(x: f32, y: f32, look: Look, light: bool) -> Option<Rgb> {
    let pick = |pair: [Rgb; 2]| pair[usize::from(light)];
    let far = |cx: f32, cy: f32| ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();

    // The offline badge, with a clear rim to part it from the microphone.
    if look == Look::Offline {
        let d = far(12.0, 12.0);
        if d < 4.0 {
            return Some(pick(AMBER));
        }
        // The end of the holder above it would be left as a speck.
        if d < 5.0 || (x > 11.5 && y < 9.0) {
            return None;
        }
    }
    // The microphone: a capsule from 5 to 11 across.
    let d = far(8.0, y.clamp(4.0, 7.0));
    if d < 3.0 {
        return Some(match look {
            Look::Recording => pick(RED),
            Look::Processing(step) => {
                let middle = 10.0 - 9.0 * (step % FRAMES) as f32 / (FRAMES - 1) as f32;
                pick(if (y - middle).abs() < 2.0 { BLUE } else { INK })
            }
            _ => pick(INK),
        });
    }
    // Its holder, stem and foot.
    let d = far(8.0, 7.0);
    let holder = if y > 7.0 { (4.4..6.0).contains(&d) } else { y > 6.0 && (4.4..6.0).contains(&(x - 8.0).abs()) };
    let stem = (7.0..9.0).contains(&x) && (12.5..14.5).contains(&y);
    let foot = (5.0..11.0).contains(&x) && (14.0..16.0).contains(&y);
    (holder || stem || foot).then(|| pick(INK))
}

/// The icon as `size` by `size` RGBA pixels, for a light or a dark taskbar.
pub fn draw(look: Look, size: u32, light: bool) -> Vec<u8> {
    const SAMPLES: u32 = 8;
    let step = 16.0 / (size * SAMPLES) as f32;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let (mut sum, mut hits) = ([0u32; 3], 0u32);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = ((px * SAMPLES + sx) as f32 + 0.5) * step;
                    let y = ((py * SAMPLES + sy) as f32 + 0.5) * step;
                    if let Some(colour) = colour_at(x, y, look, light) {
                        hits += 1;
                        for (total, c) in sum.iter_mut().zip(colour) {
                            *total += u32::from(c);
                        }
                    }
                }
            }
            rgba.extend(sum.map(|total| (total / hits.max(1)) as u8));
            rgba.push((hits * 255 / (SAMPLES * SAMPLES)) as u8);
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(icon: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * size + x) * 4) as usize;
        [icon[at], icon[at + 1], icon[at + 2], icon[at + 3]]
    }

    #[test]
    fn it_fills_its_size_and_stands_out_on_both_taskbars() {
        for size in [16, 20, 24, 28, 32, 48] {
            let (on_dark, on_light) = (draw(Look::Ready, size, false), draw(Look::Ready, size, true));
            assert_eq!(on_dark.len() as u32, size * size * 4);
            let middle = size / 2;
            assert_eq!(pixel(&on_dark, size, middle, middle / 2), [255, 255, 255, 255]);
            assert_eq!(pixel(&on_light, size, middle, middle / 2), [26, 26, 26, 255]);
            assert_eq!(pixel(&on_light, size, 0, 0)[3], 0, "the corner is clear");
        }
    }

    #[test]
    fn every_state_looks_different() {
        let mut looks = vec![Look::Ready, Look::Recording, Look::Offline];
        looks.extend((0..FRAMES).map(Look::Processing));
        for light in [false, true] {
            let icons: Vec<_> = looks.iter().map(|look| draw(*look, 16, light)).collect();
            for (i, a) in icons.iter().enumerate() {
                assert!(icons[i + 1..].iter().all(|b| a != b), "{:?} has a twin", looks[i]);
            }
        }
    }
}
