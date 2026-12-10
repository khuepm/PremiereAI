//! Frame compositing.
//!
//! [`FrameCompositor`] is the backend boundary: it turns a resolved
//! [`FramePlan`] into pixels. [`CpuCompositor`] is the portable multithreaded
//! implementation (rayon, fixed-point bilinear sampling); a wgpu/Metal
//! backend can implement the same trait and keep sources as textures
//! (keyed by the `Arc<SourceImage>` pointer, which is stable while cached).

pub mod filters;
pub mod raster;
pub mod transitions;

use crate::plan::{Canvas, ClipPlan, FramePlan};
use premiere_core::Result;
use std::cell::RefCell;

/// A decoded, pre-scaled source in **premultiplied** RGBA8.
#[derive(Clone, PartialEq, Eq)]
pub struct SourceImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
    /// Every pixel has alpha 255.
    pub opaque: bool,
}

impl std::fmt::Debug for SourceImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourceImage")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("opaque", &self.opaque)
            .finish()
    }
}

impl SourceImage {
    /// Wraps straight-alpha RGBA bytes (premultiplies them).
    pub fn from_straight(width: u32, height: u32, mut data: Vec<u8>) -> Self {
        let opaque = crate::resize::premultiply_in_place(&mut data);
        Self {
            width,
            height,
            data,
            opaque,
        }
    }

    pub fn from_rgba(img: image::RgbaImage) -> Self {
        let (w, h) = img.dimensions();
        Self::from_straight(w, h, img.into_raw())
    }

    pub fn view(&self) -> raster::View<'_> {
        raster::View {
            width: self.width,
            height: self.height,
            data: &self.data,
        }
    }

    pub fn bytes(&self) -> usize {
        self.data.len()
    }
}

/// Renders resolved frame plans. Implementations must be usable from
/// several threads at once (frames are rendered in parallel batches).
pub trait FrameCompositor: Send + Sync {
    /// Short backend name for reports (`"cpu"`, `"wgpu"` ...).
    fn name(&self) -> &'static str;

    /// Renders `plan` into `out`, a tightly packed RGBA8 buffer of
    /// `canvas.width * canvas.height * 4` bytes. The result is opaque.
    fn render(&self, plan: &FramePlan, canvas: &Canvas, out: &mut [u8]) -> Result<()>;
}

/// Portable multithreaded CPU compositor.
#[derive(Debug, Default, Clone, Copy)]
pub struct CpuCompositor;

