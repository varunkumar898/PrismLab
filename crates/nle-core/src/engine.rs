use crate::CoreError;
use crate::assets::AssetLibrary;
use crate::color::{ColorError, ColorPipeline, Lut3d, RgbaImage, WorkingSpace};
use crate::commands::UndoStack;
use crate::export::{ExportJob, RenderQueue};
use crate::ffi::{ColorInfo, FfmpegSubprocessAdapter, RationalFps};
use crate::images::ImageFormat;
use crate::model::{
    Clip, ColorGrade, Marker, MediaAsset, Page, Project, Timecode, Timeline, Tool, Track,
    TrackKind, ViewerFocus, next_available_id, validate_project,
};
use crate::plugins::{PluginRegistry, PluginRequest, PluginResponse};
use crate::shortcuts::Action;
use rayon::prelude::*;
use rayon::{ThreadPool, ThreadPoolBuilder};
use serde::{Deserialize, Serialize};
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Lightweight revision-based view of editor state avoiding full-project clones per UI frame.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditorSnapshot {
    pub revision: u64,
    pub project: Arc<Project>,
    pub active_page: Page,
    pub active_tool: Tool,
    pub viewer_focus: ViewerFocus,
    pub selected_clip_id: Option<u64>,
    pub playing: bool,
    pub shuttle_speed: i32,
    pub zoom_to_fit: bool,
    pub timecode: String,
    pub total_timecode: String,
    pub undo_depth: usize,
    pub redo_depth: usize,
    pub last_status: String,
    pub waveform_samples: Vec<f32>,
}

#[derive(Debug, Clone)]
struct PreviewCache {
    revision: u64,
    frame: i64,
    width: u32,
    height: u32,
    image: RgbaImage,
}

/// Core pure-Rust NLE state machine with a bounded `rayon` work-stealing pool.
#[derive(Debug)]
pub struct EditorEngine {
    project: Project,
    cached_project: Arc<Project>,
    revision: u64,
    dirty: bool,
    active_page: Page,
    active_tool: Tool,
    viewer_focus: ViewerFocus,
    selected_clip_id: Option<u64>,
    playing: bool,
    shuttle_speed: i32,
    zoom_to_fit: bool,
    next_id: u64,
    history: UndoStack,
    last_status: String,
    pool: ThreadPool,
    waveform_samples: Vec<f32>,
    color_pipeline: ColorPipeline,
    lut_name: Option<String>,
    preview_cache: Option<PreviewCache>,
    plugins: PluginRegistry,
    assets: AssetLibrary,
    render_queue: RenderQueue,
}

impl EditorEngine {
    pub fn new_demo() -> Result<Self, CoreError> {
        let threads = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(2)
            .clamp(1, 8);
        let pool = ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("nle-worker-{i}"))
            .build()
            .map_err(|e| CoreError::PoolBuild(e.to_string()))?;

