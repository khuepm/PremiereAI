//! Transitions between two opaque frames ([`premiere_core::TransitionKind`]).

use super::raster::{self, View, lerp2, scale_px};
use premiere_core::{Easing, Transform2D, TransitionKind};
use rayon::prelude::*;

/// Combines `from` (outgoing) into `to_out` (holds the incoming frame on
/// entry, the result on exit). `progress` is linear 0..=1; motion-based
/// transitions apply ease-in-out themselves.
pub fn combine(kind: TransitionKind, progress: f32, from: &[u8], to_out: &mut [u8], w: u32, h: u32) {
    let p = progress.clamp(0.0, 1.0);
    let e = Easing::EaseInOut.apply(p);
    let row = w as usize * 4;
    match kind {
        TransitionKind::Cut => {
            if p < 0.5 {
                to_out.copy_from_slice(from);
            }
        }
        TransitionKind::Crossfade => mix(from, to_out, p),
        TransitionKind::DipToBlack => {
            if p < 0.5 {
                let k = ((1.0 - 2.0 * p) * 256.0).round() as u32;
                map_pixels(to_out, from, |_, f| scale_px(f, k) | 0xff00_0000);
            } else {
                let k = ((2.0 * p - 1.0) * 256.0).round() as u32;
                map_pixels(to_out, &[], |t, _| scale_px(t, k) | 0xff00_0000);
            }
        }
        TransitionKind::SlideLeft | TransitionKind::SlideRight => {
            // Outgoing frame is pushed out while the incoming one slides in.
            let s = ((e * w as f32).round() as usize).min(w as usize);
            to_out.par_chunks_mut(row).zip(from.par_chunks(row)).for_each(|(o, f)| {
                let (s4, rest) = (s * 4, row - s * 4);
                if kind == TransitionKind::SlideLeft {
                    // [from[s..w] | to[0..s]]
                    o.copy_within(0..s4, rest);
                    o[..rest].copy_from_slice(&f[s4..]);
                } else {
                    // [to[w-s..w] | from[0..w-s]]
                    o.copy_within(rest.., 0);
                    o[s4..].copy_from_slice(&f[..rest]);
                }
            });
        }
        TransitionKind::SlideUp => {
            let s = ((e * h as f32).round() as usize).min(h as usize);
            let (sb, rest) = (s * row, (h as usize - s) * row);
            to_out.copy_within(0..sb, rest);
            to_out[..rest].copy_from_slice(&from[sb..]);
        }
        TransitionKind::ZoomIn => {
            // Outgoing frame zooms towards the viewer and fades out over the incoming one.
            let tf = Transform2D {
                scale: 1.0 + 0.6 * e,
                translate_x: 0.0,
                translate_y: 0.0,
                rotation: 0.0,
                opacity: 1.0 - p,
            };
            if let Some(a) = raster::layer_affine(&tf, w, h, w, h) {
                let view = View {
                    width: w,
                    height: h,
                    data: from,
                };
                raster::draw_layer(to_out, w, h, view, &a, tf.opacity);
            }
        }
        TransitionKind::WipeRight => {
            // Incoming frame revealed left to right behind a soft edge.
            let feather = (w as f32 * 0.04).max(1.0);
            let edge = e * (w as f32 + 2.0 * feather) - feather;
            let weights: Vec<u32> = (0..w)
                .map(|x| ((((edge - x as f32) / feather) + 0.5).clamp(0.0, 1.0) * 256.0).round() as u32)
                .collect();
            to_out.par_chunks_mut(row).zip(from.par_chunks(row)).for_each(|(o, f)| {
                for (x, k) in weights.iter().enumerate() {
                    let i = x * 4;
                    let t = load(o, i);
                    let fp = load(f, i);
                    o[i..i + 4].copy_from_slice(&lerp2(fp, t, *k).to_le_bytes());
                }
            });
        }
    }
}

#[inline(always)]
fn load(d: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]])
}

