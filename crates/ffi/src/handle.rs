//! `ProjectHandle`: the thread-safe object native UIs hold on to.

use crate::error::{FfiError, FfiResult};
use crate::types::*;
use premiere_core::{AudioClip, Clip, MediaAsset, MediaKind, MotionSpec, Project, Transition, TransitionKind};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

/// A project being edited. All methods are blocking and may be called from
/// any thread; calls are serialised by an internal mutex. Callers on the main
/// thread should only use the cheap accessors (see `docs/mobile.md`).
///
/// Long operations (`ai_draft`, `run_prompt`, `render_frame`, `start_export`)
/// take the lock only long enough to clone the `Project`, work on the copy
/// without holding it, and lock again to apply the result.
#[derive(uniffi::Object)]
pub struct ProjectHandle {
    inner: Mutex<Project>,
}

impl ProjectHandle {
    fn wrap(project: Project) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(project),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Project> {
        // A panic while editing must not brick the UI: the model is plain
        // data, so recovering the guard from a poisoned lock is safe.
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Runs `f` with exclusive access to the project (for Rust-side callers).
    pub fn with_project<R>(&self, f: impl FnOnce(&mut Project) -> R) -> R {
        f(&mut self.lock())
    }

    /// Replaces the whole project (used by long-running jobs such as the AI director).
    pub fn replace(&self, project: Project) {
        *self.lock() = project;
    }

    /// A snapshot copy of the project for off-lock work (render, AI).
    pub fn snapshot(&self) -> Project {
        self.lock().clone()
    }
}

fn not_found(what: &str, id: &str) -> FfiError {
    FfiError::NotFound(format!("{what} {id}"))
}

fn clip_mut<'a>(p: &'a mut Project, id: &str) -> FfiResult<&'a mut Clip> {
    p.timeline
        .clips
        .iter_mut()
        .find(|c| c.id == id)
        .ok_or_else(|| not_found("clip", id))
}

#[uniffi::export]
impl ProjectHandle {
    /// Creates an empty project.
    #[uniffi::constructor]
    pub fn new(name: String) -> Arc<Self> {
        Self::wrap(Project::new(name))
    }

    /// Loads a `.premiere` file.
    #[uniffi::constructor]
    pub fn load(path: String) -> FfiResult<Arc<Self>> {
        Ok(Self::wrap(Project::load(Path::new(&path))?))
    }

    /// Parses a project from its JSON representation.
    #[uniffi::constructor]
    pub fn from_json(json: String) -> FfiResult<Arc<Self>> {
        let p: Project = serde_json::from_str(&json).map_err(premiere_core::Error::from)?;
        if p.format_version > premiere_core::PROJECT_FORMAT_VERSION {
            return Err(premiere_core::Error::Unsupported(format!("project format v{} is too new", p.format_version)).into());
        }
        Ok(Self::wrap(p))
    }

    pub fn save(&self, path: String) -> FfiResult<()> {
        Ok(self.lock().save(Path::new(&path))?)
    }

    pub fn to_json(&self) -> FfiResult<String> {
        Ok(serde_json::to_string_pretty(&*self.lock()).map_err(premiere_core::Error::from)?)
    }

    pub fn id(&self) -> String {
        self.lock().id.clone()
    }

    pub fn name(&self) -> String {
        self.lock().name.clone()
    }

    pub fn set_name(&self, name: String) {
        self.lock().name = name;
    }

    pub fn brief(&self) -> String {
        self.lock().brief.clone()
    }

    pub fn set_brief(&self, brief: String) {
        self.lock().brief = brief;
    }

    pub fn aspect(&self) -> FfiAspectRatio {
        self.lock().settings.aspect.into()
    }

    pub fn set_aspect(&self, aspect: FfiAspectRatio) {
        self.lock().settings.aspect = aspect.into();
    }

    // ---- media bin -------------------------------------------------------

    pub fn assets(&self) -> Vec<FfiAsset> {
        self.lock().assets.iter().map(FfiAsset::from).collect()
    }

    /// Registers a local file (kind guessed from its extension) and returns
    /// the asset id. Adding the same path twice returns the existing id.
    pub fn add_asset_from_path(&self, path: String) -> FfiResult<String> {
        if !Path::new(&path).is_file() {
            return Err(FfiError::Io(format!("no such file: {path}")));
        }
        let asset = MediaAsset::from_path(path)?;
        Ok(self.lock().add_asset(asset))
    }