        let project = demo_project();
        let cached_project = Arc::new(project.clone());
        let mut engine = Self {
            project,
            cached_project,
            revision: 1,
            dirty: false,
            active_page: Page::Edit,
            active_tool: Tool::Select,
            viewer_focus: ViewerFocus::Timeline,
            selected_clip_id: Some(101),
            playing: false,
            shuttle_speed: 0,
            zoom_to_fit: true,
            next_id: 500,
            history: UndoStack::default(),
            last_status: "Ready — Press Shift+2..9 for pages, Space/J/K/L for transport".to_owned(),
            pool,
            waveform_samples: Vec::new(),
            color_pipeline: ColorPipeline::default(),
            lut_name: None,
            preview_cache: None,
            plugins: PluginRegistry::new(Vec::new()),
            assets: AssetLibrary::new("PrismLab Library"),
            render_queue: RenderQueue::new(2),
        };
        engine.waveform_samples = engine.compute_waveform_summary(64);
        Ok(engine)
    }

    /// Creates a fresh empty project (no pre-seeded cached clips on timeline or media pool).
    pub fn new_empty() -> Result<Self, CoreError> {
        Self::new_empty_named("New Project 1")
    }

    /// Creates a fresh empty project with an explicit project name.
    pub fn new_empty_named(name: &str) -> Result<Self, CoreError> {
        let threads = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(2)
            .clamp(1, 8);
        let pool = ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("nle-worker-{i}"))
            .build()
            .map_err(|e| CoreError::PoolBuild(e.to_string()))?;

        let project = Project {
            name: name.to_owned(),
            media_pool: Vec::new(),
            timeline: Timeline {
                name: "Timeline 1".to_owned(),
                fps: 24,
                playhead_frame: 0,
                mark_in: None,
                mark_out: None,
                tracks: vec![
                    Track {
                        id: 1,
                        name: "Video 1".to_owned(),
                        kind: TrackKind::Video,
                        muted: false,
                        locked: false,
                        clips: Vec::new(),
                    },
                    Track {
                        id: 2,
                        name: "Audio 1".to_owned(),
                        kind: TrackKind::Audio,
                        muted: false,
                        locked: false,
                        clips: Vec::new(),
                    },
                ],
                markers: Vec::new(),
            },
        };
        let cached_project = Arc::new(project.clone());
        let next_id = next_available_id(&project);
        Ok(Self {
            project,
            cached_project,
            revision: 1,
            dirty: false,
            active_page: Page::Edit,
            active_tool: Tool::Select,
            viewer_focus: ViewerFocus::Timeline,
            selected_clip_id: None,
            playing: false,
            shuttle_speed: 0,
            zoom_to_fit: true,
            next_id,
            history: UndoStack::default(),
            last_status: String::new(),
            pool,
            waveform_samples: Vec::new(),
            color_pipeline: ColorPipeline::default(),
            lut_name: None,
            preview_cache: None,
            plugins: PluginRegistry::new(Vec::new()),
            assets: AssetLibrary::new("PrismLab Library"),
            render_queue: RenderQueue::new(2),
        })
    }

    /// Renders (and caches) the current timeline frame as an RGBA image through the real
    /// frame renderer: clip compositing, per-clip grade, then the global LUT / working space.
    #[must_use]
    pub fn preview_frame(&mut self, width: u32, height: u32) -> RgbaImage {
        let w = width.clamp(16, 1920);
        let h = height.clamp(16, 1080);
        let frame = self.project.timeline.playhead_frame;
        if let Some(cache) = &self.preview_cache
            && cache.revision == self.revision
            && cache.frame == frame
            && cache.width == w
            && cache.height == h
        {
            return cache.image.clone();
        }
        let image = self.render_preview_uncached(w, h);
        self.preview_cache = Some(PreviewCache {
            revision: self.revision,
            frame,
            width: w,
            height: h,
            image: image.clone(),
        });
        image
    }

    /// Renders the current timeline frame without reading or updating the preview cache.
    #[must_use]
    pub fn render_preview_uncached(&self, width: u32, height: u32) -> RgbaImage {
        let mut source = crate::export::SyntheticRenderSource;
        let frame = self.project.timeline.playhead_frame;
        crate::export::render_timeline_frame(
            &mut source,
            &self.project,
            frame,
            width.max(1),
            height.max(1),
            &self.color_pipeline,
        )
    }

    #[must_use]
    pub const fn color_pipeline(&self) -> &ColorPipeline {
        &self.color_pipeline
    }

    #[must_use]
    pub fn lut_name(&self) -> Option<&str> {
        self.lut_name.as_deref()
    }

    pub fn set_working_space(&mut self, space: WorkingSpace) {
        if self.color_pipeline.working_space != space {
            self.color_pipeline.working_space = space;
            self.preview_cache = None;
            self.mark_mutated();
            self.last_status = format!("Working space: {space:?}");
        }
    }

    /// Loads a `.cube` / `.3dl` LUT and applies it to the preview pipeline.
    pub fn load_lut_file(&mut self, path: &Path) -> Result<String, ColorError> {
        let lut = Lut3d::load(path)?;
        let size = lut.size;
        let label = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "LUT".to_owned());
        self.color_pipeline.lut = Some(lut);
        self.lut_name = Some(label.clone());
        self.preview_cache = None;
        self.mark_mutated();
        self.last_status = format!("Loaded LUT {label} ({size}^3)");
        Ok(label)
    }

    pub fn clear_lut(&mut self) {
        if self.color_pipeline.lut.is_some() || self.lut_name.is_some() {
            self.color_pipeline.lut = None;
            self.lut_name = None;
            self.preview_cache = None;
            self.mark_mutated();
        }
        self.last_status = "Cleared grading LUT".to_owned();
    }

    #[must_use]
    pub const fn render_queue(&self) -> &RenderQueue {
        &self.render_queue
    }

    /// Validates and queues an export job onto the bounded render pool.
    pub fn queue_export(&mut self, job: ExportJob) -> Result<u64, crate::export::ExportError> {
        let label = job.label.clone();
        let id = self.render_queue.submit(job)?;
        self.last_status = format!("Queued render job #{id}: {label}");
        Ok(id)
    }

    #[must_use]
    pub const fn plugin_registry(&self) -> &PluginRegistry {
        &self.plugins
    }

    pub fn plugin_registry_mut(&mut self) -> &mut PluginRegistry {
        &mut self.plugins
    }

    /// Adds a plugin search directory and immediately rescans all configured directories.
    pub fn add_plugin_search_dir(&mut self, dir: PathBuf) {
        if !self.plugins.search_dirs.contains(&dir) {
            self.plugins.search_dirs.push(dir);
        }
        self.refresh_plugins();
    }

    pub fn refresh_plugins(&mut self) {
        self.plugins.refresh();
        let count = self.plugins.entries.len();
        let warnings = self.plugins.license_warnings().len();
        self.last_status = format!("Discovered {count} plugin(s), {warnings} license warning(s)");
    }

    /// Invokes an enabled isolated worker plugin; failures quarantine the plugin with an error.
    pub fn invoke_plugin(
        &mut self,
        id: &str,
        request: &PluginRequest,
    ) -> Result<PluginResponse, crate::plugins::PluginError> {
        let result = self.plugins.invoke(id, request);
        match &result {
            Ok(_) => self.last_status = format!("Plugin '{id}' completed '{}'", request.op),
            Err(err) => self.last_status = format!("Plugin '{id}' failed: {err}"),
        }
        result
    }

    #[must_use]
    pub const fn asset_library(&self) -> &AssetLibrary {
        &self.assets
    }

    pub fn asset_library_mut(&mut self) -> &mut AssetLibrary {
        &mut self.assets
    }

    /// Imports media files into the media pool, probing real media with `ffprobe` when available
    /// and falling back to in-crate image/WAV readers or an online placeholder otherwise.
    /// Returns the imported asset names; failures are reported in `last_status`.
    pub fn import_media_paths(&mut self, paths: &[PathBuf]) -> Vec<String> {
        let mut imported = Vec::new();
        let mut errors = Vec::new();
        for path in paths {
            let id = self.alloc_id();
            match probe_media_asset(path, id) {
                Ok(asset) => {
                    imported.push(asset.name.clone());
                    self.project.media_pool.push(asset);
                }
                Err(err) => errors.push(format!("{}: {err}", path.display())),
            }
        }
        if !imported.is_empty() {
            self.waveform_samples = self.compute_waveform_summary(64);
            self.mark_mutated();
            self.last_status = format!(
                "Imported {} file(s): {}{}",
                imported.len(),
                imported.join(", "),
                if errors.is_empty() {
                    String::new()
                } else {
                    format!(" ({} failed)", errors.len())
                }
            );
        } else if let Some(first) = errors.first() {
            self.last_status = format!("Import failed — {first}");
        }
        imported
    }

    /// Imports every supported media file directly inside `dir` (non-recursive, bounded to 64 files).
    pub fn import_media_folder(&mut self, dir: &Path) -> Vec<String> {
        let Ok(read_dir) = fs::read_dir(dir) else {
            self.last_status = format!("Cannot read media folder {}", dir.display());
            return Vec::new();
        };
        let mut paths: Vec<PathBuf> = read_dir
            .flatten()
            .take(64)
            .map(|e| e.path())
            .filter(|p| p.is_file() && media_extension_supported(p))
            .collect();
        paths.sort();
        self.import_media_paths(&paths)
    }

    fn mark_mutated(&mut self) {
        self.revision = self.revision.saturating_add(1);
        self.dirty = true;
        self.cached_project = Arc::new(self.project.clone());
    }

    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    #[must_use]
    pub const fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Computes synthetic waveform peak summaries across our bounded `rayon` pool.
    #[must_use]
    pub fn compute_waveform_summary(&self, bins: usize) -> Vec<f32> {
        let total = self.project.timeline.total_duration_frames().max(1);
        let pool_result = self.pool.install(|| {
            catch_unwind(AssertUnwindSafe(|| {
                (0..bins)
                    .into_par_iter()
                    .map(|idx| {
                        let t = (idx as f32 / bins.max(1) as f32) * (total as f32 * 0.15);
                        let raw = (t.sin().abs() * 0.65) + ((t * 2.7).cos().abs() * 0.3);
                        raw.clamp(0.08, 0.98)
                    })
                    .collect::<Vec<f32>>()
            }))
        });
        pool_result.unwrap_or_else(|_| vec![0.25; bins])
    }

    #[must_use]
    pub fn snapshot(&self) -> EditorSnapshot {
        let tc = Timecode {
            fps: self.project.timeline.fps,
        };
        EditorSnapshot {
            revision: self.revision,
            project: Arc::clone(&self.cached_project),
            active_page: self.active_page,
            active_tool: self.active_tool,
            viewer_focus: self.viewer_focus,
            selected_clip_id: self.selected_clip_id,
            playing: self.playing,
            shuttle_speed: self.shuttle_speed,
            zoom_to_fit: self.zoom_to_fit,
            timecode: tc.format_frames(self.project.timeline.playhead_frame),
            total_timecode: tc.format_frames(self.project.timeline.total_duration_frames()),
            undo_depth: self.history.undo_len(),
            redo_depth: self.history.redo_len(),
            last_status: self.last_status.clone(),
            waveform_samples: self.waveform_samples.clone(),
        }
    }

    pub fn set_playhead(&mut self, frame: i64) {
        let max_frame = self.project.timeline.total_duration_frames().max(0);
        let clamped = frame.clamp(0, max_frame);
        if clamped != self.project.timeline.playhead_frame {
            self.project.timeline.playhead_frame = clamped;
            self.mark_mutated();
        }
    }

    pub fn select_clip(&mut self, clip_id: Option<u64>) {
        self.selected_clip_id = clip_id;
        self.last_status = match clip_id {
            Some(id) => format!("Selected clip #{id}"),
            None => "Cleared clip selection".to_owned(),
        };
    }

    pub fn update_selected_grade(&mut self, grade: ColorGrade) {
        let Some(target_id) = self.selected_clip_id else {
            self.last_status = "No clip selected for color grade".to_owned();
            return;
        };
        let prev = self.project.timeline.clone();
        let mut updated = false;
        for track in &mut self.project.timeline.tracks {
            for clip in &mut track.clips {
                if clip.id == target_id {
                    clip.grade = grade.clone();
                    updated = true;
                }
            }
        }
        if updated {
            self.history.push(prev);
            self.mark_mutated();
            self.last_status = format!("Updated grade on clip #{target_id}");
        }
    }

    /// Frame-accurate non-destructive trim of a clip's left (`in`) or right (`out`) edge.
    /// Clamps trim to source media length when `clip.asset_id` links to a known `MediaAsset`.
    pub fn trim_clip(&mut self, clip_id: u64, edge: &str, delta: i64) -> bool {
        let asset_lengths: std::collections::BTreeMap<u64, i64> = self
            .project
            .media_pool
            .iter()
            .map(|a| (a.id, a.duration_frames))
            .collect();

        let prev = self.project.timeline.clone();
        let mut changed = false;

        for track in &mut self.project.timeline.tracks {
            if track.locked {
                continue;
            }
            if let Some(clip) = track.clips.iter_mut().find(|c| c.id == clip_id) {
                let source_max = clip
                    .asset_id
                    .and_then(|aid| asset_lengths.get(&aid).copied());
                match edge {
                    "left" => {
                        let min_by_source = -clip.source_in_frame;
                        let min_by_timeline = -clip.start_frame;
                        let min_shift = min_by_source.max(min_by_timeline);
                        let max_shift = clip.duration_frames - 1;
                        let applied = delta.clamp(min_shift, max_shift);
                        if applied != 0 {
                            clip.start_frame = clip.start_frame.saturating_add(applied);
                            clip.duration_frames = clip.duration_frames.saturating_sub(applied);
                            clip.source_in_frame = clip.source_in_frame.saturating_add(applied);
                            changed = true;
                        }
                    }
                    "right" => {
                        let max_dur = source_max
                            .map(|src_len| (src_len - clip.source_in_frame).max(1))
                            .unwrap_or(i64::MAX / 2);
                        let new_dur = clip.duration_frames.saturating_add(delta).clamp(1, max_dur);
                        if new_dur != clip.duration_frames {
                            clip.duration_frames = new_dur;
                            changed = true;
                        }
                    }
                    _ => {}
                }
                break;
            }
        }

        if changed {
            self.history.push(prev);
            self.waveform_samples = self.compute_waveform_summary(64);
            self.mark_mutated();
            self.last_status = format!("Trimmed clip #{clip_id} {edge} edge by {delta:+}f");
        } else {
            self.last_status = format!("Trim ignored on clip #{clip_id} (locked, source bound, or invalid edge)");
        }
        changed
    }

    /// Moves a clip to a new start frame and optionally onto a different unlocked track.
    /// Rejects invalid or locked `target_track_id` explicitly (returns `false`, no silent fallback).
    pub fn move_clip(&mut self, clip_id: u64, new_start_frame: i64, target_track_id: Option<u64>) -> bool {
        let dest_idx_opt = match target_track_id {
            Some(tid) => {
                match self
                    .project
                    .timeline
                    .tracks
                    .iter()
                    .position(|t| t.id == tid && !t.locked)
                {
                    Some(idx) => Some(idx),
                    None => {
                        self.last_status = format!("Destination track #{tid} does not exist or is locked");
                        return false;
                    }
                }
            }
            None => None,
        };

        let prev = self.project.timeline.clone();
        let mut extracted: Option<(usize, Clip)> = None;

        for (ti, track) in self.project.timeline.tracks.iter_mut().enumerate() {
            if track.locked {
                continue;
            }
            if let Some(pos) = track.clips.iter().position(|c| c.id == clip_id) {
                let clip = track.clips.remove(pos);
                extracted = Some((ti, clip));
                break;
            }
        }

        let Some((src_idx, mut clip)) = extracted else {
            self.last_status = format!("Clip #{clip_id} not found or source track locked");
            return false;
        };

        let dest_idx = dest_idx_opt.unwrap_or(src_idx);
        clip.start_frame = new_start_frame.max(0);
        clip.track_id = self.project.timeline.tracks[dest_idx].id;
        self.project.timeline.tracks[dest_idx].clips.push(clip);
        self.project.timeline.tracks[dest_idx]
            .clips
            .sort_by_key(|c| c.start_frame);

        self.history.push(prev);
        self.mark_mutated();
        self.last_status = format!("Moved clip #{clip_id} to frame {}", new_start_frame.max(0));
        true
    }

    /// Toggles track mute state (undoable).
    pub fn toggle_track_mute(&mut self, track_id: u64) -> bool {
        let prev = self.project.timeline.clone();
        for track in &mut self.project.timeline.tracks {
            if track.id == track_id {
                track.muted = !track.muted;
                let msg = format!(
                    "Track {} {}",
                    track.name,
                    if track.muted { "muted" } else { "unmuted" }
                );
                self.history.push(prev);
                self.mark_mutated();
                self.last_status = msg;
                return true;
            }
        }
        false
    }

    /// Toggles track lock state (undoable).
    pub fn toggle_track_lock(&mut self, track_id: u64) -> bool {
        let prev = self.project.timeline.clone();
        for track in &mut self.project.timeline.tracks {
            if track.id == track_id {
                track.locked = !track.locked;
                let msg = format!(
                    "Track {} {}",
                    track.name,
                    if track.locked { "locked" } else { "unlocked" }
                );
                self.history.push(prev);
                self.mark_mutated();
                self.last_status = msg;
                return true;
            }
        }
        false
    }

    /// Appends a Media Pool asset to an unlocked track (at `start_frame` or track end).
    pub fn append_media_asset(&mut self, asset_id: u64, track_id: u64, start_frame: Option<i64>) -> Option<u64> {
        let asset = self.project.media_pool.iter().find(|a| a.id == asset_id)?.clone();
        let prev = self.project.timeline.clone();
        let new_id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);

        let track = self
            .project
            .timeline
            .tracks
            .iter_mut()
            .find(|t| t.id == track_id && !t.locked)?;

        let place_at = start_frame.unwrap_or_else(|| {
            track.clips.iter().map(Clip::end_frame).max().unwrap_or(0)
        });
        let color = match track.kind {
            TrackKind::Video => "#3e4c5c",
            TrackKind::Audio => "#355447",
        };
        track.clips.push(Clip {
            id: new_id,
            asset_id: Some(asset.id),
            name: asset.name.clone(),
            track_id: track.id,
            start_frame: place_at.max(0),
            duration_frames: asset.duration_frames.max(1),
            source_in_frame: 0,
            color_hex: color.to_owned(),
            grade: ColorGrade::default(),
        });
        track.clips.sort_by_key(|c| c.start_frame);

        self.history.push(prev);
        self.selected_clip_id = Some(new_id);
        self.waveform_samples = self.compute_waveform_summary(64);
        self.mark_mutated();
        self.last_status = format!("Added {} (#{new_id}) at frame {}", asset.name, place_at.max(0));
        Some(new_id)
    }

    /// Convenience: imports files and appends each readable file to the first unlocked track whose
    /// kind matches (video/image to a video track, audio to an audio track), in order.
    pub fn import_and_append(&mut self, paths: &[PathBuf]) -> usize {
        let names = self.import_media_paths(paths);
        let mut appended = 0_usize;
        for name in &names {
            let Some(asset) = self.project.media_pool.iter().find(|a| &a.name == name).cloned() else {
                continue;
            };
            let want_audio = asset.has_audio && asset.width == 0 && asset.height == 0;
            let kind = if want_audio { TrackKind::Audio } else { TrackKind::Video };
            let track_id = self
                .project
                .timeline
                .tracks
                .iter()
                .find(|t| t.kind == kind && !t.locked)
                .map(|t| t.id);
            if let Some(track_id) = track_id
                && self.append_media_asset(asset.id, track_id, None).is_some()
            {
                appended += 1;
            }
        }
        appended
    }

    /// Exports the current project as pretty-printed JSON.
    pub fn export_project_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(&self.project)
    }

    /// Replaces the current project from a validated JSON payload and recalculates `next_id`.
    pub fn import_project_json(&mut self, json: &str) -> Result<(), CoreError> {
        let project: Project = serde_json::from_str(json)?;
        validate_project(&project)?;
        self.next_id = next_available_id(&project);
        self.project = project;
        self.cached_project = Arc::new(self.project.clone());
        self.preview_cache = None;
        self.revision = self.revision.saturating_add(1);
        self.dirty = false;
        self.history = UndoStack::default();
        self.selected_clip_id = None;
        self.waveform_samples = self.compute_waveform_summary(64);
        self.last_status = format!("Loaded project '{}'", self.project.name);
        Ok(())
    }

    /// Atomically saves the project to `path` via temp-file write + rename.
    pub fn save_project_atomic(&mut self, path: &Path) -> Result<(), CoreError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = self.export_project_json()?;
        let tmp_path = path.with_extension("tmp");
        fs::write(&tmp_path, json.as_bytes())?;
        fs::rename(&tmp_path, path)?;
        self.dirty = false;
        self.last_status = format!("Saved '{}'", path.display());
        Ok(())
    }

    /// Loads and validates a project file from `path`.
    pub fn load_project_from_file(&mut self, path: &Path) -> Result<(), CoreError> {
        let json = fs::read_to_string(path)?;
        self.import_project_json(&json)
    }

    /// Writes an atomic autosave snapshot when there are unsaved changes.
    pub fn autosave_to(&mut self, autosave_dir: &Path) -> Result<Option<std::path::PathBuf>, CoreError> {
        if !self.dirty {
            return Ok(None);
        }
        fs::create_dir_all(autosave_dir)?;
        let stem = crate::paths::sanitize_filename_stem(&self.project.name);
        let path = autosave_dir.join(format!("{stem}.autosave.json"));
        let json = self.export_project_json()?;
        let tmp_path = path.with_extension("tmp");
        fs::write(&tmp_path, json.as_bytes())?;
        fs::rename(&tmp_path, &path)?;
        Ok(Some(path))
    }

    /// Loads the newest valid autosave recovery file in `autosave_dir`, if present.
    pub fn recover_latest_autosave(&mut self, autosave_dir: &Path) -> Result<Option<std::path::PathBuf>, CoreError> {
        if !autosave_dir.is_dir() {
            return Ok(None);
        }
        let mut newest: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
        for entry in fs::read_dir(autosave_dir)?.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Ok(meta) = entry.metadata()
                && let Ok(modified) = meta.modified()
            {
                let replace = newest.as_ref().is_none_or(|(t, _)| modified > *t);
                if replace {
                    newest = Some((modified, path));
                }
            }
        }
        let Some((_, target)) = newest else {
            return Ok(None);
        };
        self.load_project_from_file(&target)?;
        self.dirty = true;
        Ok(Some(target))
    }

    /// Advances playback by one tick when playing or shuttling.
    pub fn tick(&mut self, frames: i64) {
        if !self.playing && self.shuttle_speed == 0 {
            return;
        }
        let step = if self.shuttle_speed != 0 {
            i64::from(self.shuttle_speed) * frames
        } else {
            frames
        };
        let max_frame = self.project.timeline.total_duration_frames().max(0);
        let next = self.project.timeline.playhead_frame + step;
        if next < 0 {
            self.project.timeline.playhead_frame = 0;
            self.playing = false;
            self.shuttle_speed = 0;
        } else if next > max_frame {
            self.project.timeline.playhead_frame = max_frame;
            self.playing = false;
            self.shuttle_speed = 0;
        } else {
            self.project.timeline.playhead_frame = next;
        }
        self.mark_mutated();
    }

    pub fn apply_action(&mut self, action: Action) {
        match action {
            Action::SwitchPage { page } => {
                self.active_page = page;
                self.last_status = format!("Switched to {} page ({})", page.label(), page.shortcut_hint());
            }
            Action::TogglePlayPause => {
                if self.playing {
                    self.playing = false;
                    self.shuttle_speed = 0;
                    self.last_status = "Paused".to_owned();
                } else {
                    self.playing = true;
                    self.shuttle_speed = 1;
                    self.last_status = "Playing (1x)".to_owned();
                }
            }
            Action::ShuttleReverse => {
                self.playing = true;
                self.shuttle_speed = match self.shuttle_speed {
                    -1 => -2,
                    -2 => -4,
                    -4 | -8 => -8,
                    _ => -1,
                };
                self.last_status = format!("Shuttle reverse ({}x)", self.shuttle_speed);
            }
            Action::ShuttleStop => {
                self.playing = false;
                self.shuttle_speed = 0;
                self.last_status = "Shuttle stopped".to_owned();
            }
            Action::ShuttleForward => {
                self.playing = true;
                self.shuttle_speed = match self.shuttle_speed {
                    1 => 2,
                    2 => 4,
                    4 | 8 => 8,
                    _ => 1,
                };
                self.last_status = format!("Shuttle forward ({}x)", self.shuttle_speed);
            }
            Action::StepFrame { delta } => {
                self.playing = false;
                self.shuttle_speed = 0;
                let target = self.project.timeline.playhead_frame + delta;
                self.set_playhead(target);
                self.last_status = format!("Stepped to frame {}", self.project.timeline.playhead_frame);
            }
            Action::JumpEditPoint { forward } => {
                let cur = self.project.timeline.playhead_frame;
                let pts = self.project.timeline.edit_points();
                let next = if forward {
                    pts.into_iter().find(|&p| p > cur).unwrap_or(cur)
                } else {
                    pts.into_iter().rev().find(|&p| p < cur).unwrap_or(0)
                };
                self.set_playhead(next);
                self.last_status = format!("Jumped to edit point frame {next}");
            }
            Action::JumpBoundary { to_end } => {
                let target = if to_end {
                    self.project.timeline.total_duration_frames()
                } else {
                    0
                };
                self.set_playhead(target);
                self.last_status = if to_end {
                    "Jumped to timeline end".to_owned()
                } else {
                    "Jumped to timeline start".to_owned()
                };
            }
            Action::SelectTool { tool } => {
                self.active_tool = tool;
                self.last_status = format!("Active tool: {tool:?}");
            }
            Action::SplitAtPlayhead => self.split_at_playhead(),
            Action::MarkIn => {
                let prev = self.project.timeline.clone();
                let f = self.project.timeline.playhead_frame;
                self.project.timeline.mark_in = Some(f);
                self.history.push(prev);
                self.mark_mutated();
                self.last_status = format!("Mark In set at frame {f}");
            }
            Action::MarkOut => {
                let prev = self.project.timeline.clone();
                let f = self.project.timeline.playhead_frame;
                self.project.timeline.mark_out = Some(f);
                self.history.push(prev);
                self.mark_mutated();
                self.last_status = format!("Mark Out set at frame {f}");
            }
            Action::ClearMarks => {
                if self.project.timeline.mark_in.is_some() || self.project.timeline.mark_out.is_some() {
                    let prev = self.project.timeline.clone();
                    self.project.timeline.mark_in = None;
                    self.project.timeline.mark_out = None;
                    self.history.push(prev);
                    self.mark_mutated();
                }
                self.last_status = "Cleared In/Out marks".to_owned();
            }
            Action::AddMarker => {
                let prev = self.project.timeline.clone();
                let id = self.alloc_id();
                let frame = self.project.timeline.playhead_frame;
                self.project.timeline.markers.push(Marker {
                    id,
                    frame,
                    label: format!("M{id}"),
                    color_hex: "#d88a34".to_owned(),
                });
                self.history.push(prev);
                self.mark_mutated();
                self.last_status = format!("Added marker at frame {frame}");
            }
            Action::DeleteClip { ripple } => self.delete_selected_clip(ripple),
            Action::Undo => {
                if let Some(prev) = self.history.undo(&self.project.timeline) {
                    self.project.timeline = prev;
                    self.mark_mutated();
                    self.last_status = "Undo applied".to_owned();
                } else {
                    self.last_status = "Nothing to undo".to_owned();
                }
            }
            Action::Redo => {
                if let Some(next) = self.history.redo(&self.project.timeline) {
                    self.project.timeline = next;
                    self.mark_mutated();
                    self.last_status = "Redo applied".to_owned();
                } else {
                    self.last_status = "Nothing to redo".to_owned();
                }
            }
            Action::ZoomToFit => {
                self.zoom_to_fit = !self.zoom_to_fit;
                self.last_status = if self.zoom_to_fit {
                    "Zoom to Fit: ON".to_owned()
                } else {
                    "Zoom to Fit: Detail (200%)".to_owned()
                };
            }
            Action::ToggleViewerFocus => {
                self.viewer_focus = match self.viewer_focus {
                    ViewerFocus::Source => ViewerFocus::Timeline,
                    ViewerFocus::Timeline => ViewerFocus::Source,
                };
                self.last_status = format!("Viewer focus: {:?}", self.viewer_focus);
            }
        }
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn split_at_playhead(&mut self) {
        let ph = self.project.timeline.playhead_frame;
        let prev = self.project.timeline.clone();
        let mut splits = 0_usize;

        for track in &mut self.project.timeline.tracks {
            if track.locked {
                continue;
            }
            let mut updated = Vec::with_capacity(track.clips.len() + 1);
            for clip in track.clips.drain(..) {
                if ph > clip.start_frame && ph < clip.end_frame() {
                    let left_dur = ph - clip.start_frame;
                    let right_dur = clip.duration_frames - left_dur;
                    let new_id = self.next_id;
                    self.next_id += 1;

                    let mut left = clip.clone();
                    left.duration_frames = left_dur;

                    let mut right = clip;
                    right.id = new_id;
                    right.start_frame = ph;
                    right.duration_frames = right_dur;
                    right.source_in_frame += left_dur;
                    right.name = format!("{}_B", right.name);

                    updated.push(left);
                    updated.push(right);
                    splits += 1;
                } else {
                    updated.push(clip);
                }
            }
            track.clips = updated;
        }

        if splits > 0 {
            self.history.push(prev);
            self.mark_mutated();
            self.last_status = format!("Split {splits} clip(s) at frame {ph}");
        } else {
            self.last_status = format!("No unlocked clip spans playhead frame {ph}");
        }
    }

    fn delete_selected_clip(&mut self, ripple: bool) {
        let Some(target_id) = self.selected_clip_id else {
            self.last_status = "No clip selected to delete".to_owned();
            return;
        };
        let prev = self.project.timeline.clone();
        let mut removed = false;

        for track in &mut self.project.timeline.tracks {
            if track.locked {
                continue;
            }
            if let Some(pos) = track.clips.iter().position(|c| c.id == target_id) {
                let victim = track.clips.remove(pos);
                if ripple {
                    for clip in &mut track.clips {
                        if clip.start_frame >= victim.end_frame() {
                            clip.start_frame -= victim.duration_frames;
                        }
                    }
                }
                removed = true;
                break;
            }
        }

        if removed {
            self.history.push(prev);
            self.selected_clip_id = None;
            self.mark_mutated();
            self.last_status = if ripple {
                format!("Ripple-deleted clip #{target_id}")
            } else {
                format!("Lift-deleted clip #{target_id}")
            };
        } else {
            self.last_status = format!("Clip #{target_id} not found or track locked");
        }
    }
}

