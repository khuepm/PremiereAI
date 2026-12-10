//! Per-clip image filters ([`premiere_core::Filter`]) on opaque RGBA frames.
//! Every filter is parallel over rows and allocation-free except blur,
//! which reuses a thread-local scratch buffer.

use premiere_core::Filter;
use rayon::prelude::*;
use std::cell::RefCell;

/// Applies `filter` to the opaque RGBA buffer `buf` (`w`x`h`). `seed`
/// varies time-dependent effects (grain).
pub fn apply(filter: &Filter, buf: &mut [u8], w: u32, h: u32, seed: u64) {
    match *filter {
        Filter::ColorGrade {
            brightness,
            contrast,
            saturation,
        } => color_grade(buf, brightness, contrast, saturation),
        Filter::Temperature { amount } => temperature(buf, amount),
        Filter::Vignette { amount } => vignette(buf, w, h, amount),
        Filter::Blur { radius } => blur(buf, w, h, radius * h as f32),
        Filter::Grain { amount } => grain(buf, w, amount, seed),
        Filter::Letterbox { aspect } => letterbox(buf, w, h, aspect),
    }
}

fn par_pixels(buf: &mut [u8], f: impl Fn(&mut [u8]) + Sync) {
    buf.par_chunks_mut(64 * 1024)
        .for_each(|c| c.as_chunks_mut::<4>().0.iter_mut().for_each(|p| f(p)));
}

fn lut(f: impl Fn(f32) -> f32) -> [u8; 256] {
    let mut t = [0u8; 256];
    for (i, v) in t.iter_mut().enumerate() {
        *v = f(i as f32).round().clamp(0.0, 255.0) as u8;
    }
    t
}

/// Rec.709 luma, 8-bit fixed point weights summing to 256.
#[inline]
fn luma(p: &[u8]) -> i32 {
    (54 * p[0] as i32 + 183 * p[1] as i32 + 19 * p[2] as i32) >> 8
}

fn color_grade(buf: &mut [u8], brightness: f32, contrast: f32, saturation: f32) {
    let (b, c, s) = (brightness.clamp(-1.0, 1.0), contrast.clamp(0.0, 4.0), saturation.clamp(0.0, 4.0));
    let table = lut(|v| ((v / 255.0 - 0.5) * c + 0.5 + b) * 255.0);
    let sat = (s * 256.0).round() as i32;
    par_pixels(buf, |p| {
        if sat != 256 {
            let l = luma(p);
            for ch in &mut p[..3] {
                *ch = (l + (((*ch as i32 - l) * sat) >> 8)).clamp(0, 255) as u8;
            }
        }
        for ch in &mut p[..3] {
            *ch = table[*ch as usize];
        }
    });
}

fn temperature(buf: &mut [u8], amount: f32) {
    let a = amount.clamp(-1.0, 1.0);
    if a == 0.0 {
        return;
    }
    let r = lut(|v| v * (1.0 + 0.15 * a) + 6.0 * a);
    let g = lut(|v| v * (1.0 + 0.03 * a));
    let b = lut(|v| v * (1.0 - 0.15 * a) - 6.0 * a);
    par_pixels(buf, |p| {
        p[0] = r[p[0] as usize];
        p[1] = g[p[1] as usize];
        p[2] = b[p[2] as usize];
    });
}

fn vignette(buf: &mut [u8], w: u32, h: u32, amount: f32) {
    let amount = amount.clamp(0.0, 1.0);
    if amount == 0.0 {
        return;
    }
    // Normalised squared distance per column / row, so the per-pixel work
    // is an add, a lookup and a multiply.
    let nx: Vec<f32> = (0..w).map(|x| ((x as f32 + 0.5) / w as f32 * 2.0 - 1.0).powi(2)).collect();
    // Gain table indexed by squared radius (0..=2) in 1024 steps.
    let gains: Vec<u32> = (0..=1024)
        .map(|i| {
            let r = (i as f32 / 1024.0 * 2.0).sqrt() / std::f32::consts::SQRT_2;
            let t = ((r - 0.35) / 0.65).clamp(0.0, 1.0);
            let k = t * t * (3.0 - 2.0 * t);
            ((1.0 - amount * 0.85 * k) * 256.0).round() as u32
        })
        .collect();
    buf.par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
        let ny = ((y as f32 + 0.5) / h as f32 * 2.0 - 1.0).powi(2);
        for (p, nx) in row.as_chunks_mut::<4>().0.iter_mut().zip(&nx) {
            let g = gains[(((nx + ny) * 512.0) as usize).min(1024)];
            for ch in &mut p[..3] {
                *ch = ((*ch as u32 * g) >> 8) as u8;
            }
        }
    });
}