thread_local! {
    static SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

impl CpuCompositor {
    pub fn new() -> Self {
        Self
    }

    /// Background, layers (media then overlays) and filters of one clip.
    pub fn render_clip(&self, clip: &ClipPlan, canvas: &Canvas, out: &mut [u8]) {
        let (w, h) = (canvas.width, canvas.height);
        let mut filled = false;
        for (i, layer) in clip.layers.iter().enumerate() {
            let Some(src) = &layer.source else { continue };
            let Some(aff) = raster::layer_affine(&layer.transform, src.width, src.height, w, h) else {
                continue;
            };
            if !filled {
                // Skip the background fill when the first layer hides it anyway.
                let hides =
                    i == 0 && src.opaque && layer.transform.opacity >= 1.0 && raster::covers_frame(&aff, src.width, src.height, w, h);
                if !hides {
                    raster::fill(out, canvas.background);
                }
                filled = true;
            }
            raster::draw_layer(out, w, h, src.view(), &aff, layer.transform.opacity);
        }
        if !filled {
            raster::fill(out, canvas.background);
        }
        for f in &clip.filters {
            filters::apply(f, out, w, h, clip.seed);
        }
    }
}

impl FrameCompositor for CpuCompositor {
    fn name(&self) -> &'static str {
        "cpu"
    }

    fn render(&self, plan: &FramePlan, canvas: &Canvas, out: &mut [u8]) -> Result<()> {
        let len = canvas.width as usize * canvas.height as usize * 4;
        if out.len() != len {
            return Err(premiere_core::Error::Invalid(format!(
                "frame buffer is {} bytes, expected {len}",
                out.len()
            )));
        }
        match plan {
            FramePlan::Background => raster::fill(out, canvas.background),
            FramePlan::Single(clip) => self.render_clip(clip, canvas, out),
            FramePlan::Transition { from, to, kind, progress } => {
                let mut scratch = SCRATCH.with(|s| std::mem::take(&mut *s.borrow_mut()));
                scratch.resize(len, 0);
                self.render_clip(to, canvas, out);
                self.render_clip(from, canvas, &mut scratch);
                transitions::combine(*kind, *progress, &scratch, out, canvas.width, canvas.height);
                SCRATCH.with(|s| *s.borrow_mut() = scratch);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::LayerPlan;
    use premiere_core::{Filter, MediaKind, MotionSpec, TransitionKind};
    use std::sync::Arc;

    fn layer(src: Arc<SourceImage>, motion: &MotionSpec, t: f32) -> LayerPlan {
        LayerPlan {
            asset_index: 0,
            kind: MediaKind::Image,
            source_ms: None,
            transform: motion.sample(t),
            max_scale: 1.0,
            source: Some(src),
        }
    }

    fn solid(w: u32, h: u32, c: [u8; 4]) -> Arc<SourceImage> {
        Arc::new(SourceImage::from_straight(w, h, c.repeat((w * h) as usize)))
    }

    #[test]
    fn renders_clip_transition_and_filters() {
        let canvas = Canvas {
            width: 64,
            height: 36,
            background: [0, 255, 0],
        };
        let red = solid(32, 32, [255, 0, 0, 255]);
        let half = solid(8, 8, [0, 0, 255, 128]);
        let still = MotionSpec::default();
        let clip = |src: Arc<SourceImage>, filters: Vec<Filter>| ClipPlan {
            clip_index: 0,
            layers: vec![layer(src, &still, 0.0)],
            filters,
            seed: 1,
        };
        let c = CpuCompositor::new();
        let mut out = vec![0u8; 64 * 36 * 4];
        c.render(&FramePlan::Single(clip(red.clone(), vec![])), &canvas, &mut out).unwrap();
        assert!(out.chunks(4).all(|p| p == [255, 0, 0, 255]));

        // Semi-transparent layer shows the background colour through it.
        c.render(&FramePlan::Single(clip(half, vec![])), &canvas, &mut out).unwrap();
        let p = &out[(18 * 64 + 32) * 4..][..4];
        assert!(p[1] > 100 && p[2] > 100 && p[3] == 255, "{p:?}");

        // Missing source: background only.
        let empty = ClipPlan {
            clip_index: 0,
            layers: vec![],
            filters: vec![],
            seed: 0,
        };
        c.render(&FramePlan::Single(empty.clone()), &canvas, &mut out).unwrap();
        assert!(out.chunks(4).all(|p| p == [0, 255, 0, 255]));

        // Crossfade red -> background at 50%.
        let plan = FramePlan::Transition {
            from: clip(red.clone(), vec![]),
            to: empty,
            kind: TransitionKind::Crossfade,
            progress: 0.5,
        };
        c.render(&plan, &canvas, &mut out).unwrap();
        let p = &out[..4];
        assert!((p[0] as i32 - 128).abs() <= 2 && (p[1] as i32 - 128).abs() <= 2, "{p:?}");

        // Filters run after the layers.
        let plan = FramePlan::Single(clip(
            red,
            vec![Filter::ColorGrade {
                brightness: -1.0,
                contrast: 1.0,
                saturation: 1.0,
            }],
        ));
        c.render(&plan, &canvas, &mut out).unwrap();
        assert!(out.chunks(4).all(|p| p == [0, 0, 0, 255]));
        assert!(c.render(&plan, &canvas, &mut [0u8; 4]).is_err());
    }
}
