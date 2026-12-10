//! RGBA → encoder input pixel formats (BT.709, limited range), in parallel.
//!
//! Converting in Rust instead of in FFmpeg's (single threaded per stream)
//! `swscale` keeps the encoder fed and cuts the pipe traffic from 4 to 1.5
//! bytes per pixel.

use rayon::prelude::*;
use std::fmt;

/// Raw pixel format written to FFmpeg's stdin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PixelFormat {
    /// Packed RGBA, converted by FFmpeg (used for ProRes 4:2:2 10-bit).
    Rgba,
    /// Planar 4:2:0 (x264, x265, NVENC).
    Yuv420p,
    /// Semi-planar 4:2:0 (VideoToolbox, VAAPI, QSV native layout).
    Nv12,
    /// Packed 4:2:2 `U Y0 V Y1` (`2vuy`, a native VideoToolbox layout for
    /// ProRes 422: keeps full vertical chroma at 2 bytes per pixel).
    Uyvy422,
}

impl PixelFormat {
    pub fn ffmpeg_name(self) -> &'static str {
        match self {
            Self::Rgba => "rgba",
            Self::Yuv420p => "yuv420p",
            Self::Nv12 => "nv12",
            Self::Uyvy422 => "uyvy422",
        }
    }

    pub fn frame_len(self, w: u32, h: u32) -> usize {
        let (w, h) = (w as usize, h as usize);
        match self {
            Self::Rgba => w * h * 4,
            Self::Yuv420p | Self::Nv12 => w * h + 2 * (w.div_ceil(2) * h.div_ceil(2)),
            Self::Uyvy422 => w.div_ceil(2) * 4 * h,
        }
    }

    /// True for YUV formats tagged as BT.709 limited range.
    pub fn is_yuv(self) -> bool {
        !matches!(self, Self::Rgba)
    }
}

impl fmt::Display for PixelFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.ffmpeg_name())
    }
}

// BT.709 limited range, 16.16 fixed point (coefficients * 65536).
const YR: i32 = 11966; // 0.1826
const YG: i32 = 40254; // 0.6142
const YB: i32 = 4064; // 0.0620
const UR: i32 = -6596; // -0.1006
const UG: i32 = -22189; // -0.3386
const UB: i32 = 28785; // 0.4392
const VR: i32 = 28785; // 0.4392
const VG: i32 = -26145; // -0.3989
const VB: i32 = -2640; // -0.0403

#[inline(always)]
fn y_of(r: i32, g: i32, b: i32) -> u8 {
    ((YR * r + YG * g + YB * b + (16 << 16) + 32768) >> 16) as u8
}

#[inline(always)]
fn uv_of(r: i32, g: i32, b: i32) -> (u8, u8) {
    // r, g, b are sums of 4 pixels.
    let u = (UR * r + UG * g + UB * b + (128 << 18) + (1 << 17)) >> 18;
    let v = (VR * r + VG * g + VB * b + (128 << 18) + (1 << 17)) >> 18;
    (u.clamp(0, 255) as u8, v.clamp(0, 255) as u8)
}

/// Converts an opaque RGBA frame into `out` (`fmt.frame_len(w, h)` bytes).
/// `w` must be even for the YUV formats, `h` too for the 4:2:0 ones.
pub fn convert(rgba: &[u8], w: u32, h: u32, fmt: PixelFormat, out: &mut Vec<u8>) {
    out.resize(fmt.frame_len(w, h), 0);
    let (w, h) = (w as usize, h as usize);
    if fmt == PixelFormat::Rgba {
        out.copy_from_slice(rgba);
        return;
    }
    if fmt == PixelFormat::Uyvy422 {
        out.par_chunks_mut(w * 2).zip(rgba.par_chunks(w * 4)).for_each(|(dst, src)| {
            for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<8>().0) {
                let (a, b) = ((s[0] as i32, s[1] as i32, s[2] as i32), (s[4] as i32, s[5] as i32, s[6] as i32));
                // Horizontal pair: chroma of the sum of 2 pixels, scaled like
                // the 4-pixel sum of the 4:2:0 path.
                let (u, v) = uv_of(2 * (a.0 + b.0), 2 * (a.1 + b.1), 2 * (a.2 + b.2));
                *d = [u, y_of(a.0, a.1, a.2), v, y_of(b.0, b.1, b.2)];
            }
        });
        return;
    }
    let (ypl, chroma) = out.split_at_mut(w * h);
    let cw = w / 2;
    let row = w * 4;
    match fmt {
        PixelFormat::Yuv420p => {
            let (upl, vpl) = chroma.split_at_mut(cw * (h / 2));
            ypl.par_chunks_mut(2 * w)
                .zip(upl.par_chunks_mut(cw))
                .zip(vpl.par_chunks_mut(cw))
                .zip(rgba.par_chunks(2 * row))
                .for_each(|(((y2, u), v), src)| pair_rows(src, row, y2, w, |x, uu, vv| (u[x], v[x]) = (uu, vv)));
        }
        PixelFormat::Nv12 => {
            ypl.par_chunks_mut(2 * w)
                .zip(chroma.par_chunks_mut(2 * cw))
                .zip(rgba.par_chunks(2 * row))
                .for_each(|((y2, uv), src)| {
                    pair_rows(src, row, y2, w, |x, uu, vv| {
                        uv[2 * x] = uu;
                        uv[2 * x + 1] = vv;
                    })
                });
        }
        PixelFormat::Rgba | PixelFormat::Uyvy422 => unreachable!(),
    }
}

