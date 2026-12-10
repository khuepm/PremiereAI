//! Affine layer placement and bilinear sampling (fixed point, SWAR).
//!
//! Pixels are `u32` little-endian RGBA (`r` in the low byte), sources are
//! premultiplied, destinations are opaque.

use premiere_core::Transform2D;
use rayon::prelude::*;

/// A borrowed premultiplied RGBA8 image.
#[derive(Debug, Clone, Copy)]
pub struct View<'a> {
    pub width: u32,
    pub height: u32,
    pub data: &'a [u8],
}

/// Maps output pixel indices `(x, y)` to continuous source texel
/// coordinates (texel centres at integers):
/// `u = ux*x + uy*y + u0`, `v = vx*x + vy*y + v0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine {
    pub ux: f64,
    pub uy: f64,
    pub u0: f64,
    pub vx: f64,
    pub vy: f64,
    pub v0: f64,
}

impl Affine {
    #[inline]
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (self.ux * x + self.uy * y + self.u0, self.vx * x + self.vy * y + self.v0)
    }
}

/// Uniform scale that makes a `sw`x`sh` source cover a `dw`x`dh` frame.
pub fn cover_scale(sw: u32, sh: u32, dw: u32, dh: u32) -> f64 {
    (dw as f64 / sw.max(1) as f64).max(dh as f64 / sh.max(1) as f64)
}

/// Inverse mapping for a layer drawn with `tf` (conventions of
/// [`premiere_core::MotionSpec`]): scale 1 = aspect-fill, translation in
/// fractions of the output size, rotation in degrees clockwise.
pub fn layer_affine(tf: &Transform2D, sw: u32, sh: u32, dw: u32, dh: u32) -> Option<Affine> {
    let s = cover_scale(sw, sh, dw, dh) * tf.scale as f64;
    if !(s.is_finite() && s > 1e-6) {
        return None;
    }
    let (sin, cos) = (tf.rotation as f64).to_radians().sin_cos();
    let cx = dw as f64 / 2.0 + tf.translate_x as f64 * dw as f64;
    let cy = dh as f64 / 2.0 + tf.translate_y as f64 * dh as f64;
    // Output pixel centre (x + .5, y + .5) relative to the layer centre,
    // rotated back and unscaled, then to texel-centre coordinates.
    let (ox, oy) = (0.5 - cx, 0.5 - cy);
    Some(Affine {
        ux: cos / s,
        uy: sin / s,
        u0: sw as f64 / 2.0 - 0.5 + (cos * ox + sin * oy) / s,
        vx: -sin / s,
        vy: cos / s,
        v0: sh as f64 / 2.0 - 0.5 + (-sin * ox + cos * oy) / s,
    })
}

/// Forward mapping (source texel centre → output pixel index), for tests and tools.
pub fn source_to_output(tf: &Transform2D, sw: u32, sh: u32, dw: u32, dh: u32, u: f64, v: f64) -> (f64, f64) {
    let s = cover_scale(sw, sh, dw, dh) * tf.scale as f64;
    let (sin, cos) = (tf.rotation as f64).to_radians().sin_cos();
    let (qx, qy) = ((u + 0.5 - sw as f64 / 2.0) * s, (v + 0.5 - sh as f64 / 2.0) * s);
    let cx = dw as f64 / 2.0 + tf.translate_x as f64 * dw as f64;
    let cy = dh as f64 / 2.0 + tf.translate_y as f64 * dh as f64;
    (cx + cos * qx - sin * qy - 0.5, cy + sin * qx + cos * qy - 0.5)
}

/// True when every output pixel maps inside the source (no background visible).
pub fn covers_frame(a: &Affine, sw: u32, sh: u32, dw: u32, dh: u32) -> bool {
    // The image spans texel coordinates [-0.5, size - 0.5].
    let (mw, mh) = (sw as f64 - 0.5 + 1e-6, sh as f64 - 0.5 + 1e-6);
    [
        (0.0, 0.0),
        (dw as f64 - 1.0, 0.0),
        (0.0, dh as f64 - 1.0),
        (dw as f64 - 1.0, dh as f64 - 1.0),
    ]
    .iter()
    .all(|&(x, y)| {
        let (u, v) = a.apply(x, y);
        (-0.5 - 1e-6..=mw).contains(&u) && (-0.5 - 1e-6..=mh).contains(&v)
    })
}

