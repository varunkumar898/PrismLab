use crate::CoreError;
use crate::assets::AssetLibrary;
use crate::color::{ColorError, ColorPipeline, Lut3d, RgbaImage, WorkingSpace};
use crate::commands::UndoStack;
use crate::export::{ExportJob, RenderQueue, RenderSource};
use crate::ffi::{ColorInfo, FfmpegSubprocessAdapter, RationalFps};
use crate::images::ImageFormat;
use crate::model::{
    Clip, ClipTransform, ColorGrade, DEFAULT_TIMELINE_START_HOUR, KEYFRAME_PARAMS, Marker,
    MediaAsset, Page, Project, Timecode, Timeline, Tool, Track, TrackKind, Transition, ViewerFocus,
    next_available_id, transform_param, validate_project,
};
use crate::plugins::{PluginRegistry, PluginRequest, PluginResponse};
use crate::shortcuts::Action;
use rayon::{ThreadPool, ThreadPoolBuilder};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, RwLock};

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
    #[serde(default)]
    pub timeline_timecode: String,
    #[serde(default)]
    pub drop_frame_timecode: String,
    pub undo_depth: usize,
    pub redo_depth: usize,
    pub last_status: String,
    pub waveform_samples: Vec<f32>,
    #[serde(default)]
    pub meter_levels: (f32, f32),
    #[serde(default)]
    pub loudness: crate::audio::LoudnessReading,
    #[serde(default)]
    pub dirty: bool,
}

type MediaPoolKey = Vec<(u64, Option<PathBuf>)>;

#[derive(Debug)]
struct PreviewSourceCache {
    key: MediaPoolKey,
    source: crate::export::FfmpegRenderSource,
}

#[derive(Debug, Clone)]
struct PreviewCache {
    revision: u64,
    frame: i64,
    width: u32,
    height: u32,
    image: RgbaImage,
}

/// Streaming progress message emitted by the background media import worker (Task 0.2).
#[derive(Debug)]
struct ImportProgress {
    done: usize,
    total: usize,
    asset: Option<MediaAsset>,
    error: Option<(PathBuf, String)>,
}

type ThumbKey = (u64, i64, u32, u32);

#[derive(Debug)]
struct ThumbRequest {
    pool_key: MediaPoolKey,
    project: Arc<Project>,
    key: ThumbKey,
}

#[derive(Debug)]
struct ThumbResult {
    pool_key: MediaPoolKey,
    key: ThumbKey,
    image: Option<RgbaImage>,
}