#[inline(always)]
fn pair_rows(src: &[u8], row: usize, y2: &mut [u8], w: usize, mut put_uv: impl FnMut(usize, u8, u8)) {
    let (r0, r1) = src.split_at(row);
    let (y0, y1) = y2.split_at_mut(w);
    for x in 0..w / 2 {
        let i = x * 8;
        let (a, b, c, d) = (&r0[i..i + 4], &r0[i + 4..i + 8], &r1[i..i + 4], &r1[i + 4..i + 8]);
        let px = |p: &[u8]| (p[0] as i32, p[1] as i32, p[2] as i32);
        let (pa, pb, pc, pd) = (px(a), px(b), px(c), px(d));
        y0[2 * x] = y_of(pa.0, pa.1, pa.2);
        y0[2 * x + 1] = y_of(pb.0, pb.1, pb.2);
        y1[2 * x] = y_of(pc.0, pc.1, pc.2);
        y1[2 * x + 1] = y_of(pd.0, pd.1, pd.2);
        let (u, v) = uv_of(pa.0 + pb.0 + pc.0 + pd.0, pa.1 + pb.1 + pc.1 + pd.1, pa.2 + pb.2 + pc.2 + pd.2);
        put_uv(x, u, v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_known_colours() {
        let (w, h) = (4u32, 2u32);
        let mut rgba = Vec::new();
        for _ in 0..h {
            rgba.extend_from_slice(&[255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 255, 0, 0, 0, 255]);
        }
        let mut out = Vec::new();
        convert(&rgba, w, h, PixelFormat::Yuv420p, &mut out);
        assert_eq!(out.len(), 8 + 2 + 2);
        assert_eq!(&out[..4], &[235, 235, 16, 16]);
        assert_eq!(&out[8..], &[128, 128, 128, 128]);
        // Pure red: Y=63, U=102, V=240 (BT.709 limited).
        let red: Vec<u8> = [255, 0, 0, 255].repeat(8);
        convert(&red, w, h, PixelFormat::Nv12, &mut out);
        assert_eq!(out.len(), 12);
        assert!((out[0] as i32 - 63).abs() <= 1, "{out:?}");
        assert!((out[8] as i32 - 102).abs() <= 1 && (out[9] as i32 - 240).abs() <= 1, "{out:?}");
        convert(&red, w, h, PixelFormat::Uyvy422, &mut out);
        assert_eq!(out.len(), 16);
        for px in out.chunks(4) {
            assert!((px[1] as i32 - 63).abs() <= 1 && (px[3] as i32 - 63).abs() <= 1, "{out:?}");
            assert!((px[0] as i32 - 102).abs() <= 1 && (px[2] as i32 - 240).abs() <= 1, "{out:?}");
        }
        // White | black pair: Y follows each pixel, chroma stays neutral.
        convert(&rgba, w, h, PixelFormat::Uyvy422, &mut out);
        assert_eq!(&out[..8], &[128, 235, 128, 235, 128, 16, 128, 16]);
        convert(&red, w, h, PixelFormat::Rgba, &mut out);
        assert_eq!(out, red);
    }
}