#[inline(always)]
fn load(data: &[u8], idx: usize) -> u32 {
    u32::from_le_bytes([data[idx], data[idx + 1], data[idx + 2], data[idx + 3]])
}

/// Two horizontally adjacent pixels with a single bounds check.
#[inline(always)]
fn load2(data: &[u8], idx: usize) -> (u32, u32) {
    let b: [u8; 8] = data[idx..idx + 8].try_into().expect("8 bytes");
    let v = u64::from_le_bytes(b);
    (v as u32, (v >> 32) as u32)
}

/// Linear interpolation of two packed pixels, `f` in `0..=256`.
#[inline(always)]
pub(crate) fn lerp2(a: u32, b: u32, f: u32) -> u32 {
    let inv = 256 - f;
    let rb = (((a & 0x00ff_00ff) * inv + (b & 0x00ff_00ff) * f) >> 8) & 0x00ff_00ff;
    let ag = (((a >> 8) & 0x00ff_00ff) * inv + ((b >> 8) & 0x00ff_00ff) * f) & 0xff00_ff00;
    rb | ag
}

/// Multiplies all four channels by `f / 256`, `f` in `0..=256`.
#[inline(always)]
pub(crate) fn scale_px(p: u32, f: u32) -> u32 {
    let rb = (((p & 0x00ff_00ff) * f) >> 8) & 0x00ff_00ff;
    let ag = (((p >> 8) & 0x00ff_00ff) * f) & 0xff00_ff00;
    rb | ag
}

/// Premultiplied `src` over opaque `dst`.
#[inline(always)]
pub(crate) fn over(src: u32, dst: u32) -> u32 {
    let a = src >> 24;
    if a == 255 {
        return src;
    }
    if a == 0 {
        return dst;
    }
    let inv = 255 - a;
    (src + scale_px(dst, inv + (inv >> 7))) | 0xff00_0000
}

/// The x range `[lo, hi)` (pixel indices) where `a0 + ax * x` lies in `(min, max)`.
fn span(a0: f64, ax: f64, min: f64, max: f64, width: u32) -> (i64, i64) {
    let w = width as i64;
    if ax.abs() < 1e-12 {
        return if a0 > min && a0 < max { (0, w) } else { (0, 0) };
    }
    let (x1, x2) = ((min - a0) / ax, (max - a0) / ax);
    let (lo, hi) = if x1 < x2 { (x1, x2) } else { (x2, x1) };
    ((lo.floor() as i64 - 1).clamp(0, w), (hi.ceil() as i64 + 2).clamp(0, w))
}

const FP: f64 = 65536.0;

/// Draws `src` onto the opaque RGBA buffer `dst` (`dw`x`dh`) through the
/// inverse mapping `a`, with bilinear filtering, a one-texel anti-aliased
/// edge and global `opacity` (0..=1). Rows are processed in parallel.
pub fn draw_layer(dst: &mut [u8], dw: u32, dh: u32, src: View<'_>, a: &Affine, opacity: f32) {
    let op = (opacity.clamp(0.0, 1.0) * 256.0).round() as u32;
    if op == 0 || src.width == 0 || src.height == 0 {
        return;
    }
    let row_bytes = dw as usize * 4;
    dst[..row_bytes * dh as usize]
        .par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(y, row)| draw_row(row, y as f64, dw, src, a, op));
}

