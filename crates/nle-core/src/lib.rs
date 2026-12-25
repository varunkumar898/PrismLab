pub mod commands;
pub mod engine;
pub mod ffi;
pub mod media_engine;
pub mod model;
pub mod shortcuts;

use std::fmt;

pub use commands::UndoStack;
pub use engine::{EditorEngine, EditorSnapshot};
pub use ffi::{
    AudioChunkDesc, MediaDecoder, MediaStreamInfo, PixelFormat, SyntheticFrameDecoder,
    VideoFrameDesc,
};
pub use media_engine::{
    BitDepth, CacheStats, ChunkedFileSource, CodecFamily, ContainerFormat, FrameCache, FrameKey,
    KeyframeEntry, KeyframeIndex, RenderPolicy, StreamProfile, detect_container,
    probe_ffmpeg_version, select_render_policy,
};
pub use model::{
    Clip, ColorGrade, Marker, MediaAsset, Page, Project, Timecode, Timeline, Tool, Track,
    TrackKind, ViewerFocus,
};
pub use shortcuts::{Action, KeyEvent, ShortcutDoc, resolve_shortcut, shortcut_catalog};

#[derive(Debug)]
pub enum CoreError {
    PoolBuild(String),
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PoolBuild(msg) => write!(f, "failed to initialize NLE thread pool: {msg}"),
        }
    }
}

impl std::error::Error for CoreError {}
