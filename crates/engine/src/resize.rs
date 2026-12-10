//! High quality RGBA resampling (SIMD, via `fast_image_resize`) and alpha helpers.

use fast_image_resize as fr;
use rayon::prelude::*;

/// Resizes a tightly packed RGBA8 buffer with a Lanczos3 (downscale) or
/// Catmull-Rom (upscale) filter.
///
/// When `premultiplied` is true the input is treated as premultiplied alpha
/// and the output stays premultiplied (no extra multiply/divide passes).
/// Otherwise the alpha channel is handled by the resizer (straight in,
/// straight out).
pub fn resize_rgba(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32, premultiplied: bool) -> Vec<u8> {
    let (dw, dh) = (dw.max(1), dh.max(1));
    if sw == dw && sh == dh {
        return src.to_vec();
    }
    let filter = if dw >= sw && dh >= sh {
        fr::FilterType::CatmullRom
    } else {
        fr::FilterType::Lanczos3
    };
    let src_img = fr::images::ImageRef::new(sw, sh, src, fr::PixelType::U8x4).expect("valid source buffer");
    let mut dst = fr::images::Image::new(dw, dh, fr::PixelType::U8x4);
    let opts = fr::ResizeOptions::new()
        .resize_alg(fr::ResizeAlg::Convolution(filter))
        .use_alpha(!premultiplied);
    fr::Resizer::new().resize(&src_img, &mut dst, &opts).expect("same pixel types");
    dst.into_vec()
}

/// Converts straight RGBA to premultiplied RGBA in place. Returns `true`
/// when every pixel is fully opaque.
pub fn premultiply_in_place(buf: &mut [u8]) -> bool {
    buf.par_chunks_mut(64 * 1024)
        .map(|chunk| {
            let mut opaque = true;
            for px in chunk.as_chunks_mut::<4>().0 {
                let a = px[3] as u32;
                if a != 255 {
                    opaque = false;
                    px[0] = mul_div255(px[0] as u32, a);
                    px[1] = mul_div255(px[1] as u32, a);
                    px[2] = mul_div255(px[2] as u32, a);
                }
            }
            opaque
        })
        .reduce(|| true, |a, b| a && b)
}

/// Converts premultiplied RGBA back to straight alpha in place.
pub fn unpremultiply_in_place(buf: &mut [u8]) {
    buf.par_chunks_mut(64 * 1024).for_each(|chunk| {
        for px in chunk.as_chunks_mut::<4>().0 {
            let a = px[3] as u32;
            if a != 255 && a != 0 {
                for c in &mut px[..3] {
                    *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
    });
}

/// `round(v * a / 255)`.
#[inline]
pub(crate) fn mul_div255(v: u32, a: u32) -> u8 {
    let t = v * a + 128;
    ((t + (t >> 8)) >> 8) as u8
}

/// Largest size with the aspect ratio of `w`x`h` that fits in `max_side`.
pub fn fit_within(w: u32, h: u32, max_side: u32) -> (u32, u32) {
    let s = (max_side as f32 / w.max(h).max(1) as f32).min(1.0);
    (((w as f32 * s).round() as u32).max(1), ((h as f32 * s).round() as u32).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiply_roundtrip_and_resize() {
        let mut buf = vec![200, 100, 50, 128, 10, 20, 30, 255];
        assert!(!premultiply_in_place(&mut buf));
        assert_eq!(&buf[..4], &[100, 50, 25, 128]);
        unpremultiply_in_place(&mut buf);
        assert!((buf[0] as i32 - 200).abs() <= 2);
        let img = vec![255u8; 8 * 8 * 4];
        let out = resize_rgba(&img, 8, 8, 3, 5, false);
        assert_eq!(out.len(), 3 * 5 * 4);
        assert!(out.iter().all(|&v| v >= 254));
        assert_eq!(fit_within(4000, 3000, 400), (400, 300));
        assert_eq!(fit_within(40, 30, 400), (40, 30));
    }
}