fn demo_project() -> Project {
    Project {
        name: "CleanRoom_Studio_Demo".to_owned(),
        media_pool: vec![
            MediaAsset {
                id: 1,
                name: "A001_Establishing.mov".to_owned(),
                duration_frames: 180,
                resolution: "3840x2160".to_owned(),
                codec: "ProRes 422 HQ".to_owned(),
                fps: 24,
                path: None,
                width: 3840,
                height: 2160,
                fps_rational: Some(crate::ffi::RationalFps { num: 24, den: 1 }),
                color: Some(crate::ffi::ColorInfo::default()),
                has_audio: false,
                sample_rate_hz: 0,
                channels: 0,
                proxy_path: None,
            },
            MediaAsset {
                id: 2,
                name: "A002_CloseUp_Dialogue.mov".to_owned(),
                duration_frames: 144,
                resolution: "3840x2160".to_owned(),
                codec: "DNxHR HQX".to_owned(),
                fps: 24,
                path: None,
                width: 3840,
                height: 2160,
                fps_rational: Some(crate::ffi::RationalFps { num: 24, den: 1 }),
                color: Some(crate::ffi::ColorInfo::default()),
                has_audio: false,
                sample_rate_hz: 0,
                channels: 0,
                proxy_path: None,
            },
            MediaAsset {
                id: 3,
                name: "B001_B_Roll_Motion.mov".to_owned(),
                duration_frames: 120,
                resolution: "1920x1080".to_owned(),
                codec: "H.265 10-bit".to_owned(),
                fps: 24,
                path: None,
                width: 1920,
                height: 1080,
                fps_rational: Some(crate::ffi::RationalFps { num: 24, den: 1 }),
                color: Some(crate::ffi::ColorInfo::default()),
                has_audio: false,
                sample_rate_hz: 0,
                channels: 0,
                proxy_path: None,
            },
            MediaAsset {
                id: 4,
                name: "MX_Score_Stem_Stereo.wav".to_owned(),
                duration_frames: 360,
                resolution: "48kHz / 24-bit".to_owned(),
                codec: "PCM".to_owned(),
                fps: 24,
                path: None,
                width: 0,
                height: 0,
                fps_rational: Some(crate::ffi::RationalFps { num: 24, den: 1 }),
                color: Some(crate::ffi::ColorInfo::default()),
                has_audio: true,
                sample_rate_hz: 48_000,
                channels: 2,
                proxy_path: None,
            },
        ],
        timeline: Timeline {
            name: "Timeline 1".to_owned(),
            fps: 24,
            playhead_frame: 72,
            mark_in: None,
            mark_out: None,
            tracks: vec![
                Track {
                    id: 1,
                    name: "V1".to_owned(),
                    kind: TrackKind::Video,
                    muted: false,
                    locked: false,
                    clips: vec![
                        Clip {
                            id: 101,
                            asset_id: Some(1),
                            name: "A001_Establishing".to_owned(),
                            track_id: 1,
                            start_frame: 0,
                            duration_frames: 168,
                            source_in_frame: 0,
                            color_hex: "#2f6f9e".to_owned(),
                            grade: ColorGrade::default(),
                        },
                        Clip {
                            id: 102,
                            asset_id: Some(2),
                            name: "A002_CloseUp".to_owned(),
                            track_id: 1,
                            start_frame: 168,
                            duration_frames: 144,
                            source_in_frame: 0,
                            color_hex: "#3d5a80".to_owned(),
                            grade: ColorGrade::default(),
                        },
                    ],
                },
                Track {
                    id: 2,
                    name: "V2".to_owned(),
                    kind: TrackKind::Video,
                    muted: false,
                    locked: false,
                    clips: vec![Clip {
                        id: 201,
                        asset_id: Some(3),
                        name: "B001_B_Roll".to_owned(),
                        track_id: 2,
                        start_frame: 96,
                        duration_frames: 120,
                        source_in_frame: 0,
                        color_hex: "#5c4d7d".to_owned(),
                        grade: ColorGrade::default(),
                    }],
                },
                Track {
                    id: 3,
                    name: "A1".to_owned(),
                    kind: TrackKind::Audio,
                    muted: false,
                    locked: false,
                    clips: vec![Clip {
                        id: 301,
                        asset_id: Some(4),
                        name: "MX_Score_Stem".to_owned(),
                        track_id: 3,
                        start_frame: 0,
                        duration_frames: 312,
                        source_in_frame: 0,
                        color_hex: "#2d6a4f".to_owned(),
                        grade: ColorGrade::default(),
                    }],
                },
            ],
            markers: vec![Marker {
                id: 1,
                frame: 120,
                label: "Beat Hit".to_owned(),
                color_hex: "#f59e0b".to_owned(),
            }],
        },
    }
}