    /// Imports a media file the app has copied into its storage and returns
    /// the asset. Still images are decoded and measured in Rust (an
    /// undecodable image is rejected); for videos and audio pass the
    /// metadata the platform read (AVAsset / MediaMetadataRetriever) in
    /// `info`: video clips need their size to render. Importing the same
    /// path twice returns the existing asset.
    pub fn import_media(&self, path: String, info: Option<FfiMediaInfo>) -> FfiResult<FfiAsset> {
        if !Path::new(&path).is_file() {
            return Err(FfiError::Io(format!("no such file: {path}")));
        }
        let mut asset = MediaAsset::from_path(path)?;
        if asset.kind == MediaKind::Image {
            premiere_engine::probe_asset(&mut asset).map_err(|e| FfiError::Invalid(format!("cannot read image {}: {e}", asset.name)))?;
            // ffprobe (desktop builds) can "succeed" on garbage with a 0x0 size.
            if asset.width.unwrap_or(0) == 0 || asset.height.unwrap_or(0) == 0 {
                return Err(FfiError::Invalid(format!("cannot read image {}: no picture size", asset.name)));
            }
        }
        if let Some(info) = info {
            info.apply(&mut asset);
        }
        let mut p = self.lock();
        let id = p.add_asset(asset);
        Ok(FfiAsset::from(p.asset(&id).expect("just added")))
    }

    /// Updates the metadata of an asset (e.g. once the platform finished probing it).
    pub fn set_asset_info(&self, id: String, info: FfiMediaInfo) -> FfiResult<()> {
        let mut p = self.lock();
        let asset = p.assets.iter_mut().find(|a| a.id == id).ok_or_else(|| not_found("asset", &id))?;
        info.apply(asset);
        Ok(())
    }

    /// Removes an asset together with every clip / music clip that uses it.
    pub fn remove_asset(&self, id: String) -> FfiResult<()> {
        let mut p = self.lock();
        let before = p.assets.len();
        p.assets.retain(|a| a.id != id);
        if p.assets.len() == before {
            return Err(not_found("asset", &id));
        }
        p.timeline.clips.retain(|c| c.asset_id != id);
        for c in &mut p.timeline.clips {
            c.overlays.retain(|o| o.asset_id != id);
        }
        p.timeline.music.retain(|m| m.asset_id != id);
        Ok(())
    }

    // ---- video track -----------------------------------------------------

    pub fn clips(&self) -> Vec<FfiClip> {
        let p = self.lock();
        p.timeline
            .clips
            .iter()
            .enumerate()
            .map(|(i, c)| FfiClip::from_clip(c, p.timeline.clip_start_ms(i)))
            .collect()
    }

    /// Appends a clip for `asset_id` and returns the clip id.
    pub fn append_clip(&self, asset_id: String, duration_ms: u64) -> FfiResult<String> {
        let mut p = self.lock();
        let asset = p.asset(&asset_id).ok_or_else(|| not_found("asset", &asset_id))?;
        if asset.kind == MediaKind::Audio {
            return Err(FfiError::Invalid("audio assets belong on the music track".into()));
        }
        let clip = Clip::new(asset, duration_ms);
        let id = clip.id.clone();
        p.timeline.clips.push(clip);
        Ok(id)
    }

    pub fn remove_clip(&self, id: String) -> FfiResult<()> {
        let mut p = self.lock();
        let i = p
            .timeline
            .clips
            .iter()
            .position(|c| c.id == id)
            .ok_or_else(|| not_found("clip", &id))?;
        p.timeline.clips.remove(i);
        Ok(())
    }

    /// Moves a clip so that it ends up at `to_index` in the final order.
    pub fn move_clip(&self, id: String, to_index: u32) -> FfiResult<()> {
        let mut p = self.lock();
        let clips = &mut p.timeline.clips;
        let from = clips.iter().position(|c| c.id == id).ok_or_else(|| not_found("clip", &id))?;
        let to = to_index as usize;
        if to >= clips.len() {
            return Err(FfiError::Invalid(format!("index {to} out of range (len {})", clips.len())));
        }
        let clip = clips.remove(from);
        clips.insert(to, clip);
        Ok(())
    }