/// Core pure-Rust NLE state machine with a bounded `rayon` work-stealing pool.
#[derive(Debug)]
pub struct EditorEngine {
    project: Project,
    cached_project: RwLock<(u64, u64, Arc<Project>)>,
    revision: u64,
    content_revision: u64,
    dirty: bool,
    current_project_path: Option<PathBuf>,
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
    /// Open media decoders, keyed by the media pool they were built from.
    preview_source: Option<PreviewSourceCache>,
    playback_session: Option<crate::playback::PlaybackSession>,
    playback_clip_origin: Option<(i64, i64)>, // (clip_start_frame, clip_source_in_frame)
    playback_dropped_frames: u64,
    playback_accum_secs: f64,
    audio_cache: std::collections::HashMap<u64, crate::audio::PcmBuffer>,
    waveform_peak_cache: RwLock<HashMap<(u64, usize), Vec<f32>>>,
    device_audio: Option<crate::audio::DevicePlaybackHandle>,
    audio_clock: Option<Arc<crate::playback::AudioClock>>,
    monitor_volume: f32,
    dim_audio: bool,
    loop_enabled: bool,
    linked_selection: bool,
    snapping: bool,
    clipboard_clip: Option<Clip>,
    meter_levels: (f32, f32),
    loudness_meter: crate::audio::LoudnessMeter,
    import_rx: Option<Receiver<ImportProgress>>,
    import_append_to_timeline: bool,
    import_names: Vec<String>,
    import_errors: Vec<(PathBuf, String)>,
    thumb_req_tx: Option<SyncSender<ThumbRequest>>,
    thumb_res_rx: Option<Receiver<ThumbResult>>,
    thumb_pool_key: MediaPoolKey,
    thumb_inflight: HashSet<ThumbKey>,
    thumb_cache: HashMap<ThumbKey, Option<RgbaImage>>,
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
        let cached_project = RwLock::new((1, 1, Arc::new(project.clone())));
        let mut engine = Self {
            project,
            cached_project,
            revision: 1,
            content_revision: 1,
            dirty: false,
            current_project_path: None,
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
            preview_source: None,
            playback_session: None,
            playback_clip_origin: None,
            playback_dropped_frames: 0,
            playback_accum_secs: 0.0,
            audio_cache: std::collections::HashMap::new(),
            waveform_peak_cache: RwLock::new(HashMap::new()),
            device_audio: None,
            audio_clock: None,
            monitor_volume: 1.0_f32,
            dim_audio: false,
            loop_enabled: false,
            linked_selection: true,
            snapping: true,
            clipboard_clip: None,
            meter_levels: (0.0, 0.0),
            loudness_meter: crate::audio::LoudnessMeter::new(),
            import_rx: None,
            import_append_to_timeline: false,
            import_names: Vec::new(),
            import_errors: Vec::new(),
            thumb_req_tx: None,
            thumb_res_rx: None,
            thumb_pool_key: Vec::new(),
            thumb_inflight: HashSet::new(),
            thumb_cache: HashMap::new(),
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
            schema_version: crate::model::PROJECT_SCHEMA_VERSION,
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
                        solo: false,
                        locked: false,
                        clips: Vec::new(),
                    },
                    Track {
                        id: 2,
                        name: "Video 2".to_owned(),
                        kind: TrackKind::Video,
                        muted: false,
                        solo: false,
                        locked: false,
                        clips: Vec::new(),
                    },
                    Track {
                        id: 3,
                        name: "Video 3".to_owned(),
                        kind: TrackKind::Video,
                        muted: false,
                        solo: false,
                        locked: false,
                        clips: Vec::new(),
                    },
                    Track {
                        id: 4,
                        name: "Audio 1".to_owned(),
                        kind: TrackKind::Audio,
                        muted: false,
                        solo: false,
                        locked: false,
                        clips: Vec::new(),
                    },
                    Track {
                        id: 5,
                        name: "Audio 2".to_owned(),
                        kind: TrackKind::Audio,
                        muted: false,
                        solo: false,
                        locked: false,
                        clips: Vec::new(),
                    },
                ],
                markers: Vec::new(),
                transitions: Vec::new(),
            },
            lut_path: None,
            selected_lut: None,
            extra_timelines: Vec::new(),
            active_timeline_idx: 0,
            active_version_id: "main".to_owned(),
            active_version_label: "Main".to_owned(),
            owner_label: None,
            host_id: "Host".to_owned(),
        };
        let cached_project = RwLock::new((1, 1, Arc::new(project.clone())));
        let next_id = next_available_id(&project);
        Ok(Self {
            project,
            cached_project,
            revision: 1,
            content_revision: 1,
            dirty: false,
            current_project_path: None,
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
            preview_source: None,
            playback_session: None,
            playback_clip_origin: None,
            playback_dropped_frames: 0,
            playback_accum_secs: 0.0,
            audio_cache: std::collections::HashMap::new(),
            waveform_peak_cache: RwLock::new(HashMap::new()),
            device_audio: None,
            audio_clock: None,
            monitor_volume: 1.0_f32,
            dim_audio: false,
            loop_enabled: false,
            linked_selection: true,
            snapping: true,
            clipboard_clip: None,
            meter_levels: (0.0, 0.0),
            loudness_meter: crate::audio::LoudnessMeter::new(),
            import_rx: None,
            import_append_to_timeline: false,
            import_names: Vec::new(),
            import_errors: Vec::new(),
            thumb_req_tx: None,
            thumb_res_rx: None,
            thumb_pool_key: Vec::new(),
            thumb_inflight: HashSet::new(),
            thumb_cache: HashMap::new(),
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
        let image = self.render_preview_media(w, h);
        self.preview_cache = Some(PreviewCache {
            revision: self.revision,
            frame,
            width: w,
            height: h,
            image: image.clone(),
        });
        image
    }

    /// Renders the current frame from the real media files. Anything that cannot be decoded
    /// (offline file, no ffmpeg) falls back inside the renderer.
    fn render_preview_media(&mut self, width: u32, height: u32) -> RgbaImage {
        let key: MediaPoolKey = self
            .project
            .media_pool
            .iter()
            .map(|a| (a.id, a.path.clone()))
            .collect();
        if self.preview_source.as_ref().is_none_or(|c| c.key != key) {
            let source = crate::export::FfmpegRenderSource::from_project(&self.project);
            self.preview_source = Some(PreviewSourceCache { key, source });
        }
        match &mut self.preview_source {
            Some(cache) => crate::export::render_timeline_frame(
                &mut cache.source,
                &self.project,
                self.project.timeline.playhead_frame,
                width,
                height,
                &self.color_pipeline,
            ),
            None => self.render_preview_uncached(width, height),
        }
    }

    /// Returns the native dimensions of the active video/image clip at the playhead (falling back
    /// to the first video asset in the pool or `640x360` when empty), clamped proportionally to
    /// `(max_w, max_h)` so portrait and non-16:9 clips are never stretched.
    #[must_use]
    pub fn preview_dimensions(&self, max_w: u32, max_h: u32) -> (u32, u32) {
        let playhead = self.project.timeline.playhead_frame;
        let active_asset_id = self
            .project
            .timeline
            .tracks
            .iter()
            .rev()
            .filter(|t| t.kind == TrackKind::Video && !t.muted)
            .find_map(|t| {
                t.clips.iter().find_map(|c| {
                    if playhead >= c.start_frame && playhead < c.end_frame() {
                        c.asset_id
                    } else {
                        None
                    }
                })
            })
            .or_else(|| {
                self.selected_clip_id.and_then(|cid| {
                    self.project
                        .timeline
                        .tracks
                        .iter()
                        .flat_map(|t| &t.clips)
                        .find(|c| c.id == cid)
                        .and_then(|c| c.asset_id)
                })
            });
        let asset = active_asset_id
            .and_then(|aid| self.project.media_pool.iter().find(|a| a.id == aid))
            .filter(|a| a.width > 0 && a.height > 0)
            .or_else(|| {
                self.project
                    .media_pool
                    .iter()
                    .find(|a| a.width > 0 && a.height > 0)
            });
        let Some(asset) = asset else {
            return (640.min(max_w.max(16)), 360.min(max_h.max(16)));
        };
        let (mut w, mut h) = (asset.width, asset.height);
        let max_w = max_w.max(16);
        let max_h = max_h.max(16);
        if w > max_w || h > max_h {
            let scale = (f64::from(max_w) / f64::from(w)).min(f64::from(max_h) / f64::from(h));
            w = ((f64::from(w) * scale).round() as u32).clamp(16, max_w);
            h = ((f64::from(h) * scale).round() as u32).clamp(16, max_h);
        }
        (w, h)
    }

    /// Decodes a thumbnail frame for `asset_id` using the cached real media decoders.
    #[must_use]
    pub fn clip_thumbnail(
        &mut self,
        asset_id: u64,
        source_frame: i64,
        width: u32,
        height: u32,
    ) -> Option<RgbaImage> {
        let key: MediaPoolKey = self
            .project
            .media_pool
            .iter()
            .map(|a| (a.id, a.path.clone()))
            .collect();
        if self.preview_source.as_ref().is_none_or(|c| c.key != key) {
            let source = crate::export::FfmpegRenderSource::from_project(&self.project);
            self.preview_source = Some(PreviewSourceCache { key, source });
        }
        let cache = self.preview_source.as_mut()?;
        cache
            .source
            .frame_at(asset_id, source_frame, width.max(16), height.max(9))
    }

    /// Returns a cached thumbnail immediately, or queues a background decode on
    /// `"prismlab-thumbs"` without blocking the UI thread (Task 0.2).
    pub fn request_thumbnail(
        &mut self,
        asset_id: u64,
        source_frame: i64,
        width: u32,
        height: u32,
    ) -> Option<&RgbaImage> {
        let w = width.clamp(16, 1920);
        let h = height.clamp(9, 1080);
        let pool_key: MediaPoolKey = self
            .project
            .media_pool
            .iter()
            .map(|a| (a.id, a.path.clone()))
            .collect();
        if self.thumb_pool_key != pool_key {
            self.thumb_pool_key = pool_key.clone();
            self.thumb_cache.clear();
            self.thumb_inflight.clear();
        }
        let key: ThumbKey = (asset_id, source_frame, w, h);
        if self.thumb_cache.contains_key(&key) {
            return self.thumb_cache.get(&key).and_then(Option::as_ref);
        }
        if self.thumb_inflight.contains(&key) {
            return None;
        }
        self.ensure_thumb_worker();
        if let Some(tx) = &self.thumb_req_tx
            && tx
                .try_send(ThumbRequest {
                    pool_key,
                    project: self.project_snapshot_arc(),
                    key,
                })
                .is_ok()
        {
            self.thumb_inflight.insert(key);
        }
        None
    }

    /// Drains completed background thumbnails into the bounded cache; returns how many arrived.
    pub fn poll_thumbnails(&mut self) -> usize {
        let Some(rx) = &self.thumb_res_rx else {
            return 0;
        };
        let mut received = 0_usize;
        while let Ok(res) = rx.try_recv() {
            if res.pool_key != self.thumb_pool_key {
                continue;
            }
            self.thumb_inflight.remove(&res.key);
            if self.thumb_cache.len() >= 128 {
                self.thumb_cache.clear();
            }
            self.thumb_cache.insert(res.key, res.image);
            received += 1;
        }
        received
    }

    /// Returns `true` while background thumbnail requests are still decoding.
    #[must_use]
    pub fn has_pending_thumbnails(&self) -> bool {
        !self.thumb_inflight.is_empty()
    }

    fn ensure_thumb_worker(&mut self) {
        if self.thumb_req_tx.is_some() {
            return;
        }
        let (req_tx, req_rx) = sync_channel::<ThumbRequest>(32);
        let (res_tx, res_rx) = sync_channel::<ThumbResult>(32);
        let spawned = std::thread::Builder::new()
            .name("prismlab-thumbs".to_owned())
            .spawn(move || {
                let mut cached_source: Option<(MediaPoolKey, crate::export::FfmpegRenderSource)> =
                    None;
                while let Ok(req) = req_rx.recv() {
                    if cached_source
                        .as_ref()
                        .is_none_or(|(k, _)| *k != req.pool_key)
                    {
                        let src = crate::export::FfmpegRenderSource::from_project(&req.project);
                        cached_source = Some((req.pool_key.clone(), src));
                    }
                    let image = cached_source.as_mut().and_then(|(_, src)| {
                        src.frame_at(req.key.0, req.key.1, req.key.2, req.key.3)
                    });
                    if res_tx
                        .send(ThumbResult {
                            pool_key: req.pool_key,
                            key: req.key,
                            image,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            });
        if spawned.is_ok() {
            self.thumb_req_tx = Some(req_tx);
            self.thumb_res_rx = Some(res_rx);
        }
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
        self.project.lut_path = Some(path.to_string_lossy().into_owned());
        self.preview_cache = None;
        self.mark_mutated();
        self.last_status = format!("Loaded LUT {label} ({size}^3)");
        Ok(label)
    }

    pub fn clear_lut(&mut self) {
        if self.color_pipeline.lut.is_some() || self.lut_name.is_some() {
            self.color_pipeline.lut = None;
            self.lut_name = None;
            self.project.lut_path = None;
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
    /// and falling back to in-crate image/WAV readers. Returns the imported asset names; failures
    /// (including missing `ffprobe`) are reported in `last_status` without creating placeholders.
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

    /// Starts importing `paths` on a background thread with streaming progress (Task 0.2).
    /// When `append_to_timeline` is true, imported assets are placed on Video 1 / Audio 1.
    pub fn start_import_paths(&mut self, paths: Vec<PathBuf>, append_to_timeline: bool) -> bool {
        if paths.is_empty() || self.import_rx.is_some() {
            return false;
        }
        let total = paths.len();
        let base_id = self.next_id;
        self.next_id = self.next_id.saturating_add(total as u64);
        let (tx, rx) = sync_channel(64);
        self.import_rx = Some(rx);
        self.import_append_to_timeline = append_to_timeline;
        self.import_names.clear();
        self.import_errors.clear();
        self.last_status = format!("Importing 0/{total} file(s)...");
        std::thread::Builder::new()
            .name("prismlab-import".to_owned())
            .spawn(move || {
                for (idx, path) in paths.into_iter().enumerate() {
                    let id = base_id.saturating_add(idx as u64);
                    let msg = match probe_media_asset(&path, id) {
                        Ok(asset) => ImportProgress {
                            done: idx + 1,
                            total,
                            asset: Some(asset),
                            error: None,
                        },
                        Err(err) => ImportProgress {
                            done: idx + 1,
                            total,
                            asset: None,
                            error: Some((path, err)),
                        },
                    };
                    if tx.send(msg).is_err() {
                        break;
                    }
                }
            })
            .is_ok()
    }

    /// Starts importing every supported media file directly inside `dir` on a background thread.
    /// Accepts single pasted file paths (including Windows "Copy as path" quotes).
    pub fn start_import_folder(&mut self, dir: &Path, append_to_timeline: bool) -> bool {
        let cleaned = clean_input_path(dir);
        if cleaned.is_file() {
            return self.start_import_paths(vec![cleaned], append_to_timeline);
        }
        match collect_folder_media_paths(&cleaned) {
            Ok(paths) if paths.is_empty() => {
                self.last_status =
                    format!("No supported media files found in {}", cleaned.display());
                false
            }
            Ok(paths) => self.start_import_paths(paths, append_to_timeline),
            Err(err) => {
                self.last_status = err;
                false
            }
        }
    }

    /// Returns true while a background import job is running.
    #[must_use]
    pub const fn is_importing(&self) -> bool {
        self.import_rx.is_some()
    }

    /// Polls the active background import job; streams assets and progress as files finish.
    /// Returns `true` when the job finishes (or the worker disconnects).
    pub fn poll_import(&mut self) -> bool {
        let Some(rx) = &self.import_rx else {
            return false;
        };
        let mut finished = false;
        let mut disconnected = false;
        let append = self.import_append_to_timeline;
        let mut added_any = false;
        let mut to_append: Vec<(u64, u64)> = Vec::new();

        loop {
            match rx.try_recv() {
                Ok(msg) => {
                    if let Some(asset) = msg.asset {
                        let asset_id = asset.id;
                        let audio_only = asset.has_audio && asset.width == 0;
                        self.import_names.push(asset.name.clone());
                        self.project.media_pool.push(asset);
                        added_any = true;
                        if append {
                            let track_id = if audio_only { 2 } else { 1 };
                            to_append.push((asset_id, track_id));
                        }
                    }
                    if let Some(err) = msg.error {
                        self.import_errors.push(err);
                    }
                    if msg.done >= msg.total {
                        finished = true;
                        break;
                    }
                    self.last_status = format!(
                        "Importing {}/{} file(s) ({} ok, {} failed)...",
                        msg.done,
                        msg.total,
                        self.import_names.len(),
                        self.import_errors.len()
                    );
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }

        for (asset_id, track_id) in to_append {
            let _ = self.append_media_asset(asset_id, track_id, None);
        }

        if added_any {
            self.waveform_samples = self.compute_waveform_summary(64);
            self.mark_mutated();
        }
        if finished {
            self.import_rx = None;
            self.import_append_to_timeline = false;
            let names = std::mem::take(&mut self.import_names);
            let errors = std::mem::take(&mut self.import_errors);
            if !names.is_empty() {
                self.last_status = format_import_status(&names, &errors);
            } else if let Some((path, err)) = errors.first() {
                self.last_status = format!(
                    "Import failed ({} error(s)) — {}: {err}",
                    errors.len(),
                    path.display()
                );
            }
        } else if disconnected {
            self.import_rx = None;
            self.import_append_to_timeline = false;
            self.import_names.clear();
            self.import_errors.clear();
            self.last_status = "Import worker stopped unexpectedly".to_owned();
        }
        finished || disconnected
    }

    /// Imports every supported media file directly inside `dir` (non-recursive, no silent 64-file cap).
    pub fn import_media_folder(&mut self, dir: &Path) -> Vec<String> {
        let dir = clean_input_path(dir);
        if dir.is_file() {
            return self.import_media_paths(&[dir]);
        }
        let paths = match collect_folder_media_paths(&dir) {
            Ok(p) => p,
            Err(err) => {
                self.last_status = err;
                return Vec::new();
            }
        };
        self.import_media_paths(&paths)
    }

    fn project_snapshot_arc(&self) -> Arc<Project> {
        let mut guard = self
            .cached_project
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.0 != self.revision {
            if guard.1 == self.content_revision
                && let Some(proj) = Arc::get_mut(&mut guard.2)
            {
                proj.timeline.playhead_frame = self.project.timeline.playhead_frame;
                guard.0 = self.revision;
            } else {
                guard.0 = self.revision;
                guard.1 = self.content_revision;
                guard.2 = Arc::new(self.project.clone());
            }
        }
        Arc::clone(&guard.2)
    }

    fn mark_mutated(&mut self) {
        self.revision = self.revision.saturating_add(1);
        self.content_revision = self.content_revision.saturating_add(1);
        self.dirty = true;
    }

    fn mark_view_changed(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    #[must_use]
    pub const fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Computes high-resolution per-clip PCM peak bars aligned to `source_in_frame..+duration_frames`.
    #[must_use]
    pub fn clip_waveform(
        &self,
        asset_id: u64,
        source_in_frame: i64,
        duration_frames: i64,
        bins: usize,
    ) -> Vec<f32> {
        if bins == 0 {
            return Vec::new();
        }
        let Some(pcm) = self.audio_cache.get(&asset_id) else {
            return Vec::new();
        };
        if pcm.samples.is_empty() {
            return Vec::new();
        }
        let fps = f64::from(self.project.timeline.fps.max(1));
        let sr = f64::from(pcm.sample_rate.max(1));
        let ch = usize::from(pcm.channels.max(1));
        let total_frames = pcm.samples.len() / ch;
        let start_s = ((source_in_frame.max(0) as f64 / fps) * sr).round() as usize;
        let len_s = ((duration_frames.max(1) as f64 / fps) * sr).round() as usize;
        let s0 = start_s.min(total_frames);
        let s1 = start_s.saturating_add(len_s).min(total_frames);
        if s1 <= s0 {
            return vec![0.0; bins];
        }
        let slice_start = s0.saturating_mul(ch);
        let slice_end = s1.saturating_mul(ch).min(pcm.samples.len());
        let sub = crate::audio::PcmBuffer {
            sample_rate: pcm.sample_rate,
            channels: pcm.channels,
            samples: pcm.samples[slice_start..slice_end].to_vec(),
        };
        crate::audio::pcm_peaks_f32(&sub, bins)
    }

    /// Computes real PCM waveform peak summaries from decoded audio clips (Task 2.5).
    /// Returns silence (`0.0`) when no audio clips are decoded — never fake sine waves.
    #[must_use]
    pub fn compute_waveform_summary(&self, bins: usize) -> Vec<f32> {
        if bins == 0 {
            return Vec::new();
        }
        let Some(pcm) = self.active_audio_pcm() else {
            return vec![0.0; bins];
        };
        if pcm.is_empty() {
            return vec![0.0; bins];
        }
        let peaks = self.pool.install(|| crate::audio::pcm_peaks_f32(pcm, bins));
        if peaks.len() == bins {
            peaks
        } else {
            vec![0.0; bins]
        }
    }

    fn active_audio_pcm(&self) -> Option<&crate::audio::PcmBuffer> {
        let any_solo = self
            .project
            .timeline
            .tracks
            .iter()
            .any(|t| t.kind == TrackKind::Audio && t.solo);
        for track in &self.project.timeline.tracks {
            if track.kind == TrackKind::Audio && !track.muted && (!any_solo || track.solo) {
                for clip in &track.clips {
                    if let Some(aid) = clip.asset_id
                        && let Some(pcm) = self.audio_cache.get(&aid)
                    {
                        return Some(pcm);
                    }
                }
            }
        }
        // Fallback: first audio-bearing asset cached in the pool (for Media page waveform view).
        self.project
            .media_pool
            .iter()
            .find_map(|a| self.audio_cache.get(&a.id))
    }

    fn ensure_asset_audio_cached(&mut self, asset_id: u64) {
        if self.audio_cache.contains_key(&asset_id) {
            return;
        }
        let Some(asset) = self.project.media_pool.iter().find(|a| a.id == asset_id) else {
            return;
        };
        if !asset.has_audio {
            return;
        }
        let Some(path) = asset.path.clone() else {
            return;
        };
        if !path.is_file() {
            return;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if ext == "wav" {
            if let Ok(pcm) = crate::audio::load_wav_file(&path) {
                self.audio_cache.insert(asset_id, pcm);
                self.invalidate_waveform_peak_cache_for_asset(asset_id);
            }
        } else {
            #[cfg(windows)]
            if let Ok(mut dec) = crate::native::win_media::WmfDecoder::open(&path)
                && let Ok(samples) = dec.decode_all_audio()
                && !samples.samples.is_empty()
            {
                self.audio_cache.insert(
                    asset_id,
                    crate::audio::PcmBuffer {
                        sample_rate: samples.sample_rate_hz.max(1),
                        channels: samples.channels.max(1),
                        samples: samples.samples,
                    },
                );
                self.invalidate_waveform_peak_cache_for_asset(asset_id);
            }
            // Cross-platform fallback: decode through the ffmpeg subprocess adapter when the
            // native Media Foundation path is unavailable (non-Windows) or produced nothing.
            if !self.audio_cache.contains_key(&asset_id)
                && let Ok(mut dec) = FfmpegSubprocessAdapter::open(&path)
                && let Ok(samples) = dec.decode_all_audio()
                && !samples.samples.is_empty()
            {
                self.audio_cache.insert(
                    asset_id,
                    crate::audio::PcmBuffer {
                        sample_rate: samples.sample_rate_hz.max(1),
                        channels: samples.channels.max(1),
                        samples: samples.samples,
                    },
                );
                self.invalidate_waveform_peak_cache_for_asset(asset_id);
            }
        }
    }

    fn invalidate_waveform_peak_cache_for_asset(&self, asset_id: u64) {
        if let Ok(mut cache) = self.waveform_peak_cache.write() {
            cache.retain(|(aid, _), _| *aid != asset_id);
        }
    }

    fn compute_meter_levels_at(&self, frame: i64) -> (f32, f32) {
        let Some(pcm) = self.active_audio_pcm() else {
            return (0.0, 0.0);
        };
        let fps = f64::from(self.project.timeline.fps.max(1));
        let start_frame = ((frame.max(0) as f64 / fps) * f64::from(pcm.sample_rate)) as usize;
        let window_frames = (pcm.sample_rate as usize / 20).max(64); // 50 ms window
        let ch = usize::from(pcm.channels.max(1));
        let total_frames = pcm.frames();
        if start_frame >= total_frames {
            return (0.0, 0.0);
        }
        let end_frame = (start_frame + window_frames).min(total_frames);
        let mut peak_l = 0.0_f32;
        let mut peak_r = 0.0_f32;
        for f in start_frame..end_frame {
            let base = f * ch;
            let l = pcm.samples.get(base).copied().unwrap_or(0.0).abs();
            let r = if ch > 1 {
                pcm.samples.get(base + 1).copied().unwrap_or(l).abs()
            } else {
                l
            };
            if l > peak_l {
                peak_l = l;
            }
            if r > peak_r {
                peak_r = r;
            }
        }
        (peak_l.clamp(0.0, 1.0), peak_r.clamp(0.0, 1.0))
    }

    #[must_use]
    pub fn snapshot(&self) -> EditorSnapshot {
        let tc = Timecode {
            fps: self.project.timeline.fps,
        };
        let is_2997 = self
            .project
            .media_pool
            .iter()
            .filter_map(|a| a.fps_rational)
            .any(|r| r.num == 30_000 && r.den == 1_001)
            || tc.fps == 29;
        let playhead = self.project.timeline.playhead_frame;
        EditorSnapshot {
            revision: self.revision,
            project: self.project_snapshot_arc(),
            active_page: self.active_page,
            active_tool: self.active_tool,
            viewer_focus: self.viewer_focus,
            selected_clip_id: self.selected_clip_id,
            playing: self.playing,
            shuttle_speed: self.shuttle_speed,
            zoom_to_fit: self.zoom_to_fit,
            timecode: tc.format_frames(playhead),
            total_timecode: tc.format_frames(self.project.timeline.total_duration_frames()),
            timeline_timecode: tc.format_timeline_frames(playhead, DEFAULT_TIMELINE_START_HOUR),
            drop_frame_timecode: if is_2997 {
                Timecode::format_drop_frame_2997(playhead, DEFAULT_TIMELINE_START_HOUR)
            } else {
                tc.format_timeline_frames(playhead, DEFAULT_TIMELINE_START_HOUR)
            },
            undo_depth: self.history.undo_len(),
            redo_depth: self.history.redo_len(),
            last_status: self.last_status.clone(),
            waveform_samples: self.waveform_samples.clone(),
            meter_levels: self.meter_levels,
            loudness: self.loudness_meter.reading(),
            dirty: self.dirty,
        }
    }

    pub fn set_playhead(&mut self, frame: i64) {
        let max_frame = self.project.timeline.total_duration_frames().max(0);
        let clamped = frame.clamp(0, max_frame);
        if clamped != self.project.timeline.playhead_frame {
            self.project.timeline.playhead_frame = clamped;
            if let (Some(session), Some((clip_start, src_in))) =
                (&self.playback_session, self.playback_clip_origin)
            {
                let src_frame = (clamped - clip_start + src_in).max(0);
                let end = self.project.timeline.total_duration_frames().max(src_frame);
                let _ = session.seek(src_frame, end);
            }
            self.mark_view_changed();
        }
    }

    /// Scrubs the playhead to `frame` with bidirectional velocity `rate` (`[-8.0, +8.0]`),
    /// reading a Hann-windowed PCM grain from `audio_cache`, feeding `loudness_meter`,
    /// and updating live stereo `meter_levels` even when paused.
    pub fn scrub_playhead(&mut self, frame: i64, velocity_rate: f32) -> (f32, f32) {
        let prev = self.project.timeline.playhead_frame;
        self.set_playhead(frame);
        let tl_frame = self.project.timeline.playhead_frame;
        if tl_frame == prev && velocity_rate.abs() <= 1e-3 {
            return self.meter_levels;
        }
        let rate = if velocity_rate.abs() > 1e-3 {
            velocity_rate
        } else {
            (tl_frame - prev) as f32
        };
        let fps = f64::from(self.project.timeline.fps.max(1));
        let mut peak_l = 0.0_f32;
        let mut peak_r = 0.0_f32;

        let any_solo = self
            .project
            .timeline
            .tracks
            .iter()
            .any(|t| t.kind == TrackKind::Audio && t.solo);
        for track in &self.project.timeline.tracks {
            if track.kind != TrackKind::Audio || track.muted || (any_solo && !track.solo) {
                continue;
            }
            for clip in &track.clips {
                if tl_frame < clip.start_frame || tl_frame >= clip.end_frame() {
                    continue;
                }
                let Some(aid) = clip.asset_id else {
                    continue;
                };
                let Some(buf) = self.audio_cache.get(&aid) else {
                    continue;
                };
                let local_secs =
                    (tl_frame - clip.start_frame + clip.source_in_frame).max(0) as f64 / fps;
                let center = (local_secs * f64::from(buf.sample_rate)) as usize;
                let grain_frames = ((buf.sample_rate as usize) / 40).max(64);
                let (grain, (gl, gr)) =
                    crate::audio::read_scrub_grain(buf, center, rate, grain_frames);
                self.loudness_meter.push_interleaved(&grain, 2);
                peak_l = peak_l.max(gl);
                peak_r = peak_r.max(gr);
            }
        }
        self.meter_levels = (peak_l.clamp(0.0, 1.0), peak_r.clamp(0.0, 1.0));
        self.meter_levels
    }

    /// Resets the integrated BS.1770-1 loudness meter accumulators and true peak hold.
    pub fn reset_loudness_meter(&mut self) {
        self.loudness_meter.reset();
    }

    /// Pauses or resumes BS.1770-1 loudness accumulation.
    pub fn set_loudness_paused(&mut self, paused: bool) {
        self.loudness_meter.set_paused(paused);
    }

    /// Returns `(hits, misses)` from the active decoded-frame LRU cache, if initialized.
    #[must_use]
    pub fn preview_cache_stats(&self) -> (u64, u64) {
        self.preview_source
            .as_ref()
            .map_or((0, 0), |c| c.source.cache_stats())
    }

    /// Returns true when a background `PlaybackSession` is actively decoding the timeline clip.
    #[must_use]
    pub const fn is_using_playback_session(&self) -> bool {
        self.playback_session.is_some()
    }

    /// Returns dropped frames reported by the current or most recent `PlaybackSession`.
    #[must_use]
    pub const fn playback_dropped_frames(&self) -> u64 {
        self.playback_dropped_frames
    }

    /// Enables or disables loop playback between In/Out marks (or start/end of timeline).
    pub fn set_loop(&mut self, enabled: bool) {
        self.loop_enabled = enabled;
        self.last_status = if enabled {
            "Loop playback ON".to_owned()
        } else {
            "Loop playback OFF".to_owned()
        };
    }

    #[must_use]
    pub const fn is_looping(&self) -> bool {
        self.loop_enabled
    }

    /// Returns true when a real hardware audio output worker is driving the master clock.
    #[must_use]
    pub const fn is_audio_output_active(&self) -> bool {
        self.device_audio.is_some()
    }

    fn stop_playback_session(&mut self) {
        if let Some(mut audio) = self.device_audio.take() {
            audio.stop();
        }
        self.audio_clock = None;
        if let Some(session) = self.playback_session.take() {
            self.playback_dropped_frames = session.stats().dropped_frames;
            session.stop();
        }
        self.playback_clip_origin = None;
        self.playback_accum_secs = 0.0;
        self.meter_levels = (0.0, 0.0);
    }

    fn start_playback_session(&mut self) {
        self.stop_playback_session();
        let playhead = self.project.timeline.playhead_frame;
        let active = self
            .project
            .timeline
            .tracks
            .iter()
            .rev()
            .filter(|t| t.kind == TrackKind::Video && !t.muted)
            .find_map(|t| {
                t.clips
                    .iter()
                    .find(|c| playhead >= c.start_frame && playhead < c.end_frame())
            })
            .cloned();
        let Some(clip) = active else {
            return;
        };
        let Some(asset_id) = clip.asset_id else {
            return;
        };
        let Some(asset) = self
            .project
            .media_pool
            .iter()
            .find(|a| a.id == asset_id)
            .cloned()
        else {
            return;
        };
        // Still images stay on the fast still-image cache path without spawning a decode worker.
        if asset.codec.ends_with(" still") {
            return;
        }
        let Some(path) = asset.path.clone() else {
            return;
        };
        if !path.is_file() {
            return;
        }
        let fps = asset.fps_rational.unwrap_or(RationalFps {
            num: self.project.timeline.fps.max(1),
            den: 1,
        });
        let start_src = (playhead - clip.start_frame + clip.source_in_frame).max(0);
        let end_src = (clip.source_in_frame + clip.duration_frames)
            .min(asset.duration_frames.max(start_src + 1))
            .max(start_src);
        let session = crate::playback::PlaybackSession::start(
            asset_id,
            start_src,
            end_src,
            fps,
            move || -> Box<dyn crate::ffi::MediaDecoder> {
                #[cfg(windows)]
                if let Ok(dec) = crate::native::win_media::WmfDecoder::open(&path) {
                    return Box::new(dec);
                }
                if let Ok(dec) = FfmpegSubprocessAdapter::open(&path) {
                    return Box::new(dec);
                }
                Box::new(FfmpegSubprocessAdapter::new(
                    path,
                    crate::ffi::MediaStreamInfo {
                        width: asset.width,
                        height: asset.height,
                        fps,
                        duration_frames: asset.duration_frames,
                        sample_rate_hz: asset.sample_rate_hz,
                        channels: asset.channels,
                        primaries: crate::ffi::ColorPrimaries::Bt709,
                        transfer: crate::ffi::TransferCharacteristics::Bt709,
                        matrix: crate::ffi::MatrixCoefficients::Bt709,
                        range: crate::ffi::ColorRange::Limited,
                    },
                ))
            },
            crate::playback::PlaybackConfig::default(),
        );
        self.playback_clip_origin = Some((clip.start_frame, clip.source_in_frame));
        self.playback_session = Some(session);
        self.playback_dropped_frames = 0;

        // Task 2.4 / Step 2: mix the ENTIRE timeline across all unmuted/soloed audio tracks
        // (with volume, pan, 6-band EQ, monitor level & DIM) so playback matches export.
        let mut needed_assets: Vec<u64> = Vec::new();
        for track in &self.project.timeline.tracks {
            if track.kind == TrackKind::Audio {
                for c in &track.clips {
                    if let Some(aid) = c.asset_id
                        && !needed_assets.contains(&aid)
                    {
                        needed_assets.push(aid);
                    }
                }
            }
        }
        if !needed_assets.contains(&asset_id) {
            needed_assets.push(asset_id);
        }
        // Only mix assets already decoded in memory so pressing Play never blocks the UI thread.
        // Uncached assets are warmed asynchronously and join playback on the next start/seek.
        let has_cached_audio = self
            .project
            .timeline
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .flat_map(|t| t.clips.iter())
            .filter_map(|c| c.asset_id)
            .any(|aid| self.audio_cache.contains_key(&aid));
        if !has_cached_audio {
            return;
        }
        let mut mix = crate::audio::mix_timeline_audio(&self.project, &self.audio_cache, 48_000, 2);
        crate::audio::apply_monitor_gain(&mut mix, self.monitor_volume, self.dim_audio);
        if !mix.is_empty() {
            let fps_f = fps.as_f64().max(1.0);
            let start_sample =
                ((playhead.max(0) as f64 / fps_f) * f64::from(mix.sample_rate)) as usize;
            let clock = Arc::new(crate::playback::AudioClock::new(
                mix.sample_rate,
                mix.channels,
            ));
            if let Ok(handle) =
                crate::audio::spawn_device_playback(mix, Arc::clone(&clock), start_sample)
            {
                self.audio_clock = Some(clock);
                self.device_audio = Some(handle);
            }
        }
    }

    pub fn set_monitor_volume(&mut self, volume: f32) {
        self.monitor_volume = volume.clamp(0.0, 1.0);
    }

    #[must_use]
    pub const fn monitor_volume(&self) -> f32 {
        self.monitor_volume
    }

    pub fn set_dim_audio(&mut self, dim: bool) {
        self.dim_audio = dim;
    }

    #[must_use]
    pub const fn dim_audio(&self) -> bool {
        self.dim_audio
    }

    /// Returns normalized per-asset waveform peaks at the requested bin count,
    /// caching results by `(asset_id, bins)` until the asset's audio cache updates.
    #[must_use]
    pub fn waveform_peaks_for_asset(&self, asset_id: u64, bins: usize) -> Vec<f32> {
        let Some(pcm) = self.audio_cache.get(&asset_id) else {
            return Vec::new();
        };
        let key = (asset_id, bins.max(1));
        if let Ok(cache) = self.waveform_peak_cache.read()
            && let Some(cached) = cache.get(&key)
        {
            return cached.clone();
        }
        let peaks = crate::audio::pcm_peaks_f32(pcm, key.1);
        if let Ok(mut cache) = self.waveform_peak_cache.write() {
            if cache.len() >= 256 {
                cache.clear();
            }
            cache.insert(key, peaks.clone());
        }
        peaks
    }

    /// Drains finished frames from `PlaybackSession` (when active) or advances wall-clock
    /// playback paced by `project.timeline.fps` (Task 2.3).
    pub fn poll_playback(&mut self, elapsed: std::time::Duration) -> bool {
        if !self.playing && self.shuttle_speed == 0 {
            self.stop_playback_session();
            return false;
        }
        let fps = f64::from(self.project.timeline.fps.max(1));
        if let (Some(session), Some((clip_start, src_in))) =
            (&self.playback_session, self.playback_clip_origin)
        {
            let mut latest = None;
            while let Some(frame) = session.try_next_frame() {
                latest = Some(frame);
            }
            let stats = session.stats();
            self.playback_dropped_frames = stats.dropped_frames;
            if let Some(df) = latest {
                // Audio master clock drives playhead position when real audio output has advanced.
                let tl_frame = if let Some(clock) = &self.audio_clock
                    && clock.is_active()
                    && clock.position_seconds() > 0.0
                {
                    let audio_secs = clock.position_seconds();
                    let audio_frame = (audio_secs * fps).round() as i64;
                    audio_frame.clamp(0, self.project.timeline.total_duration_frames().max(0))
                } else {
                    (clip_start + (df.pts_frame - src_in))
                        .clamp(0, self.project.timeline.total_duration_frames().max(0))
                };
                self.project.timeline.playhead_frame = tl_frame;
                self.meter_levels = self.compute_meter_levels_at(tl_frame);
                if let Ok(img) = RgbaImage::from_rgba(df.width, df.height, df.rgba) {
                    self.mark_view_changed();
                    self.preview_cache = Some(PreviewCache {
                        revision: self.revision,
                        frame: tl_frame,
                        width: img.width,
                        height: img.height,
                        image: img,
                    });
                } else {
                    self.mark_view_changed();
                }
                if self.playback_dropped_frames > 0 {
                    self.last_status = format!(
                        "Playing (1x) — {} dropped frame(s)",
                        self.playback_dropped_frames
                    );
                }
                self.playback_accum_secs = 0.0;
                return true;
            }
            // Fall through to loop or end-of-timeline stop.
            let loop_end = self
                .project
                .timeline
                .mark_out
                .unwrap_or_else(|| self.project.timeline.total_duration_frames());
            if self.project.timeline.playhead_frame >= loop_end {
                if self.loop_enabled && loop_end > 0 {
                    let loop_start = self.project.timeline.mark_in.unwrap_or(0);
                    self.set_playhead(loop_start);
                    self.start_playback_session();
                    return true;
                }
                self.playing = false;
                self.shuttle_speed = 0;
                self.stop_playback_session();
                self.last_status = "Reached end of timeline".to_owned();
                return true;
            }
            // While the background decoder warms up or seeks to the first keyframe,
            // fall through to smooth wall-clock advancement so pressing Play responds
            // instantaneously instead of stalling for 2-3 seconds.
        }
        self.playback_accum_secs += elapsed.as_secs_f64().min(0.25);
        let frame_dur = 1.0 / fps;
        if self.playback_accum_secs >= frame_dur {
            let steps = (self.playback_accum_secs / frame_dur).floor() as i64;
            self.playback_accum_secs -= (steps as f64) * frame_dur;
            self.tick(steps.max(1));
            self.meter_levels = self.compute_meter_levels_at(self.project.timeline.playhead_frame);
            return true;
        }
        false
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
            // Still images can be extended or shortened to any timeline duration (Task 1.5).
            .filter(|a| !a.codec.ends_with(" still"))
            .map(|a| (a.id, a.duration_frames))
            .collect();

        let prev = self.project.timeline.clone();
        let mut changed = false;
        let linked_enabled = self.linked_selection;
        let mut linked_target: Option<(u64, i64, i64, i64)> = None;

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
                            clip.keyframes = clip
                                .keyframes
                                .drain(..)
                                .filter_map(|(p, f, v)| {
                                    f.checked_sub(applied)
                                        .filter(|nf| *nf >= 0)
                                        .map(|nf| (p, nf, v))
                                })
                                .collect();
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
                            clip.keyframes.retain(|(_, f, _)| *f < new_dur);
                            changed = true;
                        }
                    }
                    _ => {}
                }
                if changed && linked_enabled {
                    if let Some(lid) = clip.linked_clip_id {
                        linked_target = Some((
                            lid,
                            clip.start_frame,
                            clip.duration_frames,
                            clip.source_in_frame,
                        ));
                    }
                }
                break;
            }
        }

        // Linked audio/video edits stay frame-synchronised with the trimmed clip.
        if let Some((lid, start, dur, src_in)) = linked_target {
            for track in &mut self.project.timeline.tracks {
                if track.locked {
                    continue;
                }
                if let Some(linked) = track.clips.iter_mut().find(|c| c.id == lid) {
                    let start_shift = start - linked.start_frame;
                    if start_shift != 0 {
                        linked.keyframes = linked
                            .keyframes
                            .drain(..)
                            .filter_map(|(p, f, v)| {
                                f.checked_sub(start_shift)
                                    .filter(|nf| *nf >= 0)
                                    .map(|nf| (p, nf, v))
                            })
                            .collect();
                    }
                    linked.keyframes.retain(|(_, f, _)| *f < dur);
                    linked.start_frame = start;
                    linked.duration_frames = dur;
                    linked.source_in_frame = src_in;
                    break;
                }
            }
        }

        if changed {
            self.history.push(prev);
            self.waveform_samples = self.compute_waveform_summary(64);
            self.mark_mutated();
            self.last_status = format!("Trimmed clip #{clip_id} {edge} edge by {delta:+}f");
        } else {
            self.last_status =
                format!("Trim ignored on clip #{clip_id} (locked, source bound, or invalid edge)");
        }
        changed
    }

    /// Moves a clip to a new start frame and optionally onto a different unlocked track.
    /// Rejects invalid or locked `target_track_id` explicitly (returns `false`, no silent fallback).
    pub fn move_clip(
        &mut self,
        clip_id: u64,
        new_start_frame: i64,
        target_track_id: Option<u64>,
    ) -> bool {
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
                        self.last_status =
                            format!("Destination track #{tid} does not exist or is locked");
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

    /// Moves a clip horizontally and vertically to `target_track_id` of the same [`TrackKind`].
    /// Rejects missing clips/tracks, locked source or target tracks, or mismatched track kinds
    /// atomically without mutating the timeline.
    pub fn move_clip_to_track(
        &mut self,
        clip_id: u64,
        target_track_id: u64,
        new_start_frame: i64,
    ) -> bool {
        let Some((dest_idx, dest_kind, dest_locked)) = self
            .project
            .timeline
            .tracks
            .iter()
            .enumerate()
            .find(|(_, t)| t.id == target_track_id)
            .map(|(i, t)| (i, t.kind, t.locked))
        else {
            self.last_status = format!("Destination track #{target_track_id} does not exist");
            return false;
        };
        if dest_locked {
            self.last_status = format!("Destination track #{target_track_id} is locked");
            return false;
        }

        let Some((src_idx, clip_pos, src_kind, src_locked)) = self
            .project
            .timeline
            .tracks
            .iter()
            .enumerate()
            .find_map(|(ti, t)| {
                t.clips
                    .iter()
                    .position(|c| c.id == clip_id)
                    .map(|pos| (ti, pos, t.kind, t.locked))
            })
        else {
            self.last_status = format!("Clip #{clip_id} not found");
            return false;
        };
        if src_locked {
            self.last_status = format!("Source track for clip #{clip_id} is locked");
            return false;
        }
        if src_kind != dest_kind {
            self.last_status = format!(
                "Cannot move clip #{clip_id} between mismatched track kinds ({src_kind:?} -> {dest_kind:?})"
            );
            return false;
        }

        let prev = self.project.timeline.clone();
        let mut clip = self.project.timeline.tracks[src_idx].clips.remove(clip_pos);
        let clamped_start = new_start_frame.max(0);
        clip.start_frame = clamped_start;
        clip.track_id = target_track_id;
        let dest_track = &mut self.project.timeline.tracks[dest_idx];
        dest_track.clips.push(clip);
        dest_track.clips.sort_by_key(|c| c.start_frame);

        self.history.push(prev);
        self.mark_mutated();
        self.last_status =
            format!("Moved clip #{clip_id} to track #{target_track_id} at frame {clamped_start}");
        true
    }

    /// Atomically creates a new unlocked track matching the clip's [`TrackKind`]
    /// (placed at `src_idx` when `above` is true, or `src_idx + 1` when false)
    /// and moves `clip_id` onto it in a single undo step.
    /// Returns the new track ID, or `None` if the clip is missing or its track is locked.
    pub fn move_clip_to_new_track(
        &mut self,
        clip_id: u64,
        new_start_frame: i64,
        above: bool,
    ) -> Option<u64> {
        let Some((src_idx, clip_pos, src_kind, src_locked)) = self
            .project
            .timeline
            .tracks
            .iter()
            .enumerate()
            .find_map(|(ti, t)| {
                t.clips
                    .iter()
                    .position(|c| c.id == clip_id)
                    .map(|pos| (ti, pos, t.kind, t.locked))
            })
        else {
            self.last_status = format!("Clip #{clip_id} not found");
            return None;
        };
        if src_locked {
            self.last_status = format!("Source track for clip #{clip_id} is locked");
            return None;
        }

        let prev = self.project.timeline.clone();
        let ordinal = self
            .project
            .timeline
            .tracks
            .iter()
            .filter(|t| t.kind == src_kind)
            .count()
            .saturating_add(1);
        let track_name = match src_kind {
            TrackKind::Video => format!("Video {ordinal}"),
            TrackKind::Audio => format!("Audio {ordinal}"),
        };
        let new_track_id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);

        let mut clip = self.project.timeline.tracks[src_idx].clips.remove(clip_pos);
        let clamped_start = new_start_frame.max(0);
        clip.start_frame = clamped_start;
        clip.track_id = new_track_id;

        let new_track = Track {
            id: new_track_id,
            name: track_name.clone(),
            kind: src_kind,
            muted: false,
            solo: false,
            locked: false,
            clips: vec![clip],
        };
        let insert_idx = if above {
            src_idx
        } else {
            (src_idx + 1).min(self.project.timeline.tracks.len())
        };
        self.project.timeline.tracks.insert(insert_idx, new_track);

        self.history.push(prev);
        self.mark_mutated();
        self.last_status = format!(
            "Created '{track_name}' (#{new_track_id}) and moved clip #{clip_id} to frame {clamped_start}"
        );
        Some(new_track_id)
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

    /// Toggles audio track solo state (undoable). Video tracks cannot be soloed.
    /// When any audio track is soloed, only soloed (and unmuted) audio tracks are monitored/mixed.
    pub fn toggle_track_solo(&mut self, track_id: u64) -> bool {
        let prev = self.project.timeline.clone();
        for track in &mut self.project.timeline.tracks {
            if track.id == track_id {
                if track.kind != TrackKind::Audio {
                    return false;
                }
                track.solo = !track.solo;
                let msg = format!(
                    "Track {} {}",
                    track.name,
                    if track.solo { "soloed" } else { "unsoloed" }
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
    pub fn append_media_asset(
        &mut self,
        asset_id: u64,
        track_id: u64,
        start_frame: Option<i64>,
    ) -> Option<u64> {
        let asset = self
            .project
            .media_pool
            .iter()
            .find(|a| a.id == asset_id)?
            .clone();
        let prev = self.project.timeline.clone();
        let new_id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);

        let track = self
            .project
            .timeline
            .tracks
            .iter_mut()
            .find(|t| t.id == track_id && !t.locked)?;

        let place_at = start_frame
            .unwrap_or_else(|| track.clips.iter().map(Clip::end_frame).max().unwrap_or(0));
        let color = match track.kind {
            TrackKind::Video => "#3e4c5c",
            TrackKind::Audio => "#2e7d5b",
        };
        let placed_kind = track.kind;
        let placed_start = place_at.max(0);
        let companion_audio_id = if placed_kind == TrackKind::Video && asset.has_audio {
            let has_audio_track = self
                .project
                .timeline
                .tracks
                .iter()
                .any(|t| t.kind == TrackKind::Audio && !t.locked);
            if has_audio_track {
                let aid = self.next_id;
                self.next_id = self.next_id.saturating_add(1);
                Some(aid)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(track) = self
            .project
            .timeline
            .tracks
            .iter_mut()
            .find(|t| t.id == track_id && !t.locked)
        {
            track.clips.push(Clip {
                id: new_id,
                asset_id: Some(asset.id),
                linked_clip_id: companion_audio_id,
                title_text: None,
                name: asset.name.clone(),
                track_id: track.id,
                start_frame: placed_start,
                duration_frames: asset.duration_frames.max(1),
                source_in_frame: 0,
                color_hex: color.to_owned(),
                grade: ColorGrade::default(),
                transform: ClipTransform::default(),
                keyframes: Vec::new(),
                selected_lut: None,
                transition_spec: None,
                node_graph: None,
            });
            track.clips.sort_by_key(|c| c.start_frame);
        }

        // Cross-link companion audio clip on the first unlocked Audio track (Task 3.2).
        if let Some(audio_clip_id) = companion_audio_id
            && let Some(audio_track) = self
                .project
                .timeline
                .tracks
                .iter_mut()
                .find(|t| t.kind == TrackKind::Audio && !t.locked)
        {
            audio_track.clips.push(Clip {
                id: audio_clip_id,
                asset_id: Some(asset.id),
                linked_clip_id: Some(new_id),
                title_text: None,
                name: asset.name.clone(),
                track_id: audio_track.id,
                start_frame: placed_start,
                duration_frames: asset.duration_frames.max(1),
                source_in_frame: 0,
                color_hex: "#2e7d5b".to_owned(),
                grade: ColorGrade::default(),
                transform: ClipTransform::default(),
                keyframes: Vec::new(),
                selected_lut: None,
                transition_spec: None,
                node_graph: None,
            });
            audio_track.clips.sort_by_key(|c| c.start_frame);
        }

        if asset.has_audio {
            self.ensure_asset_audio_cached(asset.id);
        }

        self.history.push(prev);
        self.selected_clip_id = Some(new_id);
        self.waveform_samples = self.compute_waveform_summary(64);
        self.mark_mutated();
        self.last_status = format!(
            "Added {} (#{new_id}) at frame {}",
            asset.name,
            place_at.max(0)
        );
        Some(new_id)
    }

    /// Updates transform/opacity/speed/volume on the selected clip (Task 3.5, undoable).
    pub fn update_selected_transform(&mut self, transform: ClipTransform) {
        let Some(target_id) = self.selected_clip_id else {
            return;
        };
        let prev = self.project.timeline.clone();
        let mut updated = false;
        for track in &mut self.project.timeline.tracks {
            if track.locked {
                continue;
            }
            if let Some(clip) = track.clips.iter_mut().find(|c| c.id == target_id) {
                clip.transform = transform;
                updated = true;
                break;
            }
        }
        if updated {
            self.history.push(prev);
            self.mark_mutated();
            self.last_status = format!("Updated transform on clip #{target_id}");
        }
    }

    /// Updates the selected clip's static transform and, for every parameter that already has
    /// keyframes, upserts a keyframe at the playhead's clip-local frame so inspector edits are
    /// reflected in the animated result. Undoable.
    pub fn update_selected_transform_at_playhead(&mut self, transform: ClipTransform) -> bool {
        let Some(target_id) = self.selected_clip_id else {
            return false;
        };
        let playhead = self.project.timeline.playhead_frame;
        let prev = self.project.timeline.clone();
        let mut updated = false;
        for track in &mut self.project.timeline.tracks {
            if track.locked {
                continue;
            }
            if let Some(clip) = track.clips.iter_mut().find(|c| c.id == target_id) {
                clip.transform = transform.clone();
                let last = clip.duration_frames.saturating_sub(1).max(0);
                let local = (playhead - clip.start_frame).clamp(0, last);
                for (key, _) in KEYFRAME_PARAMS {
                    if clip.has_keyframes(key)
                        && let Some(value) = transform_param(&transform, key)
                    {
                        if let Some(entry) = clip
                            .keyframes
                            .iter_mut()
                            .find(|(p, f, _)| p == key && *f == local)
                        {
                            entry.2 = value;
                        } else {
                            clip.keyframes.push((key.to_owned(), local, value));
                        }
                    }
                }
                clip.keyframes
                    .sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
                updated = true;
                break;
            }
        }
        if updated {
            self.history.push(prev);
            self.mark_mutated();
            self.last_status = format!("Updated transform on clip #{target_id}");
        }
        updated
    }

    /// Sets the selected clip's LUT identifier (undoable).
    pub fn set_selected_clip_lut(&mut self, lut: Option<String>) -> bool {
        let Some(target_id) = self.selected_clip_id else {
            return false;
        };
        let prev = self.project.timeline.clone();
        let mut updated = false;
        for track in &mut self.project.timeline.tracks {
            if track.locked {
                continue;
            }
            if let Some(clip) = track.clips.iter_mut().find(|c| c.id == target_id) {
                clip.selected_lut = lut.clone();
                updated = true;
                break;
            }
        }
        if updated {
            self.history.push(prev);
            self.mark_mutated();
            self.last_status = format!("Updated LUT on clip #{target_id}");
        }
        updated
    }

    /// Sets the project-level selected LUT identifier (undoable via timeline snapshot).
    pub fn set_project_lut(&mut self, lut: Option<String>) {
        if self.project.selected_lut == lut {
            return;
        }
        self.project.selected_lut = lut;
        self.mark_mutated();
        self.last_status = "Updated project LUT".to_owned();
    }

    /// Sets the selected clip's transition specification (undoable).
    pub fn set_selected_clip_transition(
        &mut self,
        spec: Option<crate::model::ClipTransitionSpec>,
    ) -> bool {
        let Some(target_id) = self.selected_clip_id else {
            return false;
        };
        let prev = self.project.timeline.clone();
        let mut updated = false;
        for track in &mut self.project.timeline.tracks {
            if track.locked {
                continue;
            }
            if let Some(clip) = track.clips.iter_mut().find(|c| c.id == target_id) {
                clip.transition_spec = spec;
                updated = true;
                break;
            }
        }
        if updated {
            self.history.push(prev);
            self.mark_mutated();
            self.last_status = format!("Updated transition on clip #{target_id}");
        }
        updated
    }

    /// Stores a per-clip Compose node graph on the selected clip (undoable).
    pub fn set_selected_clip_node_graph(
        &mut self,
        graph: Option<crate::model::ClipNodeGraph>,
    ) -> bool {
        let Some(target_id) = self.selected_clip_id else {
            return false;
        };
        let prev = self.project.timeline.clone();
        let mut updated = false;
        for track in &mut self.project.timeline.tracks {
            if track.locked {
                continue;
            }
            if let Some(clip) = track.clips.iter_mut().find(|c| c.id == target_id) {
                clip.node_graph = graph;
                updated = true;
                break;
            }
        }
        if updated {
            self.history.push(prev);
            self.mark_mutated();
            self.last_status = format!("Updated node graph on clip #{target_id}");
        }
        updated
    }

    /// Adds or updates a keyframe for `param` at `frame` (clip-local frames) on `clip_id`.
    /// The mutation is undoable and sorted by parameter then frame.
    pub fn set_clip_keyframe(&mut self, clip_id: u64, param: &str, frame: i64, value: f32) -> bool {
        let value = if value.is_finite() { value } else { 0.0 };
        let prev = self.project.timeline.clone();
        let mut updated = false;
        for track in &mut self.project.timeline.tracks {
            if track.locked {
                continue;
            }
            if let Some(clip) = track.clips.iter_mut().find(|c| c.id == clip_id) {
                if frame < 0 || frame >= clip.duration_frames {
                    self.last_status = format!(
                        "Keyframe frame {frame} outside clip #{clip_id} (0..{})",
                        clip.duration_frames.max(1)
                    );
                    return false;
                }
                if let Some(entry) = clip
                    .keyframes
                    .iter_mut()
                    .find(|(p, f, _)| p == param && *f == frame)
                {
                    entry.2 = value;
                } else {
                    clip.keyframes.push((param.to_owned(), frame, value));
                }
                clip.keyframes
                    .sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
                updated = true;
                break;
            }
        }
        if updated {
            self.history.push(prev);
            self.mark_mutated();
            self.last_status =
                format!("Keyframe '{param}' at {frame}f = {value:.2} on clip #{clip_id}");
        } else {
            self.last_status =
                format!("Keyframe '{param}' not set: clip #{clip_id} not found or locked");
        }
        updated
    }

    /// Removes the keyframe at `frame` (clip-local) for `param` on `clip_id` (undoable).
    pub fn remove_clip_keyframe(&mut self, clip_id: u64, param: &str, frame: i64) -> bool {
        let prev = self.project.timeline.clone();
        let mut removed = false;
        for track in &mut self.project.timeline.tracks {
            if track.locked {
                continue;
            }
            if let Some(clip) = track.clips.iter_mut().find(|c| c.id == clip_id) {
                let before = clip.keyframes.len();
                clip.keyframes
                    .retain(|(p, f, _)| !(p == param && *f == frame));
                removed = clip.keyframes.len() != before;
                break;
            }
        }
        if removed {
            self.history.push(prev);
            self.mark_mutated();
            self.last_status = format!("Removed keyframe '{param}' at {frame}f on clip #{clip_id}");
        }
        removed
    }

    /// Adds or updates a keyframe for `param` at the playhead on the selected clip.
    /// Returns `false` when no clip is selected, its track is locked, or the playhead is
    /// outside the clip; the local frame is clamped to the clip range otherwise.
    pub fn set_selected_keyframe(&mut self, param: &str, value: f32) -> bool {
        let Some((clip_id, local)) = self.selected_keyframe_target() else {
            self.last_status =
                "Select a clip and place the playhead inside it to add a keyframe".to_owned();
            return false;
        };
        self.set_clip_keyframe(clip_id, param, local, value)
    }

    /// Toggles a keyframe for `param` at the playhead on the selected clip: removes an
    /// existing keyframe at that frame, otherwise adds one with `value`.
    /// Returns the new state (`true` = keyframe present after the call).
    pub fn toggle_selected_keyframe(&mut self, param: &str, value: f32) -> bool {
        let Some((clip_id, local)) = self.selected_keyframe_target() else {
            self.last_status =
                "Select a clip and place the playhead inside it to add a keyframe".to_owned();
            return false;
        };
        let exists = self
            .project
            .timeline
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .find(|c| c.id == clip_id)
            .is_some_and(|c| c.keyframe_at(param, local).is_some());
        if exists {
            self.remove_clip_keyframe(clip_id, param, local);
            false
        } else {
            self.set_clip_keyframe(clip_id, param, local, value);
            true
        }
    }

    /// Removes every keyframe for `param` on `clip_id` (or all keyframes when `param` is
    /// `None`). Undoable.
    pub fn clear_clip_keyframes(&mut self, clip_id: u64, param: Option<&str>) -> bool {
        let prev = self.project.timeline.clone();
        let mut removed = false;
        for track in &mut self.project.timeline.tracks {
            if track.locked {
                continue;
            }
            if let Some(clip) = track.clips.iter_mut().find(|c| c.id == clip_id) {
                let before = clip.keyframes.len();
                if let Some(p) = param {
                    clip.keyframes.retain(|(key, _, _)| key != p);
                } else {
                    clip.keyframes.clear();
                }
                removed = clip.keyframes.len() != before;
                break;
            }
        }
        if removed {
            self.history.push(prev);
            self.mark_mutated();
            self.last_status = match param {
                Some(p) => format!("Cleared keyframes for '{p}' on clip #{clip_id}"),
                None => format!("Cleared all keyframes on clip #{clip_id}"),
            };
        }
        removed
    }

    /// Returns `(clip_id, local_frame)` for the selected clip at the playhead, clamping the
    /// local frame to the clip's valid range. `None` when no clip is selected or it is locked.
    #[must_use]
    pub fn selected_keyframe_target(&self) -> Option<(u64, i64)> {
        let clip_id = self.selected_clip_id?;
        let playhead = self.project.timeline.playhead_frame;
        for track in &self.project.timeline.tracks {
            if track.locked {
                continue;
            }
            if let Some(clip) = track.clips.iter().find(|c| c.id == clip_id) {
                let last = clip.duration_frames.saturating_sub(1).max(0);
                let local = (playhead - clip.start_frame).clamp(0, last);
                return Some((clip_id, local));
            }
        }
        None
    }

    pub fn set_linked_selection(&mut self, enabled: bool) {
        self.linked_selection = enabled;
        self.last_status = if enabled {
            "Linked selection ON".to_owned()
        } else {
            "Linked selection OFF".to_owned()
        };
    }

    #[must_use]
    pub const fn is_linked_selection(&self) -> bool {
        self.linked_selection
    }

    pub fn set_snapping(&mut self, enabled: bool) {
        self.snapping = enabled;
    }

    #[must_use]
    pub const fn is_snapping(&self) -> bool {
        self.snapping
    }

    /// Snaps `frame` to the nearest edit point, marker, or playhead within `threshold` frames.
    #[must_use]
    pub fn snap_frame(&self, frame: i64, threshold: i64) -> i64 {
        if !self.snapping || threshold <= 0 {
            return frame;
        }
        let mut best = frame;
        let mut best_dist = threshold + 1;
        for pt in self.project.timeline.edit_points() {
            let d = (pt - frame).abs();
            if d < best_dist {
                best_dist = d;
                best = pt;
            }
        }
        for m in &self.project.timeline.markers {
            let d = (m.frame - frame).abs();
            if d < best_dist {
                best_dist = d;
                best = m.frame;
            }
        }
        let dp = (self.project.timeline.playhead_frame - frame).abs();
        if dp < best_dist {
            best = self.project.timeline.playhead_frame;
        }
        best
    }

    /// Inserts an asset at `at_frame`, shifting downstream clips right to make room (Task 3.3).
    pub fn insert_media_asset(
        &mut self,
        asset_id: u64,
        track_id: u64,
        at_frame: i64,
    ) -> Option<u64> {
        let asset = self
            .project
            .media_pool
            .iter()
            .find(|a| a.id == asset_id)?
            .clone();
        let dur = asset.duration_frames.max(1);
        let at = at_frame.max(0);
        let prev = self.project.timeline.clone();
        let track = self
            .project
            .timeline
            .tracks
            .iter_mut()
            .find(|t| t.id == track_id && !t.locked)?;
        for clip in &mut track.clips {
            if clip.start_frame >= at {
                clip.start_frame = clip.start_frame.saturating_add(dur);
            }
        }
        let placed = self.append_media_asset(asset_id, track_id, Some(at));
        if placed.is_some() {
            // Collapse the inner undo frame so the whole insert is one undo step.
            let _ = self.history.undo(&self.project.timeline);
            self.history.push(prev);
        }
        placed
    }

    /// Overwrites overlapping clips on `track_id` at `at_frame` (Task 3.3).
    pub fn overwrite_media_asset(
        &mut self,
        asset_id: u64,
        track_id: u64,
        at_frame: i64,
    ) -> Option<u64> {
        let asset = self
            .project
            .media_pool
            .iter()
            .find(|a| a.id == asset_id)?
            .clone();
        let start = at_frame.max(0);
        let end = start.saturating_add(asset.duration_frames.max(1));
        let prev = self.project.timeline.clone();
        let track = self
            .project
            .timeline
            .tracks
            .iter_mut()
            .find(|t| t.id == track_id && !t.locked)?;
        track
            .clips
            .retain(|c| c.end_frame() <= start || c.start_frame >= end);
        let placed = self.append_media_asset(asset_id, track_id, Some(start));
        if placed.is_some() {
            let _ = self.history.undo(&self.project.timeline);
            self.history.push(prev);
        }
        placed
    }

    /// Slips `source_in_frame` by `delta` without moving the clip on the timeline (Task 3.3).
    pub fn slip_clip(&mut self, clip_id: u64, delta: i64) -> bool {
        let asset_lengths: std::collections::BTreeMap<u64, i64> = self
            .project
            .media_pool
            .iter()
            .filter(|a| !a.codec.ends_with(" still"))
            .map(|a| (a.id, a.duration_frames))
            .collect();
        let prev = self.project.timeline.clone();
        let mut changed = false;
        for track in &mut self.project.timeline.tracks {
            if track.locked {
                continue;
            }
            if let Some(clip) = track.clips.iter_mut().find(|c| c.id == clip_id) {
                let max_in = clip
                    .asset_id
                    .and_then(|aid| asset_lengths.get(&aid).copied())
                    .map_or(i64::MAX / 2, |len| (len - clip.duration_frames).max(0));
                let next_in = clip.source_in_frame.saturating_add(delta).clamp(0, max_in);
                if next_in != clip.source_in_frame {
                    clip.source_in_frame = next_in;
                    changed = true;
                }
                break;
            }
        }
        if changed {
            self.history.push(prev);
            self.mark_mutated();
        }
        changed
    }

    /// Rolls the shared cut point between two adjacent clips by `delta` frames (Task 3.3).
    pub fn roll_edit(&mut self, left_id: u64, right_id: u64, delta: i64) -> bool {
        let prev = self.project.timeline.clone();
        let mut changed = false;
        for track in &mut self.project.timeline.tracks {
            if track.locked {
                continue;
            }
            let li = track.clips.iter().position(|c| c.id == left_id);
            let ri = track.clips.iter().position(|c| c.id == right_id);
            if let (Some(l), Some(r)) = (li, ri) {
                let min_d = -(track.clips[l].duration_frames - 1);
                let max_d = track.clips[r].duration_frames - 1;
                let applied = delta.clamp(min_d, max_d);
                if applied != 0 {
                    track.clips[l].duration_frames =
                        track.clips[l].duration_frames.saturating_add(applied);
                    track.clips[r].start_frame = track.clips[r].start_frame.saturating_add(applied);
                    track.clips[r].duration_frames =
                        track.clips[r].duration_frames.saturating_sub(applied);
                    track.clips[r].source_in_frame = track.clips[r]
                        .source_in_frame
                        .saturating_add(applied)
                        .max(0);
                    changed = true;
                }
                break;
            }
        }
        if changed {
            self.history.push(prev);
            self.mark_mutated();
        }
        changed
    }

    /// Adds a new unlocked track (Task 3.4, undoable).
    /// Returns the names of all timelines in this project in order.
    #[must_use]
    pub fn timeline_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .project
            .extra_timelines
            .iter()
            .map(|t| t.name.clone())
            .collect();
        let idx = self.project.active_timeline_idx.min(names.len());
        names.insert(idx, self.project.timeline.name.clone());
        names
    }

    /// Index of the currently active timeline within [`Self::timeline_names`].
    #[must_use]
    pub const fn active_timeline_index(&self) -> usize {
        self.project.active_timeline_idx
    }

    /// Creates a fresh multi-track timeline (`V1–V3`, `A1–A2`) and switches to it.
    pub fn create_timeline(&mut self, name: Option<&str>) -> usize {
        let count = self.project.extra_timelines.len() + 1;
        let tl_name = name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(|| format!("Timeline {}", count + 1), str::to_owned);
        let new_tl = Timeline {
            name: tl_name.clone(),
            fps: self.project.timeline.fps.max(1),
            playhead_frame: 0,
            mark_in: None,
            mark_out: None,
            tracks: vec![
                Track {
                    id: self.alloc_id(),
                    name: "Video 1".to_owned(),
                    kind: TrackKind::Video,
                    muted: false,
                    solo: false,
                    locked: false,
                    clips: Vec::new(),
                },
                Track {
                    id: self.alloc_id(),
                    name: "Video 2".to_owned(),
                    kind: TrackKind::Video,
                    muted: false,
                    solo: false,
                    locked: false,
                    clips: Vec::new(),
                },
                Track {
                    id: self.alloc_id(),
                    name: "Video 3".to_owned(),
                    kind: TrackKind::Video,
                    muted: false,
                    solo: false,
                    locked: false,
                    clips: Vec::new(),
                },
                Track {
                    id: self.alloc_id(),
                    name: "Audio 1".to_owned(),
                    kind: TrackKind::Audio,
                    muted: false,
                    solo: false,
                    locked: false,
                    clips: Vec::new(),
                },
                Track {
                    id: self.alloc_id(),
                    name: "Audio 2".to_owned(),
                    kind: TrackKind::Audio,
                    muted: false,
                    solo: false,
                    locked: false,
                    clips: Vec::new(),
                },
            ],
            markers: Vec::new(),
            transitions: Vec::new(),
        };
        let old_idx = self
            .project
            .active_timeline_idx
            .min(self.project.extra_timelines.len());
        let old_tl = std::mem::replace(&mut self.project.timeline, new_tl);
        self.project.extra_timelines.insert(old_idx, old_tl);
        let new_idx = self.project.extra_timelines.len();
        self.project.active_timeline_idx = new_idx;
        self.stop_playback_session();
        self.selected_clip_id = None;
        self.history = UndoStack::default();
        self.preview_cache = None;
        self.waveform_samples = self.compute_waveform_summary(256);
        self.last_status = format!("Created and switched to '{tl_name}'");
        self.mark_mutated();
        new_idx
    }

    /// Switches the active timeline to `target_idx`.
    pub fn switch_timeline(&mut self, target_idx: usize) -> bool {
        let total = self.project.extra_timelines.len() + 1;
        if target_idx >= total {
            return false;
        }
        let cur_idx = self
            .project
            .active_timeline_idx
            .min(self.project.extra_timelines.len());
        if target_idx == cur_idx {
            return true;
        }
        let mut all = std::mem::take(&mut self.project.extra_timelines);
        let placeholder_idx = if target_idx < cur_idx {
            target_idx
        } else {
            target_idx - 1
        };
        let next_tl = all.remove(placeholder_idx);
        let next_name = next_tl.name.clone();
        let old_tl = std::mem::replace(&mut self.project.timeline, next_tl);
        all.insert(cur_idx.min(all.len()), old_tl);
        self.project.extra_timelines = all;
        self.project.active_timeline_idx = target_idx;
        self.stop_playback_session();
        self.selected_clip_id = None;
        self.history = UndoStack::default();
        self.preview_cache = None;
        self.waveform_samples = self.compute_waveform_summary(256);
        self.last_status = format!("Switched to '{next_name}'");
        self.content_revision = self.content_revision.saturating_add(1);
        self.mark_view_changed();
        true
    }

    /// Closes the active timeline if more than one timeline exists.
    pub fn close_active_timeline(&mut self) -> bool {
        if self.project.extra_timelines.is_empty() {
            self.last_status = "Cannot close the only timeline in the project".to_owned();
            return false;
        }
        let cur_idx = self
            .project
            .active_timeline_idx
            .min(self.project.extra_timelines.len());
        let closed = self.project.timeline.name.clone();
        let next_idx = cur_idx
            .saturating_sub(1)
            .min(self.project.extra_timelines.len() - 1);
        let next_tl = self.project.extra_timelines.remove(next_idx);
        self.project.timeline = next_tl;
        self.project.active_timeline_idx = next_idx;
        self.stop_playback_session();
        self.selected_clip_id = None;
        self.history = UndoStack::default();
        self.preview_cache = None;
        self.waveform_samples = self.compute_waveform_summary(64);
        self.last_status = format!("Closed '{closed}'");
        self.mark_mutated();
        true
    }

    /// Clears only the Mark In point.
    pub fn clear_mark_in(&mut self) {
        if self.project.timeline.mark_in.take().is_some() {
            self.mark_mutated();
            self.last_status = "Cleared Mark In".to_owned();
        }
    }

    /// Removes gaps between consecutive clips on unlocked tracks and returns how many clips shifted.
    pub fn delete_gaps(&mut self) -> usize {
        let prev = self.project.timeline.clone();
        let mut shifted = 0_usize;
        for track in &mut self.project.timeline.tracks {
            if track.locked || track.clips.is_empty() {
                continue;
            }
            track.clips.sort_by_key(|c| c.start_frame);
            let mut cursor = 0_i64;
            for clip in &mut track.clips {
                if clip.start_frame != cursor {
                    clip.start_frame = cursor;
                    shifted += 1;
                }
                cursor = clip.end_frame();
            }
        }
        if shifted > 0 {
            self.history.push(prev);
            self.preview_cache = None;
            self.mark_mutated();
            self.last_status = format!("Closed gaps ({shifted} clip(s) shifted)");
        } else {
            self.last_status = "No gaps to delete".to_owned();
        }
        shifted
    }

    /// Sets Mark In / Out to match the currently selected clip's range.
    pub fn mark_selected_clip(&mut self) -> bool {
        let Some(cid) = self.selected_clip_id else {
            return false;
        };
        let found = self
            .project
            .timeline
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .find(|c| c.id == cid)
            .map(|c| (c.start_frame, c.end_frame()));
        if let Some((s, e)) = found {
            self.project.timeline.mark_in = Some(s);
            self.project.timeline.mark_out = Some(e);
            self.mark_mutated();
            self.last_status = format!("Marked clip #{cid} ({s}f..{e}f)");
            return true;
        }
        false
    }

    /// Clears only the Mark Out point.
    pub fn clear_mark_out(&mut self) {
        if self.project.timeline.mark_out.take().is_some() {
            self.mark_mutated();
            self.last_status = "Cleared Mark Out".to_owned();
        }
    }

    pub fn add_track(&mut self, name: &str, kind: TrackKind) -> u64 {
        let prev = self.project.timeline.clone();
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.project.timeline.tracks.push(Track {
            id,
            name: name.to_owned(),
            kind,
            muted: false,
            solo: false,
            locked: false,
            clips: Vec::new(),
        });
        self.history.push(prev);
        self.mark_mutated();
        id
    }

    /// Removes a track by ID (Task 3.4, undoable).
    pub fn remove_track(&mut self, track_id: u64) -> bool {
        let prev = self.project.timeline.clone();
        let before = self.project.timeline.tracks.len();
        self.project.timeline.tracks.retain(|t| t.id != track_id);
        let removed = self.project.timeline.tracks.len() < before;
        if removed {
            self.history.push(prev);
            self.mark_mutated();
        }
        removed
    }

    /// Reorders a track to `new_index` (Task 3.4, undoable).
    pub fn reorder_track(&mut self, track_id: u64, new_index: usize) -> bool {
        let Some(pos) = self
            .project
            .timeline
            .tracks
            .iter()
            .position(|t| t.id == track_id)
        else {
            return false;
        };
        let target = new_index.min(self.project.timeline.tracks.len().saturating_sub(1));
        if pos == target {
            return false;
        }
        let prev = self.project.timeline.clone();
        let track = self.project.timeline.tracks.remove(pos);
        self.project.timeline.tracks.insert(target, track);
        self.history.push(prev);
        self.mark_mutated();
        true
    }

    /// Copies the currently selected clip into the internal clipboard (Task 3.4).
    pub fn copy_selected_clip(&mut self) -> bool {
        let Some(cid) = self.selected_clip_id else {
            return false;
        };
        let found = self
            .project
            .timeline
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .find(|c| c.id == cid)
            .cloned();
        if let Some(clip) = found {
            self.clipboard_clip = Some(clip);
            true
        } else {
            false
        }
    }

    /// Pastes the clipboard clip at the current playhead frame (Task 3.4, undoable).
    pub fn paste_clip_at_playhead(&mut self) -> Option<u64> {
        let mut clip = self.clipboard_clip.clone()?;
        let prev = self.project.timeline.clone();
        let new_id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        clip.id = new_id;
        clip.linked_clip_id = None;
        clip.start_frame = self.project.timeline.playhead_frame.max(0);
        let track = self
            .project
            .timeline
            .tracks
            .iter_mut()
            .find(|t| t.id == clip.track_id && !t.locked)?;
        track.clips.push(clip);
        track.clips.sort_by_key(|c| c.start_frame);
        self.history.push(prev);
        self.selected_clip_id = Some(new_id);
        self.mark_mutated();
        Some(new_id)
    }

    /// Removes a marker by ID (Task 3.4, undoable).
    pub fn delete_marker(&mut self, marker_id: u64) -> bool {
        let prev = self.project.timeline.clone();
        let before = self.project.timeline.markers.len();
        self.project.timeline.markers.retain(|m| m.id != marker_id);
        let removed = self.project.timeline.markers.len() < before;
        if removed {
            self.history.push(prev);
            self.mark_mutated();
        }
        removed
    }

    /// Adds a transition at an edit point (Task 3.6, undoable).
    pub fn add_transition(
        &mut self,
        track_id: u64,
        frame: i64,
        kind: &str,
        duration_frames: i64,
    ) -> u64 {
        let prev = self.project.timeline.clone();
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.project.timeline.transitions.push(Transition {
            id,
            track_id,
            frame: frame.max(0),
            duration_frames: duration_frames.max(1),
            kind: kind.to_owned(),
            alignment: crate::model::TransitionAlignment::Center,
            ease: crate::model::TransitionEase::Linear,
        });
        self.history.push(prev);
        self.mark_mutated();
        id
    }

    /// Adds a text/title clip onto `track_id` (Task 3.6, undoable).
    pub fn add_title_clip(
        &mut self,
        track_id: u64,
        start_frame: i64,
        duration_frames: i64,
        text: &str,
    ) -> Option<u64> {
        let prev = self.project.timeline.clone();
        let new_id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let track = self
            .project
            .timeline
            .tracks
            .iter_mut()
            .find(|t| t.id == track_id && t.kind == TrackKind::Video && !t.locked)?;
        track.clips.push(Clip {
            id: new_id,
            asset_id: None,
            linked_clip_id: None,
            title_text: Some(text.to_owned()),
            name: format!("Title: {text}"),
            track_id: track.id,
            start_frame: start_frame.max(0),
            duration_frames: duration_frames.max(1),
            source_in_frame: 0,
            color_hex: "#7c5295".to_owned(),
            grade: ColorGrade::default(),
            transform: ClipTransform::default(),
            keyframes: Vec::new(),
            selected_lut: None,
            transition_spec: None,
            node_graph: None,
        });
        track.clips.sort_by_key(|c| c.start_frame);
        self.history.push(prev);
        self.selected_clip_id = Some(new_id);
        self.mark_mutated();
        Some(new_id)
    }

    /// Convenience: imports files and appends each readable file to the first unlocked track whose
    /// kind matches (video/image to a video track, audio to an audio track), in order.
    pub fn import_and_append(&mut self, paths: &[PathBuf]) -> usize {
        let names = self.import_media_paths(paths);
        let mut appended = 0_usize;
        for name in &names {
            let Some(asset) = self
                .project
                .media_pool
                .iter()
                .find(|a| &a.name == name)
                .cloned()
            else {
                continue;
            };
            let want_audio = asset.has_audio && asset.width == 0 && asset.height == 0;
            let kind = if want_audio {
                TrackKind::Audio
            } else {
                TrackKind::Video
            };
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

    /// Returns the shared active version identity fields.
    #[must_use]
    pub fn active_version_identity(&self) -> (String, String, Option<String>, String) {
        (
            self.project.active_version_id.clone(),
            self.project.active_version_label.clone(),
            self.project.owner_label.clone(),
            self.project.host_id.clone(),
        )
    }

    /// Switches the shared project to an isolated version timeline snapshot (undoable).
    pub fn load_version_timeline(
        &mut self,
        version_id: &str,
        label: &str,
        owner: Option<&str>,
        host_id: &str,
        mut timeline: Timeline,
    ) {
        self.stop_playback_session();
        self.playing = false;
        self.shuttle_speed = 0;
        let prev = self.project.timeline.clone();
        let max_frame = timeline.total_duration_frames().max(0);
        timeline.playhead_frame = timeline.playhead_frame.clamp(0, max_frame);
        self.project.timeline = timeline;
        self.project.active_version_id = version_id.to_owned();
        self.project.active_version_label = label.to_owned();
        self.project.owner_label = owner
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
        if !host_id.trim().is_empty() {
            self.project.host_id = host_id.trim().to_owned();
        }
        self.next_id = self.next_id.max(next_available_id(&self.project));
        self.selected_clip_id = None;
        self.history.push(prev);
        self.preview_cache = None;
        self.preview_source = None;
        self.waveform_samples = self.compute_waveform_summary(256);
        self.mark_mutated();
        self.last_status = format!("Switched to version '{label}'");
    }

    /// Replaces the current version timeline after a merge while keeping undo history.
    pub fn replace_timeline_for_merge(&mut self, mut timeline: Timeline) {
        self.stop_playback_session();
        self.playing = false;
        self.shuttle_speed = 0;
        let prev = self.project.timeline.clone();
        let max_frame = timeline.total_duration_frames().max(0);
        timeline.playhead_frame = timeline.playhead_frame.clamp(0, max_frame);
        self.project.timeline = timeline;
        self.next_id = self.next_id.max(next_available_id(&self.project));
        self.selected_clip_id = None;
        self.history.push(prev);
        self.preview_cache = None;
        self.preview_source = None;
        self.waveform_samples = self.compute_waveform_summary(256);
        self.mark_mutated();
    }

    /// Updates the shared active version badge metadata without touching the timeline.
    pub fn set_active_version_metadata(
        &mut self,
        version_id: &str,
        label: &str,
        owner: Option<&str>,
        host_id: &str,
    ) {
        self.project.active_version_id = version_id.to_owned();
        self.project.active_version_label = label.to_owned();
        self.project.owner_label = owner
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
        if !host_id.trim().is_empty() {
            self.project.host_id = host_id.trim().to_owned();
        }
        self.mark_mutated();
        self.last_status = format!("Active version: {label}");
    }

    /// Exports the current project as pretty-printed JSON.
    pub fn export_project_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(&self.project)
    }

    /// Replaces the current project from a validated JSON payload and recalculates `next_id`.
    pub fn import_project_json(&mut self, json: &str) -> Result<(), CoreError> {
        let mut project: Project = serde_json::from_str(json)?;
        let _ = crate::model::migrate_project(&mut project);
        validate_project(&project)?;
        self.next_id = next_available_id(&project);
        self.project = project;
        self.revision = self.revision.saturating_add(1);
        self.content_revision = self.content_revision.saturating_add(1);
        {
            let mut guard = self
                .cached_project
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.0 = self.revision;
            guard.1 = self.content_revision;
            guard.2 = Arc::new(self.project.clone());
        }
        if let Ok(mut cache) = self.waveform_peak_cache.write() {
            cache.clear();
        }
        self.preview_cache = None;
        self.dirty = false;
        self.history = UndoStack::default();
        self.selected_clip_id = None;
        self.waveform_samples = self.compute_waveform_summary(64);
        self.last_status = format!("Loaded project '{}'", self.project.name);
        Ok(())
    }

    /// Returns the disk path of the currently opened or saved project, if any.
    #[must_use]
    pub fn current_project_path(&self) -> Option<&Path> {
        self.current_project_path.as_deref()
    }

    /// Atomically saves the project to `path` via synced temp-file write + rename.
    pub fn save_project_atomic(&mut self, path: &Path) -> Result<(), CoreError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = self.export_project_json()?;
        let tmp_path = path.with_extension("tmp");
        let write_res = (|| -> std::io::Result<()> {
            use std::io::Write;
            let mut file = fs::File::create(&tmp_path)?;
            file.write_all(json.as_bytes())?;
            file.sync_all()?;
            Ok(())
        })();
        if let Err(err) = write_res {
            let _ = fs::remove_file(&tmp_path);
            return Err(CoreError::Io(err));
        }
        if let Err(err) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(CoreError::Io(err));
        }
        self.current_project_path = Some(path.to_path_buf());
        self.dirty = false;
        self.last_status = format!("Saved '{}'", path.display());
        Ok(())
    }

    /// Loads and validates a project file from `path`.
    /// On error, the in-memory project, `current_project_path`, and the file on disk remain unchanged.
    pub fn load_project_from_file(&mut self, path: &Path) -> Result<(), CoreError> {
        let json = fs::read_to_string(path)?;
        self.import_project_json(&json)?;
        self.current_project_path = Some(path.to_path_buf());
        Ok(())
    }

    /// Returns IDs of media pool assets whose backing file path is missing on disk.
    #[must_use]
    pub fn offline_media_assets(&self) -> Vec<u64> {
        self.project
            .media_pool
            .iter()
            .filter_map(|a| match &a.path {
                Some(p) if !p.is_file() => Some(a.id),
                _ => None,
            })
            .collect()
    }

    /// Attempts to relink all offline media pool assets by filename across `search_dirs`.
    /// Returns the number of assets relinked.
    pub fn relink_offline_media(&mut self, search_dirs: &[PathBuf]) -> usize {
        let mut relinked = 0_usize;
        let mut still_offline = 0_usize;
        for asset in &mut self.project.media_pool {
            let Some(old_path) = asset.path.clone() else {
                continue;
            };
            if old_path.is_file() {
                continue;
            }
            if let Some(found) = crate::media_engine::relink_media_path(&old_path, search_dirs) {
                asset.path = Some(found);
                relinked += 1;
            } else {
                still_offline += 1;
            }
        }
        if relinked > 0 {
            self.preview_source = None;
            self.preview_cache = None;
            self.mark_mutated();
        }
        self.last_status = format!("Relinked {relinked} clip(s); {still_offline} still offline");
        relinked
    }

    /// Relinks a single media pool asset to `new_path` after verifying the file exists.
    pub fn relink_media_asset(&mut self, asset_id: u64, new_path: &Path) -> Result<(), String> {
        if !new_path.is_file() {
            return Err(format!("file does not exist: {}", new_path.display()));
        }
        let asset = self
            .project
            .media_pool
            .iter_mut()
            .find(|a| a.id == asset_id)
            .ok_or_else(|| format!("media asset #{asset_id} not found"))?;
        asset.path = Some(new_path.to_path_buf());
        let name = asset.name.clone();
        self.preview_source = None;
        self.preview_cache = None;
        self.mark_mutated();
        self.last_status = format!("Relinked '{name}' to {}", new_path.display());
        Ok(())
    }

    /// Writes an atomic autosave snapshot when there are unsaved changes.
    pub fn autosave_to(
        &mut self,
        autosave_dir: &Path,
    ) -> Result<Option<std::path::PathBuf>, CoreError> {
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
    pub fn recover_latest_autosave(
        &mut self,
        autosave_dir: &Path,
    ) -> Result<Option<std::path::PathBuf>, CoreError> {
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
                self.last_status = format!(
                    "Switched to {} page ({})",
                    page.label(),
                    page.shortcut_hint()
                );
            }
            Action::TogglePlayPause => {
                if self.playing {
                    self.playing = false;
                    self.shuttle_speed = 0;
                    self.stop_playback_session();
                    self.last_status = "Paused".to_owned();
                } else {
                    self.playing = true;
                    self.shuttle_speed = 1;
                    self.start_playback_session();
                    self.last_status = if self.playback_session.is_some() {
                        "Playing (1x — background decode)".to_owned()
                    } else {
                        "Playing (1x)".to_owned()
                    };
                }
            }
            Action::ShuttleReverse => {
                self.stop_playback_session();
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
                self.stop_playback_session();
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
                self.last_status =
                    format!("Stepped to frame {}", self.project.timeline.playhead_frame);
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
                if self.project.timeline.mark_in.is_some()
                    || self.project.timeline.mark_out.is_some()
                {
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
        // Original clip id -> id of its right-hand piece, and right piece id -> original id.
        let mut right_by_original: HashMap<u64, u64> = HashMap::new();
        let mut original_by_right: HashMap<u64, u64> = HashMap::new();

        // If a specific clip is selected and straddles the playhead on an unlocked track,
        // split ONLY that exact selected clip on its own track (never cutting the other track).
        let target_ids: Option<std::collections::HashSet<u64>> =
            self.selected_clip_id.and_then(|sel_id| {
                self.project
                    .timeline
                    .tracks
                    .iter()
                    .filter(|t| !t.locked)
                    .find_map(|t| {
                        t.clips
                            .iter()
                            .find(|c| c.id == sel_id && ph > c.start_frame && ph < c.end_frame())
                            .map(|c| c.id)
                    })
                    .map(|id| {
                        let mut set = std::collections::HashSet::new();
                        set.insert(id);
                        set
                    })
            });

        for track in &mut self.project.timeline.tracks {
            if track.locked {
                continue;
            }
            let mut updated = Vec::with_capacity(track.clips.len() + 1);
            for clip in track.clips.drain(..) {
                let targeted = target_ids.as_ref().is_none_or(|ids| ids.contains(&clip.id));
                if targeted && ph > clip.start_frame && ph < clip.end_frame() {
                    let left_dur = ph - clip.start_frame;
                    let right_dur = clip.duration_frames - left_dur;
                    let original_id = clip.id;
                    let new_id = self.next_id;
                    self.next_id += 1;
                    right_by_original.insert(original_id, new_id);
                    original_by_right.insert(new_id, original_id);

                    let mut left = clip.clone();
                    left.duration_frames = left_dur;
                    left.keyframes.retain(|(_, f, _)| *f < left_dur);

                    let mut right = clip;
                    right.id = new_id;
                    right.start_frame = ph;
                    right.duration_frames = right_dur;
                    right.source_in_frame += left_dur;
                    right.name = format!("{}_B", right.name);
                    right.keyframes = right
                        .keyframes
                        .into_iter()
                        .filter(|(_, f, _)| *f >= left_dur)
                        .map(|(p, f, v)| (p, f - left_dur, v))
                        .collect();

                    updated.push(left);
                    updated.push(right);
                    splits += 1;
                } else {
                    updated.push(clip);
                }
            }
            track.clips = updated;
        }

        // A split right-hand piece must point at the matching right-hand piece of its linked
        // clip (if that companion was split too); left-hand pieces keep pointing at the
        // companion's original (left) id.
        if splits > 0 {
            for track in &mut self.project.timeline.tracks {
                for clip in &mut track.clips {
                    if original_by_right.contains_key(&clip.id)
                        && let Some(lid) = clip.linked_clip_id
                        && let Some(&new_lid) = right_by_original.get(&lid)
                    {
                        clip.linked_clip_id = Some(new_lid);
                    }
                }
            }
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
        schema_version: crate::model::PROJECT_SCHEMA_VERSION,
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
                    solo: false,
                    locked: false,
                    clips: vec![
                        Clip {
                            id: 101,
                            asset_id: Some(1),
                            linked_clip_id: None,
                            title_text: None,
                            name: "A001_Establishing".to_owned(),
                            track_id: 1,
                            start_frame: 0,
                            duration_frames: 168,
                            source_in_frame: 0,
                            color_hex: "#2f6f9e".to_owned(),
                            grade: ColorGrade::default(),
                            transform: ClipTransform::default(),
                            keyframes: Vec::new(),
                            selected_lut: None,
                            transition_spec: None,
                            node_graph: None,
                        },
                        Clip {
                            id: 102,
                            asset_id: Some(2),
                            linked_clip_id: None,
                            title_text: None,
                            name: "A002_CloseUp".to_owned(),
                            track_id: 1,
                            start_frame: 168,
                            duration_frames: 144,
                            source_in_frame: 0,
                            color_hex: "#3d5a80".to_owned(),
                            grade: ColorGrade::default(),
                            transform: ClipTransform::default(),
                            keyframes: Vec::new(),
                            selected_lut: None,
                            transition_spec: None,
                            node_graph: None,
                        },
                    ],
                },
                Track {
                    id: 2,
                    name: "V2".to_owned(),
                    kind: TrackKind::Video,
                    muted: false,
                    solo: false,
                    locked: false,
                    clips: vec![Clip {
                        id: 201,
                        asset_id: Some(3),
                        linked_clip_id: None,
                        title_text: None,
                        name: "B001_B_Roll".to_owned(),
                        track_id: 2,
                        start_frame: 96,
                        duration_frames: 120,
                        source_in_frame: 0,
                        color_hex: "#5c4d7d".to_owned(),
                        grade: ColorGrade::default(),
                        transform: ClipTransform::default(),
                        keyframes: Vec::new(),
                        selected_lut: None,
                        transition_spec: None,
                        node_graph: None,
                    }],
                },
                Track {
                    id: 3,
                    name: "A1".to_owned(),
                    kind: TrackKind::Audio,
                    muted: false,
                    solo: false,
                    locked: false,
                    clips: vec![Clip {
                        id: 301,
                        asset_id: Some(4),
                        linked_clip_id: None,
                        title_text: None,
                        name: "MX_Score_Stem".to_owned(),
                        track_id: 3,
                        start_frame: 0,
                        duration_frames: 312,
                        source_in_frame: 0,
                        color_hex: "#2d6a4f".to_owned(),
                        grade: ColorGrade::default(),
                        transform: ClipTransform::default(),
                        keyframes: Vec::new(),
                        selected_lut: None,
                        transition_spec: None,
                        node_graph: None,
                    }],
                },
            ],
            markers: vec![Marker {
                id: 1,
                frame: 120,
                label: "Beat Hit".to_owned(),
                color_hex: "#f59e0b".to_owned(),
            }],
            transitions: Vec::new(),
        },
        lut_path: None,
        selected_lut: None,
        extra_timelines: Vec::new(),
        active_timeline_idx: 0,
        active_version_id: "main".to_owned(),
        active_version_label: "Main".to_owned(),
        owner_label: None,
        host_id: "Host".to_owned(),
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
            "mov"
                | "mp4"
                | "m4v"
                | "mkv"
                | "mxf"
                | "avi"
                | "webm"
                | "ts"
                | "mts"
                | "m2ts"
                | "r3d"
                | "braw"
        )
}

fn clean_input_path(path: &Path) -> PathBuf {
    path.to_str().map_or_else(
        || path.to_path_buf(),
        |s| PathBuf::from(s.trim().trim_matches('"')),
    )
}

fn collect_folder_media_paths(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut paths = Vec::new();
    collect_folder_media_recursive(dir, 0, &mut paths)?;
    paths.sort();
    Ok(paths)
}

fn collect_folder_media_recursive(
    dir: &Path,
    depth: usize,
    out: &mut Vec<PathBuf>,
) -> Result<(), String> {
    if depth > 16 {
        return Ok(());
    }
    let read_dir = fs::read_dir(dir)
        .map_err(|e| format!("Cannot read media folder {}: {e}", dir.display()))?;
    for entry in read_dir.flatten() {
        let p = entry.path();
        if let Ok(meta) = fs::symlink_metadata(&p) {
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                let _ = collect_folder_media_recursive(&p, depth + 1, out);
            } else if meta.is_file() && media_extension_supported(&p) {
                out.push(p);
            }
        }
    }
    Ok(())
}

fn format_import_status(imported: &[String], errors: &[(PathBuf, String)]) -> String {
    let summary = if errors.is_empty() {
        String::new()
    } else if let Some((path, err)) = errors.first() {
        format!(
            " ({} failed — first: {}: {err})",
            errors.len(),
            path.display()
        )
    } else {
        String::new()
    };
    format!(
        "Imported {} file(s): {}{summary}",
        imported.len(),
        imported.join(", ")
    )
}

fn probe_to_asset(
    id: u64,
    name: String,
    path: &Path,
    probe: &crate::ffi::MediaProbe,
) -> MediaAsset {
    let stream = &probe.stream;
    let fps = (stream.fps.as_f64().round() as u32).clamp(1, 240);
    let width = stream.width.min(16_384);
    let height = stream.height.min(16_384);
    let codec = if probe.has_video {
        match &probe.video_profile {
            Some(profile) if !profile.is_empty() => format!("{} ({profile})", probe.video_codec),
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
    MediaAsset {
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
        sample_rate_hz: if probe.has_audio {
            stream.sample_rate_hz
        } else {
            0
        },
        channels: if probe.has_audio { stream.channels } else { 0 },
        proxy_path: None,
    }
}

/// Probes one media file into a pool asset. Uses `ffprobe` first, then native Windows Media
/// Foundation (on Windows), then in-crate image/WAV readers; never creates placeholder clips.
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
    let probe_err = match FfmpegSubprocessAdapter::probe(path) {
        Ok(probe) => return Ok(probe_to_asset(id, name, path, &probe)),
        Err(err) => err,
    };
    #[cfg(windows)]
    if ImageFormat::from_extension(&ext).is_none()
        && ext != "wav"
        && let Ok(probe) = crate::native::win_media::probe_file(path)
    {
        return Ok(probe_to_asset(id, name, path, &probe));
    }
    if let Some(format) = ImageFormat::from_extension(&ext) {
        if format == ImageFormat::Raw {
            return Err(
                "Camera RAW needs a native demosaic library and is not supported yet".to_owned(),
            );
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
    if matches!(probe_err, crate::ffi::MediaError::ToolUnavailable(_)) {
        return Err(
            "ffprobe not found next to PrismLab or on PATH (install ffmpeg/ffprobe or set PRISMLAB_FFMPEG_DIR)"
                .to_owned(),
        );
    }
    Err(format!("probe failed: {probe_err}"))
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn track_solo_toggle_is_audio_only_undoable_and_roundtrips_json() {
        let mut engine = EditorEngine::new_empty_named("Solo Test").expect("engine");
        let snap = engine.snapshot();
        let audio_id = snap
            .project
            .timeline
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Audio)
            .map(|t| t.id)
            .expect("audio track");
        let video_id = snap
            .project
            .timeline
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Video)
            .map(|t| t.id)
            .expect("video track");

        assert!(!engine.toggle_track_solo(video_id));
        assert!(engine.toggle_track_solo(audio_id));
        let soloed = engine.snapshot();
        assert!(
            soloed
                .project
                .timeline
                .tracks
                .iter()
                .find(|t| t.id == audio_id)
                .is_some_and(|t| t.solo)
        );
        assert_eq!(soloed.undo_depth, 1);

        engine.apply_action(Action::Undo);
        assert!(
            engine
                .snapshot()
                .project
                .timeline
                .tracks
                .iter()
                .find(|t| t.id == audio_id)
                .is_some_and(|t| !t.solo)
        );
        engine.apply_action(Action::Redo);
        assert!(
            engine
                .snapshot()
                .project
                .timeline
                .tracks
                .iter()
                .find(|t| t.id == audio_id)
                .is_some_and(|t| t.solo)
        );

        let json = engine.export_project_json().expect("export project");
        assert!(json.contains("\"solo\": true"));
        let mut restored = EditorEngine::new_empty_named("Restore").expect("engine");
        restored.import_project_json(&json).expect("import project");
        assert!(
            restored
                .snapshot()
                .project
                .timeline
                .tracks
                .iter()
                .find(|t| t.id == audio_id)
                .is_some_and(|t| t.solo)
        );
    }

    #[test]
    fn step1_unified_model_commands_are_undoable_and_roundtrip_json()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut engine = EditorEngine::new_demo()?;
        let clip_id = engine.snapshot().project.timeline.tracks[0].clips[0].id;
        engine.select_clip(Some(clip_id));

        // LUT command + undo/redo
        assert!(engine.set_selected_clip_lut(Some("LogC to Rec.709".to_owned())));
        assert_eq!(
            engine.snapshot().project.timeline.tracks[0].clips[0]
                .selected_lut
                .as_deref(),
            Some("LogC to Rec.709")
        );
        engine.apply_action(Action::Undo);
        assert!(
            engine.snapshot().project.timeline.tracks[0].clips[0]
                .selected_lut
                .is_none()
        );
        engine.apply_action(Action::Redo);
        assert_eq!(
            engine.snapshot().project.timeline.tracks[0].clips[0]
                .selected_lut
                .as_deref(),
            Some("LogC to Rec.709")
        );

        // Transition command + undo/redo
        let spec = crate::model::ClipTransitionSpec {
            kind: "Edge Wipe".to_owned(),
            duration_frames: 16,
            alignment: crate::model::TransitionAlignment::Start,
            ease: crate::model::TransitionEase::EaseOut,
        };
        assert!(engine.set_selected_clip_transition(Some(spec.clone())));
        assert_eq!(
            engine.snapshot().project.timeline.tracks[0].clips[0].transition_spec,
            Some(spec.clone())
        );
        engine.apply_action(Action::Undo);
        assert!(
            engine.snapshot().project.timeline.tracks[0].clips[0]
                .transition_spec
                .is_none()
        );
        engine.apply_action(Action::Redo);

        // Node graph command + undo/redo
        let graph = crate::model::ClipNodeGraph {
            nodes: vec![crate::model::ClipGraphNode {
                id: 1,
                name: "CC1".to_owned(),
                kind: "ColorCorrect".to_owned(),
                pos_x: 40.0,
                pos_y: 80.0,
                bypassed: false,
                params: crate::model::NodeGraphParams::ColorCorrect {
                    lift: 0.0,
                    gamma: 1.1,
                    gain: 1.25,
                    saturation: 1.2,
                },
                comments: "shot match".to_owned(),
                frame_script: String::new(),
                keyframes: vec![("gain".to_owned(), 5, 1.3)],
            }],
            links: Vec::new(),
            selected: Some(1),
            ..crate::model::ClipNodeGraph::default()
        };
        assert!(engine.set_selected_clip_node_graph(Some(graph.clone())));
        engine.apply_action(Action::Undo);
        assert!(
            engine.snapshot().project.timeline.tracks[0].clips[0]
                .node_graph
                .is_none()
        );
        engine.apply_action(Action::Redo);
        assert_eq!(
            engine.snapshot().project.timeline.tracks[0].clips[0].node_graph,
            Some(graph)
        );

        // Transform + EQ command + undo/redo + full JSON roundtrip
        let mut tr = engine.snapshot().project.timeline.tracks[0].clips[0]
            .transform
            .clone();
        tr.composite_mode = crate::model::CompositeMode::Screen;
        tr.crop_softness = 8.0;
        tr.flip_x = true;
        tr.audio_pan = -0.5;
        tr.eq_bands[1].gain_db = 3.5;
        tr.image_scaling = crate::model::ImageScaling::Fit;
        assert!(engine.update_selected_transform_at_playhead(tr.clone()));
        engine.apply_action(Action::Undo);
        assert_eq!(
            engine.snapshot().project.timeline.tracks[0].clips[0]
                .transform
                .composite_mode,
            crate::model::CompositeMode::Normal
        );
        engine.apply_action(Action::Redo);

        let json = engine.export_project_json()?;
        let mut restored = EditorEngine::new_empty_named("Restore")?;
        restored.import_project_json(&json)?;
        assert_eq!(
            restored.snapshot().project.schema_version,
            crate::model::PROJECT_SCHEMA_VERSION
        );
        assert_eq!(
            restored.snapshot().project.timeline.tracks[0].clips[0].transform,
            tr
        );
        assert_eq!(
            restored.snapshot().project.timeline.tracks[0].clips[0].transition_spec,
            Some(spec)
        );
        Ok(())
    }

    #[test]
    fn waveform_peaks_for_asset_is_cached_and_invalidated_cleanly()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut engine = EditorEngine::new_empty_named("Waveform Cache Test")?;
        let pcm_a = crate::audio::PcmBuffer {
            sample_rate: 48_000,
            channels: 2,
            samples: (0..1024)
                .map(|i| ((i as f32) * 0.031_25).sin() * 0.75)
                .collect(),
        };
        let pcm_b = crate::audio::PcmBuffer {
            sample_rate: 48_000,
            channels: 1,
            samples: vec![0.25; 512],
        };
        let expected_a_16 = crate::audio::pcm_peaks_f32(&pcm_a, 16);
        let expected_a_8 = crate::audio::pcm_peaks_f32(&pcm_a, 8);
        let expected_b_8 = crate::audio::pcm_peaks_f32(&pcm_b, 8);

        assert!(engine.waveform_peaks_for_asset(42, 16).is_empty());

        engine.audio_cache.insert(42, pcm_a);
        engine.audio_cache.insert(99, pcm_b);

        let first = engine.waveform_peaks_for_asset(42, 16);
        let second = engine.waveform_peaks_for_asset(42, 16);
        assert_eq!(first, expected_a_16);
        assert_eq!(second, expected_a_16);

        let other_bins = engine.waveform_peaks_for_asset(42, 8);
        assert_eq!(other_bins, expected_a_8);

        let asset_b = engine.waveform_peaks_for_asset(99, 8);
        assert_eq!(asset_b, expected_b_8);

        if let Ok(cache) = engine.waveform_peak_cache.read() {
            assert!(cache.contains_key(&(42, 16)));
            assert!(cache.contains_key(&(42, 8)));
            assert!(cache.contains_key(&(99, 8)));
        }

        // Invalidating asset 42 drops only its cached peaks.
        engine.invalidate_waveform_peak_cache_for_asset(42);
        if let Ok(cache) = engine.waveform_peak_cache.read() {
            assert!(!cache.contains_key(&(42, 16)));
            assert!(!cache.contains_key(&(42, 8)));
            assert!(cache.contains_key(&(99, 8)));
        }

        // Repeated identical playhead scrub with zero velocity is a no-op.
        let rev_before = engine.revision();
        let meters_before = engine.meter_levels;
        assert_eq!(engine.scrub_playhead(0, 0.0), meters_before);
        assert_eq!(engine.revision(), rev_before);
        Ok(())
    }

    #[test]
    fn move_clip_to_track_enforces_kind_and_locks_with_undo_redo()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut engine = EditorEngine::new_demo()?;
        let a2_id = engine.add_track("A2", TrackKind::Audio);
        let base_undo = engine.snapshot().undo_depth;
        let base_rev = engine.revision();

        // Mismatched track kinds are rejected atomically.
        assert!(!engine.move_clip_to_track(101, 3, 24));
        assert!(!engine.move_clip_to_track(301, 2, 24));
        // Missing clip or target track are rejected atomically.
        assert!(!engine.move_clip_to_track(999_999, 2, 24));
        assert!(!engine.move_clip_to_track(101, 999_999, 24));
        assert_eq!(engine.snapshot().undo_depth, base_undo);
        assert_eq!(engine.revision(), base_rev);

        // Locked target track is rejected atomically.
        assert!(engine.toggle_track_lock(2));
        let lock_undo = engine.snapshot().undo_depth;
        let lock_rev = engine.revision();
        assert!(!engine.move_clip_to_track(101, 2, 24));
        assert_eq!(engine.snapshot().undo_depth, lock_undo);
        assert_eq!(engine.revision(), lock_rev);
        assert!(engine.toggle_track_lock(2));

        // Locked source track is rejected atomically.
        assert!(engine.toggle_track_lock(1));
        let src_lock_undo = engine.snapshot().undo_depth;
        let src_lock_rev = engine.revision();
        assert!(!engine.move_clip_to_track(101, 2, 24));
        assert_eq!(engine.snapshot().undo_depth, src_lock_undo);
        assert_eq!(engine.revision(), src_lock_rev);
        assert!(engine.toggle_track_lock(1));

        // Video move: V1 -> V2 (clip 101 to frame 24, sorted ahead of clip 201 at frame 96).
        assert!(engine.move_clip_to_track(101, 2, 24));
        let after_v = engine.snapshot();
        let v1_clips = &after_v
            .project
            .timeline
            .tracks
            .iter()
            .find(|t| t.id == 1)
            .ok_or("missing V1")?
            .clips;
        assert!(v1_clips.iter().all(|c| c.id != 101));
        let v2_clips = &after_v
            .project
            .timeline
            .tracks
            .iter()
            .find(|t| t.id == 2)
            .ok_or("missing V2")?
            .clips;
        let v2_ids: Vec<(u64, u64, i64)> = v2_clips
            .iter()
            .map(|c| (c.id, c.track_id, c.start_frame))
            .collect();
        assert_eq!(v2_ids, vec![(101, 2, 24), (201, 2, 96)]);

        // Audio move: A1 -> A2 (clip 301 to frame 48).
        assert!(engine.move_clip_to_track(301, a2_id, 48));
        let after_a = engine.snapshot();
        let a1_clips = &after_a
            .project
            .timeline
            .tracks
            .iter()
            .find(|t| t.id == 3)
            .ok_or("missing A1")?
            .clips;
        assert!(a1_clips.is_empty());
        let a2_clips = &after_a
            .project
            .timeline
            .tracks
            .iter()
            .find(|t| t.id == a2_id)
            .ok_or("missing A2")?
            .clips;
        assert_eq!(a2_clips.len(), 1);
        assert_eq!(a2_clips[0].id, 301);
        assert_eq!(a2_clips[0].track_id, a2_id);
        assert_eq!(a2_clips[0].start_frame, 48);

        // Undo audio move, then undo video move.
        engine.apply_action(Action::Undo);
        let undo_a = engine.snapshot();
        assert!(
            undo_a
                .project
                .timeline
                .tracks
                .iter()
                .find(|t| t.id == 3)
                .is_some_and(|t| t.clips.iter().any(|c| c.id == 301 && c.start_frame == 0))
        );
        engine.apply_action(Action::Undo);
        let undo_v = engine.snapshot();
        assert!(
            undo_v
                .project
                .timeline
                .tracks
                .iter()
                .find(|t| t.id == 1)
                .is_some_and(|t| t.clips.iter().any(|c| c.id == 101 && c.start_frame == 0))
        );

        // Redo both moves.
        engine.apply_action(Action::Redo);
        engine.apply_action(Action::Redo);
        let redone = engine.snapshot();
        assert!(
            redone
                .project
                .timeline
                .tracks
                .iter()
                .find(|t| t.id == 2)
                .is_some_and(|t| t.clips.iter().any(|c| c.id == 101 && c.start_frame == 24))
        );
        assert!(
            redone
                .project
                .timeline
                .tracks
                .iter()
                .find(|t| t.id == a2_id)
                .is_some_and(|t| t.clips.iter().any(|c| c.id == 301 && c.start_frame == 48))
        );

        Ok(())
    }

    #[test]
    fn move_clip_to_new_track_creates_video_and_audio_tracks_in_single_undo()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut engine = EditorEngine::new_demo()?;
        let initial_tracks = engine.snapshot().project.timeline.tracks.len();
        let initial_undo = engine.snapshot().undo_depth;

        // Move video clip 101 upward onto a newly created Video track.
        let new_v_id = engine
            .move_clip_to_new_track(101, 12, true)
            .ok_or("expected new video track")?;
        let after_v = engine.snapshot();
        assert_eq!(after_v.project.timeline.tracks.len(), initial_tracks + 1);
        assert_eq!(after_v.undo_depth, initial_undo + 1);
        let new_v = after_v
            .project
            .timeline
            .tracks
            .iter()
            .find(|t| t.id == new_v_id)
            .ok_or("missing created video track")?;
        assert_eq!(new_v.kind, TrackKind::Video);
        assert!(!new_v.locked);
        assert_eq!(new_v.clips.len(), 1);
        assert_eq!(new_v.clips[0].id, 101);
        assert_eq!(new_v.clips[0].track_id, new_v_id);
        assert_eq!(new_v.clips[0].start_frame, 12);

        // Move audio clip 301 downward onto a newly created Audio track.
        let new_a_id = engine
            .move_clip_to_new_track(301, 30, false)
            .ok_or("expected new audio track")?;
        let after_a = engine.snapshot();
        assert_eq!(after_a.project.timeline.tracks.len(), initial_tracks + 2);
        assert_eq!(after_a.undo_depth, initial_undo + 2);
        let new_a = after_a
            .project
            .timeline
            .tracks
            .iter()
            .find(|t| t.id == new_a_id)
            .ok_or("missing created audio track")?;
        assert_eq!(new_a.kind, TrackKind::Audio);
        assert!(!new_a.locked);
        assert_eq!(new_a.clips.len(), 1);
        assert_eq!(new_a.clips[0].id, 301);
        assert_eq!(new_a.clips[0].track_id, new_a_id);
        assert_eq!(new_a.clips[0].start_frame, 30);

        // Locked source track rejects atomically with no new track or undo entry.
        assert!(engine.toggle_track_lock(new_a_id));
        let tracks_before_reject = engine.snapshot().project.timeline.tracks.len();
        let undo_before_reject = engine.snapshot().undo_depth;
        assert!(engine.move_clip_to_new_track(301, 60, false).is_none());
        assert_eq!(
            engine.snapshot().project.timeline.tracks.len(),
            tracks_before_reject
        );
        assert_eq!(engine.snapshot().undo_depth, undo_before_reject);
        assert!(engine.toggle_track_lock(new_a_id));

        // Undo the two lock toggles, then undo both move_clip_to_new_track in single steps.
        engine.apply_action(Action::Undo);
        engine.apply_action(Action::Undo);
        engine.apply_action(Action::Undo);
        let undo_a = engine.snapshot();
        assert_eq!(undo_a.project.timeline.tracks.len(), initial_tracks + 1);
        assert!(
            undo_a
                .project
                .timeline
                .tracks
                .iter()
                .all(|t| t.id != new_a_id)
        );
        assert!(
            undo_a
                .project
                .timeline
                .tracks
                .iter()
                .find(|t| t.id == 3)
                .is_some_and(|t| t.clips.iter().any(|c| c.id == 301 && c.start_frame == 0))
        );

        engine.apply_action(Action::Undo);
        let undo_v = engine.snapshot();
        assert_eq!(undo_v.project.timeline.tracks.len(), initial_tracks);
        assert!(
            undo_v
                .project
                .timeline
                .tracks
                .iter()
                .all(|t| t.id != new_v_id)
        );
        assert!(
            undo_v
                .project
                .timeline
                .tracks
                .iter()
                .find(|t| t.id == 1)
                .is_some_and(|t| t.clips.iter().any(|c| c.id == 101 && c.start_frame == 0))
        );

        // Redo both single-step operations.
        engine.apply_action(Action::Redo);
        engine.apply_action(Action::Redo);
        let redone = engine.snapshot();
        assert_eq!(redone.project.timeline.tracks.len(), initial_tracks + 2);
        assert!(
            redone
                .project
                .timeline
                .tracks
                .iter()
                .find(|t| t.id == new_v_id)
                .is_some_and(|t| t.clips.iter().any(|c| c.id == 101 && c.start_frame == 12))
        );
        assert!(
            redone
                .project
                .timeline
                .tracks
                .iter()
                .find(|t| t.id == new_a_id)
                .is_some_and(|t| t.clips.iter().any(|c| c.id == 301 && c.start_frame == 30))
        );

        Ok(())
    }
}