#[inline]
fn hash(mut x: u64) -> u64 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    x ^ (x >> 33)
}

fn grain(buf: &mut [u8], w: u32, amount: f32, seed: u64) {
    let amp = (amount.clamp(0.0, 1.0) * 48.0) as i32;
    if amp == 0 {
        return;
    }
    let seed = hash(seed.wrapping_add(1));
    buf.par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
        let mut state = hash(seed ^ (y as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        for p in row.as_chunks_mut::<4>().0 {
            // xorshift per pixel; triangular-ish noise from two bytes.
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let n = ((state & 0xff) as i32 + ((state >> 8) & 0xff) as i32 - 255) * amp / 255;
            for ch in &mut p[..3] {
                *ch = (*ch as i32 + n).clamp(0, 255) as u8;
            }
        }
    });
}

fn letterbox(buf: &mut [u8], w: u32, h: u32, aspect: f32) {
    if !(aspect.is_finite() && aspect > 0.0) || (w as f32 / h as f32) >= aspect {
        return;
    }
    let visible = (w as f32 / aspect).round() as u32;
    let bar = (h.saturating_sub(visible) / 2) as usize;
    let row = w as usize * 4;
    let total = h as usize * row;
    for range in [0..bar * row, total - bar * row..total] {
        buf[range].par_chunks_mut(64 * 1024).for_each(|c| {
            for p in c.as_chunks_mut::<4>().0 {
                p.copy_from_slice(&[0, 0, 0, 255]);
            }
        });
    }
}