const AUDIO_EXTENSIONS: [&str; 8] = ["wav", "mp3", "aac", "flac", "m4a", "aif", "aiff", "ogg"];

fn media_extension_supported(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    ImageFormat::from_extension(&ext).is_some()
        || AUDIO_EXTENSIONS.contains(&ext.as_str())
        || matches!(
            ext.as_str(),
            "mov" | "mp4" | "m4v" | "mkv" | "mxf" | "avi" | "webm" | "ts" | "mts" | "m2ts" | "r3d" | "braw"
        )
}

/// Probes one media file into a pool asset. Real `ffprobe` metadata is preferred; without
/// `ffprobe` the in-crate image/WAV readers are used, and other media are registered as online
/// placeholders whose frames fall back to the deterministic synthetic renderer.
fn probe_media_asset(path: &Path, id: u64) -> Result<MediaAsset, String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| "path has no file name".to_owned())?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !path.is_file() {
        return Err("file does not exist".to_owned());
    }
    if let Ok(probe) = FfmpegSubprocessAdapter::probe(path) {
        let stream = &probe.stream;
        let fps = (stream.fps.as_f64().round() as u32).clamp(1, 240);
        let width = stream.width.min(16_384);
        let height = stream.height.min(16_384);
        let codec = if probe.has_video {
            match &probe.video_profile {
                Some(profile) if !profile.is_empty() => {
                    format!("{} ({profile})", probe.video_codec)
                }
                _ => probe.video_codec.clone(),
            }
        } else if let Some(audio_codec) = &probe.audio_codec {
            audio_codec.clone()
        } else {
            "unknown".to_owned()
        };
        let resolution = if width > 0 && height > 0 {
            format!("{width}x{height}")
        } else if stream.sample_rate_hz > 0 {
            format!("{} Hz / {} ch", stream.sample_rate_hz, stream.channels)
        } else {
            probe.format_name.clone()
        };
        return Ok(MediaAsset {
            id,
            name,
            duration_frames: stream.duration_frames.max(1),
            resolution,
            codec,
            fps,
            path: Some(path.to_path_buf()),
            width,
            height,
            fps_rational: Some(stream.fps),
            color: Some(ColorInfo {
                primaries: stream.primaries,
                transfer: stream.transfer,
                matrix: stream.matrix,
                range: stream.range,
            }),
            has_audio: probe.has_audio,
            sample_rate_hz: if probe.has_audio { stream.sample_rate_hz } else { 0 },
            channels: if probe.has_audio { stream.channels } else { 0 },
            proxy_path: None,
        });
    }
    if let Some(format) = ImageFormat::from_extension(&ext) {
        if format == ImageFormat::Raw {
            return Err("Camera RAW needs a native demosaic library and is not supported yet".to_owned());
        }
        let (w, h) = image::image_dimensions(path).map_err(|e| e.to_string())?;
        return Ok(MediaAsset {
            id,
            name,
            duration_frames: 120,
            resolution: format!("{w}x{h}"),
            codec: format!("{} still", format.label()),
            fps: 24,
            path: Some(path.to_path_buf()),
            width: w,
            height: h,
            fps_rational: Some(RationalFps { num: 24, den: 1 }),
            color: Some(ColorInfo::default()),
            has_audio: false,
            sample_rate_hz: 0,
            channels: 0,
            proxy_path: None,
        });
    }
    if ext == "wav" {
        let wav = crate::audio::load_wav_file(path).map_err(|e| e.to_string())?;
        let frames = (wav.duration_seconds() * 24.0).ceil().max(1.0) as i64;
        let rate = wav.sample_rate.max(1);
        let channels = wav.channels.max(1);
        return Ok(MediaAsset {
            id,
            name,
            duration_frames: frames,
            resolution: format!("{rate} Hz / {channels} ch"),
            codec: "PCM (WAV)".to_owned(),
            fps: 24,
            path: Some(path.to_path_buf()),
            width: 0,
            height: 0,
            fps_rational: Some(RationalFps { num: 24, den: 1 }),
            color: None,
            has_audio: true,
            sample_rate_hz: rate,
            channels,
            proxy_path: None,
        });
    }
    if AUDIO_EXTENSIONS.contains(&ext.as_str()) {
        return Ok(MediaAsset {
            id,
            name,
            duration_frames: 240,
            resolution: "48 kHz / 2 ch (not probed)".to_owned(),
            codec: format!("{} audio (ffprobe unavailable)", ext.to_ascii_uppercase()),
            fps: 24,
            path: Some(path.to_path_buf()),
            width: 0,
            height: 0,
            fps_rational: Some(RationalFps { num: 24, den: 1 }),
            color: None,
            has_audio: true,
            sample_rate_hz: 48_000,
            channels: 2,
            proxy_path: None,
        });
    }
    // Video/container without ffprobe: keep it online with a placeholder profile.
    Ok(MediaAsset {
        id,
        name,
        duration_frames: 240,
        resolution: "1920x1080 (not probed)".to_owned(),
        codec: format!("{} video (ffprobe unavailable)", ext.to_ascii_uppercase()),
        fps: 24,
        path: Some(path.to_path_buf()),
        width: 1920,
        height: 1080,
        fps_rational: Some(RationalFps { num: 24, den: 1 }),
        color: None,
        has_audio: false,
        sample_rate_hz: 0,
        channels: 0,
        proxy_path: None,
    })
}