#[inline]
fn draw_row(row: &mut [u8], y: f64, dw: u32, src: View<'_>, a: &Affine, op: u32) {
    let (sw, sh) = (src.width as i64, src.height as i64);
    let ub = a.uy * y + a.u0;
    let vb = a.vy * y + a.v0;
    // Output pixels per texel; the anti-aliased edge is one output pixel wide.
    let s = 1.0 / a.ux.hypot(a.vx).max(1e-12);
    let m = 0.5 + 0.5 / s;
    // Columns whose sample can touch the source (incl. the AA band).
    let (ulo, uhi) = span(ub, a.ux, -m, sw as f64 - 1.0 + m, dw);
    let (vlo, vhi) = span(vb, a.vx, -m, sh as f64 - 1.0 + m, dw);
    let (x0, x1) = (ulo.max(vlo), uhi.min(vhi));
    if x0 >= x1 {
        return;
    }
    let data = src.data;
    let stride = sw as usize * 4;
    let mut u = ((ub + a.ux * x0 as f64) * FP) as i64;
    let mut v = ((vb + a.vx * x0 as f64) * FP) as i64;
    let (du, dv) = ((a.ux * FP) as i64, (a.vx * FP) as i64);
    for x in x0..x1 {
        let (ix, iy) = (u >> 16, v >> 16);
        let (fx, fy) = (((u >> 8) & 0xff) as u32, ((v >> 8) & 0xff) as u32);
        let px = if ix >= 0 && iy >= 0 && ix < sw - 1 && iy < sh - 1 {
            let i = iy as usize * stride + ix as usize * 4;
            let (p00, p01) = load2(data, i);
            let (p10, p11) = load2(data, i + stride);
            let top = lerp2(p00, p01, fx);
            let bot = lerp2(p10, p11, fx);
            let p = lerp2(top, bot, fy);
            if op == 256 { p } else { scale_px(p, op) }
        } else {
            match edge_sample(data, sw, sh, s, u as f64 / FP, v as f64 / FP) {
                Some((p, cov)) => scale_px(p, (cov * op) >> 8),
                None => {
                    u += du;
                    v += dv;
                    continue;
                }
            }
        };
        let o = x as usize * 4;
        let d = load(row, o);
        row[o..o + 4].copy_from_slice(&over(px, d).to_le_bytes());
        u += du;
        v += dv;
    }
}

/// Clamped bilinear sample near the border plus a coverage factor (0..=256)
/// that fades the layer out over one output pixel (`s` = pixels per texel).
#[cold]
fn edge_sample(data: &[u8], sw: i64, sh: i64, s: f64, u: f64, v: f64) -> Option<(u32, u32)> {
    let e = (u + 0.5).min(sw as f64 - 0.5 - u).min(v + 0.5).min(sh as f64 - 0.5 - v);
    let mut cov = ((e * s + 0.5) * 256.0).clamp(0.0, 256.0) as u32;
    if cov == 0 {
        return None;
    }
    if cov > 250 {
        cov = 256;
    }
    let (fu, fv) = (u.floor(), v.floor());
    let (fx, fy) = (((u - fu) * 256.0) as u32, ((v - fv) * 256.0) as u32);
    let cx = |x: i64| x.clamp(0, sw - 1) as usize * 4;
    let cy = |y: i64| y.clamp(0, sh - 1) as usize * sw as usize * 4;
    let (x0, x1, y0, y1) = (cx(fu as i64), cx(fu as i64 + 1), cy(fv as i64), cy(fv as i64 + 1));
    let top = lerp2(load(data, y0 + x0), load(data, y0 + x1), fx);
    let bot = lerp2(load(data, y1 + x0), load(data, y1 + x1), fx);
    Some((lerp2(top, bot, fy), cov))
}

