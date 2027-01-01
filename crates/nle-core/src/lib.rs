pub mod actions;
pub mod assets;
pub mod audio;
pub mod captions;
pub mod color;
pub mod commands;
pub mod engine;
pub mod export;
pub mod ffi;
pub mod gpu;
pub mod graph;
pub mod images;
pub mod interchange;
pub mod media_engine;
pub mod mesh;
pub mod model;
pub mod native;
pub mod paths;
pub mod playback;
pub mod plugins;
pub mod shortcuts;
pub mod titles;

use std::fmt;

pub use actions::{
    ACTION_REGISTRY, ActionDescriptor, ActionPermission, find_action, find_action_by_tool,
};
pub use assets::{AssetKind, AssetLibrary, AssetRecord, AssetVersion};
pub use audio::{
    AudioChainStage, AudioOutput, AudioPlaybackHandle, DEFAULT_AUDIO_CHAIN_ORDER,
    DevicePlaybackHandle, FAIRLIGHT_FX_CATALOG, FilterKind, LoudnessMeter, LoudnessReading,
    PcmBuffer, apply_studio_audio_fx, open_default_audio_output, parse_wav, read_scrub_grain,
    spawn_device_playback,
};
pub use captions::{CaptionCue, CaptionFormat, CaptionTrack};
pub use color::{
    ColorError, ColorPipeline, Lut3d, OcioConfigInfo, RgbaImage, ScopeData, WorkingSpace,
};
pub use commands::UndoStack;
pub use engine::{EditorEngine, EditorSnapshot};
pub use export::{
    ExportJob, ExportPreset, ExportSourceMode, FrameEncoder, JobState, JobStatus,
    PngSequenceEncoder, RenderMode, RenderQueue, RenderSource, SmartCopyReport,
    estimate_export_bytes, format_bytes_human, render_timeline_frame, smart_copy_check,
};
pub use ffi::{
    AudioChunkDesc, AudioSamples, ColorInfo, ColorPrimaries, ColorRange, DecodedFrame,
    FfmpegSubprocessAdapter, MAX_PLANES, MatrixCoefficients, MediaDecoder, MediaError, MediaProbe,
    MediaStreamInfo, PixelFormat, PlaneDesc, RationalFps, SyntheticFrameDecoder,
    TransferCharacteristics, VideoFrameDesc, parse_ffprobe_json, resolve_tool, resolve_tool_in,
};
pub use gpu::{GpuGrader, GradeBackend, GradeResult, grade_with_fallback};
pub use graph::{
    ExecGraph, ExecLink, ExecNode, FUSION_NODE_CATEGORIES, GraphError, GraphNodeKind, NodeParams,
    Param, RESOLVE_FX_FAMILIES,
};
pub use images::{
    ExrImage, ImageError, ImageFormat, decode_exr, decode_image_bytes, encode_exr_rgba,
};
pub use interchange::{
    Edl, EdlEvent, InterchangeError, export_fcpxml, export_otio, parse_edl, write_edl,
};
pub use media_engine::{
    BitDepth, CacheStats, ChunkedFileSource, CodecFamily, ContainerFormat, FrameCache, FrameKey,
    KeyframeEntry, KeyframeIndex, RenderPolicy, StreamProfile, compute_pcm_peaks, detect_container,
    probe_ffmpeg_version, relink_media_path, select_render_policy,
};
pub use mesh::{
    ClipLock, DriveKind, DriveProjectRef, MESH_PROTOCOL_VERSION, MeshConfig, MeshError, MeshOp,
    MeshOpRecord, MeshPeer, MeshPing, MeshServer, MeshSnapshot, MeshState, Role, StorageDrive,
    UserPermission, discover_lan_ipv4, generate_lan_token, mesh_fetch_state, mesh_ping_ms,
};
pub use model::{
    Clip, ClipGraphLink, ClipGraphNode, ClipNodeGraph, ClipTransform, ClipTransitionSpec,
    ColorGrade, CompositeMode, DEFAULT_TIMELINE_START_HOUR, EqBand, EqBandKind, ImageScaling,
    KEYFRAME_PARAMS, Marker, MediaAsset, NodeGraphParams, PROJECT_SCHEMA_VERSION, Page, Project,
    RetimeProcess, Timecode, Timeline, Tool, Track, TrackKind, Transition, TransitionAlignment,
    TransitionEase, ValidationError, ViewerFocus, default_eq_bands, migrate_project,
    next_available_id, transform_param, validate_project,
};
pub use playback::{
    AudioClock, AvSync, BoundedQueue, DisplayFrame, PlaybackConfig, PlaybackSession, PlaybackStats,
    QueueError, SyncAction, descriptor_to_rgba,
};
pub use plugins::{
    PluginEntry, PluginError, PluginFormat, PluginManifest, PluginRegistry, PluginRequest,
    PluginResponse,
};
pub use shortcuts::{Action, KeyEvent, ShortcutDoc, resolve_shortcut, shortcut_catalog};
pub use titles::{FontMetadata, TitleError, parse_font_metadata, render_lottie, render_svg};

#[derive(Debug)]
pub enum CoreError {
    PoolBuild(String),
    Io(std::io::Error),
    Json(serde_json::Error),
    Validation(ValidationError),
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PoolBuild(msg) => write!(f, "failed to initialize NLE thread pool: {msg}"),
            Self::Io(err) => write!(f, "I/O error: {err}"),
            Self::Json(err) => write!(f, "JSON error: {err}"),
            Self::Validation(err) => write!(f, "project validation failed: {err}"),
        }
    }
}

impl std::error::Error for CoreError {}

impl From<std::io::Error> for CoreError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<serde_json::Error> for CoreError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

impl From<ValidationError> for CoreError {
    fn from(value: ValidationError) -> Self {
        Self::Validation(value)
    }
}