fn mix(from: &[u8], to_out: &mut [u8], p: f32) {
    let k = (p * 256.0).round() as u32;
    map_pixels(to_out, from, |t, f| lerp2(f, t, k));
}

/// `out[i] = f(out[i], other[i])` per pixel, in parallel. `other` may be empty.
fn map_pixels(out: &mut [u8], other: &[u8], f: impl Fn(u32, u32) -> u32 + Sync) {
    const CHUNK: usize = 64 * 1024;
    if other.is_empty() {
        out.par_chunks_mut(CHUNK).for_each(|o| {
            for i in (0..o.len()).step_by(4) {
                let v = f(load(o, i), 0);
                o[i..i + 4].copy_from_slice(&v.to_le_bytes());
            }
        });
    } else {
        out.par_chunks_mut(CHUNK).zip(other.par_chunks(CHUNK)).for_each(|(o, b)| {
            for i in (0..o.len()).step_by(4) {
                let v = f(load(o, i), load(b, i));
                o[i..i + 4].copy_from_slice(&v.to_le_bytes());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 40;
    const H: u32 = 20;
    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    fn solid(c: [u8; 4]) -> Vec<u8> {
        c.repeat((W * H) as usize)
    }
    fn at(b: &[u8], x: u32, y: u32) -> [u8; 4] {
        let i = ((y * W + x) * 4) as usize;
        [b[i], b[i + 1], b[i + 2], b[i + 3]]
    }
    fn run(kind: TransitionKind, p: f32) -> Vec<u8> {
        let from = solid(RED);
        let mut out = solid(BLUE);
        combine(kind, p, &from, &mut out, W, H);
        assert!(out.chunks(4).all(|px| px[3] == 255), "{kind:?} keeps the frame opaque");
        out
    }
    fn count(b: &[u8], c: [u8; 4]) -> usize {
        b.chunks(4).filter(|p| *p == c).count()
    }

    #[test]
    fn every_transition_starts_with_from_and_ends_with_to() {
        use TransitionKind::*;
        let n = (W * H) as usize;
        for kind in [Cut, Crossfade, DipToBlack, SlideLeft, SlideRight, SlideUp, ZoomIn, WipeRight] {
            assert_eq!(count(&run(kind, 0.0), RED), n, "{kind:?} at 0");
            assert_eq!(count(&run(kind, 1.0), BLUE), n, "{kind:?} at 1");
        }
    }

    #[test]
    fn transitions_at_half() {
        use TransitionKind::*;
        let n = (W * H) as usize;
        let p = at(&run(Crossfade, 0.5), 3, 3);
        assert!((p[0] as i32 - 128).abs() <= 1 && (p[2] as i32 - 128).abs() <= 1, "{p:?}");
        assert_eq!(count(&run(DipToBlack, 0.5), [0, 0, 0, 255]), n);
        assert_eq!(count(&run(Cut, 0.49), RED), n);
        assert_eq!(count(&run(Cut, 0.5), BLUE), n);
        // Slides: half the frame each; incoming enters from the right / left / bottom.
        let b = run(SlideLeft, 0.5);
        assert_eq!((at(&b, 5, 5), at(&b, 35, 5)), (RED, BLUE));
        assert_eq!(count(&b, RED), n / 2);
        let b = run(SlideRight, 0.5);
        assert_eq!((at(&b, 5, 5), at(&b, 35, 5)), (BLUE, RED));
        let b = run(SlideUp, 0.5);
        assert_eq!((at(&b, 5, 2), at(&b, 5, 17)), (RED, BLUE));
        assert_eq!(count(&b, RED), n / 2);
        let b = run(WipeRight, 0.5);
        assert_eq!((at(&b, 1, 5), at(&b, 38, 5)), (BLUE, RED));
        // Zoom: outgoing at half opacity over the incoming one everywhere.
        let p = at(&run(ZoomIn, 0.5), 20, 10);
        assert!((p[0] as i32 - 128).abs() <= 2 && (p[2] as i32 - 128).abs() <= 2, "{p:?}");
    }
}