/// Fills an RGBA buffer with an opaque colour (parallel).
pub fn fill(dst: &mut [u8], rgb: [u8; 3]) {
    let px = [rgb[0], rgb[1], rgb[2], 255];
    dst.par_chunks_mut(256 * 1024).for_each(|c| {
        for p in c.as_chunks_mut::<4>().0 {
            p.copy_from_slice(&px);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tf(scale: f32, tx: f32, ty: f32, rot: f32) -> Transform2D {
        Transform2D {
            scale,
            translate_x: tx,
            translate_y: ty,
            rotation: rot,
            opacity: 1.0,
        }
    }

    #[test]
    fn identity_cover_maps_centres() {
        // 200x100 source on a 100x100 frame: cover scale 1 (height), crops the sides.
        let a = layer_affine(&tf(1.0, 0.0, 0.0, 0.0), 200, 100, 100, 100).unwrap();
        let (u, v) = a.apply(0.0, 0.0);
        assert!((u - 50.0).abs() < 1e-9 && v.abs() < 1e-9, "{u} {v}");
        let (u, v) = a.apply(99.0, 99.0);
        assert!((u - 149.0).abs() < 1e-9 && (v - 99.0).abs() < 1e-9);
        assert!(covers_frame(&a, 200, 100, 100, 100));
    }

    #[test]
    fn scale_translate_rotate_roundtrip() {
        for t in [tf(1.3, 0.1, -0.05, 0.0), tf(0.5, 0.0, 0.0, 30.0), tf(2.0, -0.2, 0.3, -90.0)] {
            let a = layer_affine(&t, 640, 480, 1920, 1080).unwrap();
            for &(x, y) in &[(0.0, 0.0), (100.0, 50.0), (1919.0, 1079.0), (960.0, 540.0)] {
                let (u, v) = a.apply(x, y);
                let (x2, y2) = source_to_output(&t, 640, 480, 1920, 1080, u, v);
                assert!((x - x2).abs() < 1e-6 && (y - y2).abs() < 1e-6, "{t:?} {x},{y} -> {x2},{y2}");
            }
        }
        // Translating by +0.25 frame moves the source centre right by a quarter frame.
        let t = tf(1.0, 0.25, 0.0, 0.0);
        let (x, y) = source_to_output(&t, 100, 100, 400, 200, 49.5, 49.5);
        assert!((x - 299.5).abs() < 1e-9 && (y - 99.5).abs() < 1e-9);
        // 90 degrees clockwise: the source's top-centre ends up on the right.
        let t = tf(1.0, 0.0, 0.0, 90.0);
        let (x, y) = source_to_output(&t, 100, 100, 100, 100, 49.5, -0.5);
        assert!((x - 99.5).abs() < 1e-6 && (y - 49.5).abs() < 1e-6, "{x} {y}");
        // Scaled down layers do not cover the frame.
        let a = layer_affine(&tf(0.5, 0.0, 0.0, 0.0), 100, 100, 100, 100).unwrap();
        assert!(!covers_frame(&a, 100, 100, 100, 100));
        assert!(layer_affine(&tf(0.0, 0.0, 0.0, 0.0), 100, 100, 100, 100).is_none());
    }

    #[test]
    fn swar_math() {
        let a = u32::from_le_bytes([0, 100, 200, 255]);
        let b = u32::from_le_bytes([255, 200, 0, 255]);
        assert_eq!(lerp2(a, b, 128).to_le_bytes(), [127, 150, 100, 255]);
        assert_eq!(lerp2(a, b, 0), a);
        assert_eq!(scale_px(b, 256), b);
        let half_red = u32::from_le_bytes([128, 0, 0, 128]);
        let white = u32::from_le_bytes([255, 255, 255, 255]);
        let o = over(half_red, white).to_le_bytes();
        assert!(
            (o[0] as i32 - 255).abs() <= 1 && (o[1] as i32 - 127).abs() <= 1 && o[3] == 255,
            "{o:?}"
        );
    }

    #[test]
    fn draws_shifted_and_scaled_layers() {
        // 4x4 source: left half red, right half blue.
        let mut src = Vec::new();
        for _y in 0..4 {
            for x in 0..4 {
                src.extend_from_slice(if x < 2 { &[255, 0, 0, 255] } else { &[0, 0, 255, 255] });
            }
        }
        let view = View {
            width: 4,
            height: 4,
            data: &src,
        };
        let (w, h) = (40u32, 40u32);
        let mut dst = vec![0u8; (w * h * 4) as usize];
        fill(&mut dst, [0, 255, 0]);
        let a = layer_affine(&tf(1.0, 0.0, 0.0, 0.0), 4, 4, w, h).unwrap();
        draw_layer(&mut dst, w, h, view, &a, 1.0);
        let px = |d: &[u8], x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [d[i], d[i + 1], d[i + 2], d[i + 3]]
        };
        assert_eq!(px(&dst, 2, 20), [255, 0, 0, 255]);
        assert_eq!(px(&dst, 37, 20), [0, 0, 255, 255]);
        // Half size, shifted right by a quarter: green background on the left.
        fill(&mut dst, [0, 255, 0]);
        let a = layer_affine(&tf(0.5, 0.25, 0.0, 0.0), 4, 4, w, h).unwrap();
        draw_layer(&mut dst, w, h, view, &a, 1.0);
        assert_eq!(px(&dst, 5, 20), [0, 255, 0, 255]);
        assert_eq!(px(&dst, 22, 20), [255, 0, 0, 255]);
        assert_eq!(px(&dst, 37, 20), [0, 0, 255, 255]);
        assert_eq!(px(&dst, 30, 2), [0, 255, 0, 255]);
        // 50% opacity over green.
        fill(&mut dst, [0, 255, 0]);
        let a = layer_affine(&tf(1.0, 0.0, 0.0, 0.0), 4, 4, w, h).unwrap();
        draw_layer(&mut dst, w, h, view, &a, 0.5);
        let p = px(&dst, 2, 20);
        assert!((p[0] as i32 - 128).abs() <= 2 && (p[1] as i32 - 128).abs() <= 2, "{p:?}");
    }
}