thread_local! {
    static BLUR_SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Gaussian blur approximated by three box blurs per axis (O(1) per pixel
/// whatever the radius). Vertical passes run on a transposed copy so both
/// axes stream through memory row by row.
fn blur(buf: &mut [u8], w: u32, h: u32, sigma: f32) {
    if sigma < 0.3 {
        return;
    }
    let r = ((((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).round() as usize).max(1);
    let (w, h) = (w as usize, h as usize);
    let mut t = BLUR_SCRATCH.with(|s| std::mem::take(&mut *s.borrow_mut()));
    t.resize(w * h * 4, 0);
    for _ in 0..3 {
        box_rows(buf, w, r);
    }
    transpose(buf, &mut t, w, h);
    for _ in 0..3 {
        box_rows(&mut t, h, r);
    }
    transpose(&t, buf, h, w);
    BLUR_SCRATCH.with(|s| *s.borrow_mut() = t);
}

fn box_rows(buf: &mut [u8], w: usize, r: usize) {
    let div = (2 * r + 1) as u32;
    buf.par_chunks_mut(w * 4).for_each_init(Vec::new, |line: &mut Vec<u8>, row| {
        line.clear();
        line.extend_from_slice(row);
        let px = |x: isize, c: usize| line[(x.clamp(0, w as isize - 1) as usize) * 4 + c] as u32;
        for c in 0..3 {
            let mut sum: u32 = (-(r as isize)..=r as isize).map(|k| px(k, c)).sum();
            for x in 0..w {
                row[x * 4 + c] = ((sum + div / 2) / div) as u8;
                let (add, sub) = (x as isize + r as isize + 1, x as isize - r as isize);
                sum = sum + px(add, c) - px(sub, c);
            }
        }
    });
}

/// `dst` (h x w) = transpose of `src` (w x h), RGBA pixels, tiled for cache locality.
fn transpose(src: &[u8], dst: &mut [u8], w: usize, h: usize) {
    const T: usize = 32;
    dst.par_chunks_mut(h * 4 * T).enumerate().for_each(|(band, out)| {
        let x0 = band * T;
        let rows = out.len() / (h * 4);
        for y0 in (0..h).step_by(T) {
            for dx in 0..rows {
                let x = x0 + dx;
                for y in y0..(y0 + T).min(h) {
                    let s = (y * w + x) * 4;
                    let d = (dx * h + y) * 4;
                    out[d..d + 4].copy_from_slice(&src[s..s + 4]);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let mut v = Vec::new();
        for y in 0..h {
            for x in 0..w {
                v.extend_from_slice(&f(x, y));
            }
        }
        v
    }
    fn at(b: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [b[i], b[i + 1], b[i + 2], b[i + 3]]
    }

    #[test]
    fn color_grade_identity_and_effects() {
        let src = frame(8, 8, |x, y| [(x * 30) as u8, (y * 30) as u8, 100, 255]);
        let mut b = src.clone();
        apply(
            &Filter::ColorGrade {
                brightness: 0.0,
                contrast: 1.0,
                saturation: 1.0,
            },
            &mut b,
            8,
            8,
            0,
        );
        assert_eq!(b, src);
        let mut b = src.clone();
        apply(
            &Filter::ColorGrade {
                brightness: 0.0,
                contrast: 1.0,
                saturation: 0.0,
            },
            &mut b,
            8,
            8,
            0,
        );
        assert!(b.chunks(4).all(|p| p[0] == p[1] && p[1] == p[2] && p[3] == 255));
        let mut b = src.clone();
        apply(
            &Filter::ColorGrade {
                brightness: 0.2,
                contrast: 1.0,
                saturation: 1.0,
            },
            &mut b,
            8,
            8,
            0,
        );
        assert!(at(&b, 8, 1, 1)[0] > at(&src, 8, 1, 1)[0]);
    }

    #[test]
    fn temperature_vignette_grain_letterbox() {
        let grey = frame(64, 36, |_, _| [128, 128, 128, 255]);
        let mut b = grey.clone();
        apply(&Filter::Temperature { amount: 1.0 }, &mut b, 64, 36, 0);
        let p = at(&b, 64, 5, 5);
        assert!(p[0] > 128 && p[2] < 128, "{p:?}");

        let mut b = grey.clone();
        apply(&Filter::Vignette { amount: 1.0 }, &mut b, 64, 36, 0);
        assert!(at(&b, 64, 32, 18)[0] >= 127);
        assert!(at(&b, 64, 0, 0)[0] < 60);

        let mut b = grey.clone();
        apply(&Filter::Grain { amount: 0.5 }, &mut b, 64, 36, 7);
        let mean = b.chunks(4).map(|p| p[0] as f64).sum::<f64>() / (64.0 * 36.0);
        assert!(b != grey && (mean - 128.0).abs() < 4.0, "{mean}");
        let mut b2 = grey.clone();
        apply(&Filter::Grain { amount: 0.5 }, &mut b2, 64, 36, 7);
        assert_eq!(b, b2, "grain is deterministic for a seed");

        let mut b = grey.clone();
        apply(&Filter::Letterbox { aspect: 2.39 }, &mut b, 64, 36, 0);
        assert_eq!(at(&b, 64, 10, 0), [0, 0, 0, 255]);
        assert_eq!(at(&b, 64, 10, 35), [0, 0, 0, 255]);
        assert_eq!(at(&b, 64, 10, 18), [128, 128, 128, 255]);
    }

    #[test]
    fn blur_preserves_flat_and_smooths_edges() {
        let (w, h) = (50u32, 30u32);
        let mut flat = frame(w, h, |_, _| [90, 90, 90, 255]);
        apply(&Filter::Blur { radius: 0.1 }, &mut flat, w, h, 0);
        assert!(flat.chunks(4).all(|p| p[0] == 90 && p[3] == 255));
        let mut edge = frame(w, h, |x, _| if x < 25 { [0, 0, 0, 255] } else { [255, 255, 255, 255] });
        apply(&Filter::Blur { radius: 0.1 }, &mut edge, w, h, 0);
        let (l, m, r) = (at(&edge, w, 2, 15)[0], at(&edge, w, 25, 15)[0], at(&edge, w, 47, 15)[0]);
        assert!(l < 20 && r > 235 && m > 80 && m < 200, "{l} {m} {r}");
        assert_eq!(at(&edge, w, 25, 0), at(&edge, w, 25, 29), "blur is uniform vertically");
    }
}