    pub fn set_clip_duration(&self, id: String, duration_ms: u64) -> FfiResult<()> {
        if duration_ms == 0 {
            return Err(FfiError::Invalid("duration must be > 0".into()));
        }
        clip_mut(&mut self.lock(), &id)?.duration_ms = duration_ms;
        Ok(())
    }

    pub fn set_clip_role(&self, id: String, role: FfiClipRole) -> FfiResult<()> {
        clip_mut(&mut self.lock(), &id)?.role = role.into();
        Ok(())
    }

    /// Sets the clip's motion from a `MotionSpec` JSON document.
    pub fn set_clip_motion_json(&self, id: String, json: String) -> FfiResult<()> {
        let motion: MotionSpec = serde_json::from_str(&json).map_err(premiere_core::Error::from)?;
        clip_mut(&mut self.lock(), &id)?.motion = motion;
        Ok(())
    }

    pub fn clip_motion_json(&self, id: String) -> FfiResult<String> {
        let motion = clip_mut(&mut self.lock(), &id)?.motion.clone();
        Ok(serde_json::to_string(&motion).map_err(premiere_core::Error::from)?)
    }

    /// Applies one of [`crate::motion_presets`] (`push_in`, `pan_left`, ...).
    pub fn set_clip_motion_preset(&self, id: String, preset: String) -> FfiResult<()> {
        let motion =
            premiere_ai::motion_preset(&preset, 0).ok_or_else(|| FfiError::Invalid(format!("unknown motion preset `{preset}`")))?;
        clip_mut(&mut self.lock(), &id)?.motion = motion;
        Ok(())
    }

    /// Removes every filter (colour grade, vignette ...) from the clip.
    pub fn clear_clip_filters(&self, id: String) -> FfiResult<()> {
        clip_mut(&mut self.lock(), &id)?.filters.clear();
        Ok(())
    }

    /// Sets the transition from the previous clip into this one.
    /// `Cut` (or a zero duration) removes the transition.
    pub fn set_clip_transition(&self, id: String, kind: FfiTransitionKind, duration_ms: u64) -> FfiResult<()> {
        let kind: TransitionKind = kind.into();
        clip_mut(&mut self.lock(), &id)?.transition_in = if kind == TransitionKind::Cut || duration_ms == 0 {
            None
        } else {
            Some(Transition { kind, duration_ms })
        };
        Ok(())
    }

    /// Total duration of the video track in milliseconds.
    pub fn duration_ms(&self) -> u64 {
        self.lock().timeline.duration_ms()
    }

    /// Timeline start of the clip at `index` (an index past the end returns the total duration).
    pub fn clip_start_ms(&self, index: u32) -> u64 {
        self.lock().timeline.clip_start_ms(index as usize)
    }

    // ---- music track -----------------------------------------------------

    pub fn music(&self) -> Vec<FfiAudioClip> {
        self.lock().timeline.music.iter().map(FfiAudioClip::from).collect()
    }

    /// Adds an audio asset to the music track and returns the music clip id.
    pub fn add_music(&self, asset_id: String) -> FfiResult<String> {
        let mut p = self.lock();
        let asset = p.asset(&asset_id).ok_or_else(|| not_found("asset", &asset_id))?;
        if asset.kind != MediaKind::Audio {
            return Err(FfiError::Invalid(format!("{} is not an audio asset", asset.name)));
        }
        let clip = AudioClip::new(asset);
        let id = clip.id.clone();
        p.timeline.music.push(clip);
        Ok(id)
    }

    pub fn remove_music(&self, id: String) -> FfiResult<()> {
        let mut p = self.lock();
        let before = p.timeline.music.len();
        p.timeline.music.retain(|m| m.id != id);
        if p.timeline.music.len() == before {
            return Err(not_found("music clip", &id));
        }
        Ok(())
    }

    /// Linear gain; 1.0 = unchanged. Must be finite and within `0.0..=4.0`.
    pub fn set_music_volume(&self, id: String, volume: f32) -> FfiResult<()> {
        if !volume.is_finite() || !(0.0..=4.0).contains(&volume) {
            return Err(FfiError::Invalid(format!("volume {volume} out of range 0..=4")));
        }
        let mut p = self.lock();
        let m = p
            .timeline
            .music
            .iter_mut()
            .find(|m| m.id == id)
            .ok_or_else(|| not_found("music clip", &id))?;
        m.volume = volume;
        Ok(())
    }
}
