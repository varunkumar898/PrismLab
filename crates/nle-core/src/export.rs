//! Real export pipeline: preset persistence, strict Smart Copy validation,
//! RGBA frame rendering, PNG-sequence / FFmpeg encoders, and a bounded worker render queue
//! with progress, cancellation and error reporting.

use crate::color::{ColorPipeline, RgbaImage, apply_grade_rgba};
use crate::ffi::{FfmpegSubprocessAdapter, MediaDecoder, resolve_tool};
use crate::media_engine::{BitDepth, CodecFamily, ContainerFormat, RenderPolicy, StreamProfile};
use crate::model::{MediaAsset, Project, TrackKind};
use crate::playback::descriptor_to_rgba;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const MAX_EXPORT_DIMENSION: u32 = 16_384;
pub const MAX_EXPORT_FRAMES: i64 = 10_000_000;
pub const MAX_RENDER_WORKERS: usize = 4;

/// Deliver render mode: combined timeline range or one output file per timeline clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RenderMode {
    #[default]
    SingleClip,
    IndividualClips,
}

/// Estimates encoded output file size in bytes from duration and video/audio bitrates.
#[must_use]
pub fn estimate_export_bytes(
    duration_secs: f64,
    video_bitrate_kbps: u32,
    audio_bitrate_kbps: u32,
) -> u64 {
    if duration_secs <= 0.0 {
        return 0;
    }
    let total_bps = (f64::from(video_bitrate_kbps) + f64::from(audio_bitrate_kbps)) * 1_000.0;
    ((total_bps * duration_secs) / 8.0).round().max(0.0) as u64
}

/// Formats a byte count cleanly for live Deliver UI display (`KB`, `MB`, `GB`).
#[must_use]
pub fn format_bytes_human(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportError {
    Io(String),
    Json(String),
    InvalidPreset(String),
    InvalidRange(String),
    ToolUnavailable(&'static str),
    Encoder(String),
    FfmpegFailed(String),
    Cancelled,
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "export I/O error: {msg}"),
            Self::Json(msg) => write!(f, "export preset JSON error: {msg}"),
            Self::InvalidPreset(msg) => write!(f, "invalid export preset: {msg}"),
            Self::InvalidRange(msg) => write!(f, "invalid export frame range: {msg}"),
            Self::ToolUnavailable(tool) => write!(f, "{tool} was not found on PATH"),
            Self::Encoder(msg) => write!(f, "frame encoder error: {msg}"),
            Self::FfmpegFailed(msg) => write!(f, "ffmpeg export failed: {msg}"),
            Self::Cancelled => write!(f, "export job was cancelled"),
        }
    }
}

impl std::error::Error for ExportError {}

/// Portable export preset persisted as JSON (human-readable, no proprietary format).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportPreset {
    pub name: String,
    pub container: ContainerFormat,
    pub codec: CodecFamily,
    pub bit_depth: BitDepth,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub video_bitrate_kbps: u32,
    #[serde(default = "default_sample_rate")]
    pub sample_rate: u32,
    #[serde(default = "default_channels")]
    pub channels: u16,
    #[serde(default)]
    pub color: Option<crate::ffi::ColorInfo>,
    #[serde(default)]
    pub prefer_smart_copy: bool,
}

const fn default_sample_rate() -> u32 {
    48_000
}

const fn default_channels() -> u16 {
    2
}

impl Default for ExportPreset {
    fn default() -> Self {
        Self {
            name: "PrismLab Master 1080p24".to_owned(),
            container: ContainerFormat::Mov,
            codec: CodecFamily::ProRes,
            bit_depth: BitDepth::Bit10,
            width: 1920,
            height: 1080,
            fps: 24,
            video_bitrate_kbps: 40_000,
            sample_rate: 48_000,
            channels: 2,
            color: None,
            prefer_smart_copy: true,
        }
    }
}

impl ExportPreset {
    pub fn validate(&self) -> Result<(), ExportError> {
        if self.name.trim().is_empty() {
            return Err(ExportError::InvalidPreset(
                "preset name must not be empty".to_owned(),
            ));
        }
        if self.width == 0
            || self.height == 0
            || self.width > MAX_EXPORT_DIMENSION
            || self.height > MAX_EXPORT_DIMENSION
        {
            return Err(ExportError::InvalidPreset(format!(
                "dimensions {}x{} must be within 1..={MAX_EXPORT_DIMENSION}",
                self.width, self.height
            )));
        }
        if self.width % 2 != 0 || self.height % 2 != 0 {
            return Err(ExportError::InvalidPreset(
                "width and height must be even for 4:2:0/4:2:2 codecs".to_owned(),
            ));
        }
        if self.fps == 0 || self.fps > 240 {
            return Err(ExportError::InvalidPreset(format!(
                "fps {} outside 1..=240",
                self.fps
            )));
        }
        if self.video_bitrate_kbps == 0 || self.video_bitrate_kbps > 2_000_000 {
            return Err(ExportError::InvalidPreset(format!(
                "video bitrate {} kbps outside 1..=2000000",
                self.video_bitrate_kbps
            )));
        }
        if self.sample_rate == 0
            || self.sample_rate > 384_000
            || self.channels == 0
            || self.channels > 32
        {
            return Err(ExportError::InvalidPreset(format!(
                "audio format {} Hz / {} ch is invalid",
                self.sample_rate, self.channels
            )));
        }
        if self.container == ContainerFormat::PngSequence
            && self.codec != CodecFamily::Raw
            && self.codec != CodecFamily::Unknown
        {
            // PNG stills are encoded losslessly; accept any codec selection but report a clear choice.
            return Err(ExportError::InvalidPreset(
                "PNG sequence presets must use the Raw codec family".to_owned(),
            ));
        }
        let estimated_bytes = u64::from(self.width)
            .saturating_mul(u64::from(self.height))
            .saturating_mul(4);
        if estimated_bytes > 512 * 1024 * 1024 {
            return Err(ExportError::InvalidPreset(
                "frame size exceeds the 512 MiB per-frame safety limit".to_owned(),
            ));
        }
        Ok(())
    }

    #[must_use]
    pub fn target_profile(&self) -> StreamProfile {
        StreamProfile {
            container: self.container,
            codec: self.codec,
            bit_depth: self.bit_depth,
            width: self.width,
            height: self.height,
            fps: self.fps,
        }
    }

    /// Writes the preset as pretty-printed JSON, creating parent directories.
    pub fn save_to_file(&self, path: &Path) -> Result<(), ExportError> {
        self.validate()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| ExportError::Io(e.to_string()))?;
        }
        let json =
            serde_json::to_string_pretty(self).map_err(|e| ExportError::Json(e.to_string()))?;
        fs::write(path, json).map_err(|e| ExportError::Io(e.to_string()))
    }

    /// Loads and validates a preset JSON file, with a 1 MiB size limit.
    pub fn load_from_file(path: &Path) -> Result<Self, ExportError> {
        let meta = fs::metadata(path).map_err(|e| ExportError::Io(e.to_string()))?;
        if meta.len() > 1024 * 1024 {
            return Err(ExportError::InvalidPreset(
                "preset file exceeds 1 MiB limit".to_owned(),
            ));
        }
        let text = fs::read_to_string(path).map_err(|e| ExportError::Io(e.to_string()))?;
        let preset: Self =
            serde_json::from_str(&text).map_err(|e| ExportError::Json(e.to_string()))?;
        preset.validate()?;
        Ok(preset)
    }
}

/// Detailed Smart Copy decision. Copy is only allowed when *all* metadata matches strictly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartCopyReport {
    pub allowed: bool,
    pub policy: RenderPolicy,
    pub reasons: Vec<String>,
}

/// Strict Smart Copy gate: container, codec, bit depth, dimensions, fps, color tags and audio format
/// must all match and no grade/FX may be active. Any mismatch forces a re-encode.
#[must_use]
pub fn smart_copy_check(
    asset: &MediaAsset,
    preset: &ExportPreset,
    has_grade_or_fx: bool,
) -> SmartCopyReport {
    let mut reasons = Vec::new();
    let src = asset.stream_profile();
    let dst = preset.target_profile();
    if !preset.prefer_smart_copy {
        reasons.push("preset does not prefer Smart Copy".to_owned());
    }
    if has_grade_or_fx {
        reasons.push("timeline has color grade or effects applied".to_owned());
    }
    if !asset.is_online() {
        reasons.push("source media is offline or has no readable path".to_owned());
    }
    if src.container != dst.container {
        reasons.push(format!(
            "container mismatch: source {:?}, target {:?}",
            src.container, dst.container
        ));
    }
    if src.codec != dst.codec {
        reasons.push(format!(
            "codec mismatch: source {:?}, target {:?}",
            src.codec, dst.codec
        ));
    }
    if src.bit_depth != dst.bit_depth {
        reasons.push(format!(
            "bit depth mismatch: source {:?}, target {:?}",
            src.bit_depth, dst.bit_depth
        ));
    }
    if src.width != dst.width || src.height != dst.height {
        reasons.push(format!(
            "resolution mismatch: source {}x{}, target {}x{}",
            src.width, src.height, dst.width, dst.height
        ));
    }
    if src.fps != dst.fps {
        reasons.push(format!(
            "fps mismatch: source {}, target {}",
            src.fps, dst.fps
        ));
    }
    match (&asset.color, &preset.color) {
        (Some(sc), Some(dc)) if sc == dc => {}
        (Some(sc), Some(dc)) => reasons.push(format!(
            "color metadata mismatch: source {sc:?}, target {dc:?}"
        )),
        (Some(_), None) => reasons.push("target preset does not declare color metadata".to_owned()),
        (None, Some(_)) => reasons.push("source has no probed color metadata".to_owned()),
        (None, None) => {}
    }
    if asset.has_audio
        && (asset.sample_rate_hz != preset.sample_rate || asset.channels != preset.channels)
    {
        reasons.push(format!(
            "audio mismatch: source {} Hz / {} ch, target {} Hz / {} ch",
            asset.sample_rate_hz, asset.channels, preset.sample_rate, preset.channels
        ));
    }
    let allowed = reasons.is_empty();
    let policy = if allowed {
        RenderPolicy::SmartStreamCopy
    } else {
        // A rejected copy must never advertise packet copy: even when the stream profiles look
        // identical, an explicit opt-out, grade or offline source forces a real re-encode.
        match crate::media_engine::select_render_policy(&src, &dst, has_grade_or_fx) {
            RenderPolicy::SmartStreamCopy => RenderPolicy::MasterEncode,
            other => other,
        }
    };
    SmartCopyReport {
        allowed,
        policy,
        reasons,
    }
}

/// Supplies decoded frames for export-time rendering.
pub trait RenderSource: Send {
    fn frame_at(
        &mut self,
        asset_id: u64,
        source_frame: i64,
        width: u32,
        height: u32,
    ) -> Option<RgbaImage>;
}

/// Deterministic procedural source used when media is offline and in headless tests.
#[derive(Debug, Default)]
pub struct SyntheticRenderSource;

impl RenderSource for SyntheticRenderSource {
    fn frame_at(
        &mut self,
        asset_id: u64,
        source_frame: i64,
        width: u32,
        height: u32,
    ) -> Option<RgbaImage> {
        Some(generated_pattern(asset_id, source_frame, width, height))
    }
}

const RENDER_CACHE_CAPACITY: usize = 64;
const RENDER_CACHE_MAX_BYTES: usize = 256 * 1024 * 1024;

type FrameCacheKey = (u64, i64, u32, u32);

/// Bounded LRU cache of decoded RGBA frames for instant scrubbing and replay (Task 2.2).
#[derive(Default)]
struct RgbaFrameLru {
    entries: HashMap<FrameCacheKey, (u64, RgbaImage)>,
    clock: u64,
    bytes: usize,
    hits: u64,
    misses: u64,
}

impl RgbaFrameLru {
    fn get(&mut self, key: &FrameCacheKey) -> Option<RgbaImage> {
        if let Some((stamp, img)) = self.entries.get_mut(key) {
            self.clock = self.clock.saturating_add(1);
            *stamp = self.clock;
            self.hits = self.hits.saturating_add(1);
            return Some(img.clone());
        }
        self.misses = self.misses.saturating_add(1);
        None
    }

    fn insert(&mut self, key: FrameCacheKey, img: RgbaImage) {
        let size = img.data.len();
        if size > RENDER_CACHE_MAX_BYTES {
            return;
        }
        while self.entries.len() >= RENDER_CACHE_CAPACITY
            || self.bytes.saturating_add(size) > RENDER_CACHE_MAX_BYTES
        {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (stamp, _))| *stamp)
                .map(|(k, _)| *k);
            let Some(victim) = oldest else {
                break;
            };
            if let Some((_, removed)) = self.entries.remove(&victim) {
                self.bytes = self.bytes.saturating_sub(removed.data.len());
            }
        }
        if let Some((_, old)) = self.entries.remove(&key) {
            self.bytes = self.bytes.saturating_sub(old.data.len());
        }
        self.clock = self.clock.saturating_add(1);
        self.bytes = self.bytes.saturating_add(size);
        self.entries.insert(key, (self.clock, img));
    }
}

/// Real media source backed by in-crate image loading, persistent `ffmpeg` pipe decoding, or
/// Windows Media Foundation (`WmfDecoder`) when `ffmpeg` is not installed, fronted by a bounded
/// LRU frame cache.
#[derive(Default)]
pub struct FfmpegRenderSource {
    stills: HashMap<u64, RgbaImage>,
    decoders: HashMap<u64, Box<dyn MediaDecoder>>,
    failed: BTreeSet<u64>,
    cache: RgbaFrameLru,
}

impl std::fmt::Debug for FfmpegRenderSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FfmpegRenderSource")
            .field("stills", &self.stills.len())
            .field("decoders", &self.decoders.len())
            .field("failed", &self.failed.len())
            .field("cache_entries", &self.cache.entries.len())
            .field("cache_hits", &self.cache.hits)
            .field("cache_misses", &self.cache.misses)
            .finish()
    }
}

impl FfmpegRenderSource {
    /// Returns `(hits, misses)` recorded by the bounded decoded-frame LRU cache.
    #[must_use]
    pub const fn cache_stats(&self) -> (u64, u64) {
        (self.cache.hits, self.cache.misses)
    }

    pub fn from_project(project: &Project) -> Self {
        let mut source = Self::default();
        for asset in &project.media_pool {
            let Some(path) = &asset.path else {
                source.failed.insert(asset.id);
                continue;
            };
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            if let Some(fmt) = crate::images::ImageFormat::from_extension(&ext)
                && fmt != crate::images::ImageFormat::Raw
            {
                match crate::images::load_image_file(path) {
                    Ok(img) => {
                        source.stills.insert(asset.id, img);
                        continue;
                    }
                    Err(_) => {
                        source.failed.insert(asset.id);
                        continue;
                    }
                }
            }
            if let Ok(decoder) = FfmpegSubprocessAdapter::open(path) {
                source.decoders.insert(asset.id, Box::new(decoder));
                continue;
            }
            #[cfg(windows)]
            if let Ok(decoder) = crate::native::win_media::WmfDecoder::open(path) {
                source.decoders.insert(asset.id, Box::new(decoder));
                continue;
            }
            source.failed.insert(asset.id);
        }
        source
    }
}

impl RenderSource for FfmpegRenderSource {
    fn frame_at(
        &mut self,
        asset_id: u64,
        source_frame: i64,
        width: u32,
        height: u32,
    ) -> Option<RgbaImage> {
        if self.failed.contains(&asset_id) {
            return None;
        }
        if let Some(still) = self.stills.get(&asset_id) {
            if still.width == width && still.height == height {
                return Some(still.clone());
            }
            return Some(nearest_resize(still, width, height));
        }
        let cache_key = (asset_id, source_frame, width, height);
        if let Some(hit) = self.cache.get(&cache_key) {
            return Some(hit);
        }
        let decoder = self.decoders.get_mut(&asset_id)?;
        let decoded = decoder.decode_video_frame(source_frame)?;
        let (_, _, rgba) = descriptor_to_rgba(&decoded.desc, &decoded.data);
        if rgba.is_empty() {
            return None;
        }
        let src = RgbaImage::from_rgba(decoded.desc.width, decoded.desc.height, rgba).ok()?;
        let out = if src.width == width && src.height == height {
            src
        } else {
            nearest_resize(&src, width, height)
        };
        self.cache.insert(cache_key, out.clone());
        Some(out)
    }
}

/// Generates a deterministic color-bar frame with a per-asset/per-frame moving marker band.
#[must_use]
pub fn generated_pattern(asset_id: u64, frame: i64, width: u32, height: u32) -> RgbaImage {
    let base = RgbaImage::test_pattern(width, height);
    let w = base.width as usize;
    let h = base.height as usize;
    let mut out = base;
    if w == 0 || h == 0 {
        return out;
    }
    let shift = ((frame.rem_euclid(24) as usize) * w / 24 + (asset_id as usize % 7) * w / 23) % w;
    let band_w = (w / 24).max(1);
    let band_h = (h / 8).max(1);
    for y in 0..band_h {
        for x in 0..band_w {
            let px = (shift + x) % w;
            out.set_pixel(px as u32, y as u32, [250, 250, 250, 255]);
        }
    }
    out
}

fn nearest_resize(src: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    let mut out = RgbaImage::new(width, height, [0, 0, 0, 255]);
    if src.width == 0 || src.height == 0 || width == 0 || height == 0 {
        return out;
    }
    for y in 0..height {
        let sy = ((u64::from(y) * u64::from(src.height)) / u64::from(height))
            .min(u64::from(src.height - 1)) as u32;
        for x in 0..width {
            let sx = ((u64::from(x) * u64::from(src.width)) / u64::from(width))
                .min(u64::from(src.width - 1)) as u32;
            out.set_pixel(x, y, src.pixel(sx, sy));
        }
    }
    out
}

fn overlay(dst: &mut RgbaImage, src: &RgbaImage, opacity: f32) {
    let a = opacity.clamp(0.0, 1.0);
    let w = dst.width.min(src.width);
    let h = dst.height.min(src.height);
    for y in 0..h {
        for x in 0..w {
            let f = src.pixel(x, y);
            let alpha = a * f32::from(f[3]) / 255.0;
            if alpha <= 0.0 {
                continue;
            }
            let b = dst.pixel(x, y);
            let mut px = [0_u8; 4];
            for c in 0..4 {
                px[c] = (f32::from(f[c]) * alpha + f32::from(b[c]) * (1.0 - alpha))
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
            dst.set_pixel(x, y, px);
        }
    }
}

fn blend_channel(dst: f32, src: f32, mode: crate::model::CompositeMode) -> f32 {
    use crate::model::CompositeMode;
    let d = dst.clamp(0.0, 1.0);
    let s = src.clamp(0.0, 1.0);
    match mode {
        CompositeMode::Normal => s,
        CompositeMode::Add => (d + s).min(1.0),
        CompositeMode::Multiply => d * s,
        CompositeMode::Screen => 1.0 - (1.0 - d) * (1.0 - s),
        CompositeMode::Overlay => {
            if d < 0.5 {
                2.0 * d * s
            } else {
                1.0 - 2.0 * (1.0 - d) * (1.0 - s)
            }
        }
        CompositeMode::Darken => d.min(s),
        CompositeMode::Lighten => d.max(s),
        CompositeMode::SoftLight => {
            if s <= 0.5 {
                d - (1.0 - 2.0 * s) * d * (1.0 - d)
            } else {
                let g = if d <= 0.25 {
                    ((16.0 * d - 12.0) * d + 4.0) * d
                } else {
                    d.sqrt()
                };
                d + (2.0 * s - 1.0) * (g - d)
            }
        }
    }
}

fn is_identity_transform(tr: &crate::model::ClipTransform) -> bool {
    tr.pos_x.abs() < 1e-4
        && tr.pos_y.abs() < 1e-4
        && (tr.scale_x - 1.0).abs() < 1e-4
        && (tr.scale_y - 1.0).abs() < 1e-4
        && tr.rotation_deg.abs() < 1e-4
        && tr.crop_left.abs() < 1e-4
        && tr.crop_right.abs() < 1e-4
        && tr.crop_top.abs() < 1e-4
        && tr.crop_bottom.abs() < 1e-4
        && !tr.flip_x
        && !tr.flip_y
        && tr.composite_mode == crate::model::CompositeMode::Normal
}

fn overlay_transformed(
    dst: &mut RgbaImage,
    src: &RgbaImage,
    tr: &crate::model::ClipTransform,
    opacity: f32,
) {
    let alpha_mul = opacity.clamp(0.0, 1.0);
    if alpha_mul <= 0.0 || src.width == 0 || src.height == 0 {
        return;
    }
    if is_identity_transform(tr) {
        overlay(dst, src, alpha_mul);
        return;
    }
    let sx_scale = tr.scale_x.clamp(0.05, 16.0);
    let sy_scale = tr.scale_y.clamp(0.05, 16.0);
    let angle = tr.rotation_deg.to_radians();
    let cos_a = angle.cos();
    let sin_a = angle.sin();
    let cx = dst.width as f32 * 0.5;
    let cy = dst.height as f32 * 0.5;
    let scx = src.width as f32 * 0.5;
    let scy = src.height as f32 * 0.5;
    let crop_l = tr.crop_left.clamp(0.0, 0.99);
    let crop_r = tr.crop_right.clamp(0.0, 0.99);
    let crop_t = tr.crop_top.clamp(0.0, 0.99);
    let crop_b = tr.crop_bottom.clamp(0.0, 0.99);
    // Scale pos_x/pos_y proportionally from a 1920x1080 reference canvas.
    let tx = tr.pos_x * (dst.width as f32 / 1920.0);
    let ty = tr.pos_y * (dst.height as f32 / 1080.0);

    for y in 0..dst.height {
        let dy = y as f32 - cy - ty;
        for x in 0..dst.width {
            let dx = x as f32 - cx - tx;
            let rx = dx * cos_a + dy * sin_a;
            let ry = -dx * sin_a + dy * cos_a;
            let mut sx = rx / sx_scale + scx;
            let mut sy = ry / sy_scale + scy;
            if tr.flip_x {
                sx = src.width as f32 - 1.0 - sx;
            }
            if tr.flip_y {
                sy = src.height as f32 - 1.0 - sy;
            }
            if sx < 0.0 || sy < 0.0 || sx >= src.width as f32 || sy >= src.height as f32 {
                continue;
            }
            let u = sx / src.width as f32;
            let v = sy / src.height as f32;
            if u < crop_l || u > (1.0 - crop_r) || v < crop_t || v > (1.0 - crop_b) {
                continue;
            }
            let f = src.pixel(sx as u32, sy as u32);
            let b = dst.pixel(x, y);
            let alpha = (f32::from(f[3]) / 255.0) * alpha_mul;
            let mut px = [0_u8; 4];
            for c in 0..3 {
                let blended = blend_channel(
                    f32::from(b[c]) / 255.0,
                    f32::from(f[c]) / 255.0,
                    tr.composite_mode,
                );
                px[c] = (blended * 255.0 * alpha + f32::from(b[c]) * (1.0 - alpha))
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
            px[3] = (f32::from(f[3]) * alpha + f32::from(b[3]) * (1.0 - alpha))
                .round()
                .clamp(0.0, 255.0) as u8;
            dst.set_pixel(x, y, px);
        }
    }
}

fn transition_opacity_factor(
    transitions: &[crate::model::Transition],
    track_id: u64,
    clip_start: i64,
    frame: i64,
) -> f32 {
    for tr in transitions {
        if tr.track_id != track_id || tr.duration_frames <= 0 {
            continue;
        }
        let half = (tr.duration_frames / 2).max(1);
        let start = tr.frame.saturating_sub(half);
        let end = tr.frame.saturating_add(half);
        if frame >= start && frame <= end && (clip_start - tr.frame).abs() <= half {
            let t = ((frame - start) as f32 / (end - start).max(1) as f32).clamp(0.0, 1.0);
            if tr.kind.to_ascii_lowercase().contains("dip") {
                return (t * 2.0 - 1.0).abs();
            }
            return t;
        }
    }
    1.0
}

/// Renders one timeline frame at `width x height`:
/// bottom-to-top video track compositing, speed & transform (pos/scale/rotate/crop/opacity),
/// cross-dissolve / dip transitions, per-clip grade, source-in offsets, mute handling,
/// then the global LUT / working-space pipeline.
#[must_use]
pub fn render_timeline_frame(
    source: &mut dyn RenderSource,
    project: &Project,
    frame: i64,
    width: u32,
    height: u32,
    pipeline: &ColorPipeline,
) -> RgbaImage {
    let mut canvas = RgbaImage::new(width.max(1), height.max(1), [0, 0, 0, 255]);
    let mut any_clip = false;
    for track in &project.timeline.tracks {
        if track.kind != TrackKind::Video || track.muted {
            continue;
        }
        for clip in &track.clips {
            if frame < clip.start_frame || frame >= clip.end_frame() {
                continue;
            }
            any_clip = true;
            let local_frame = (frame - clip.start_frame).max(0);
            let effective = clip.eval_transform(local_frame);
            let rel = local_frame as f64;
            let speed = f64::from(effective.speed.clamp(0.05, 16.0));
            let source_frame = clip
                .source_in_frame
                .saturating_add((rel * speed).round() as i64);
            let asset_id = clip.asset_id.unwrap_or(0);
            let frame_image = source
                .frame_at(asset_id, source_frame, canvas.width, canvas.height)
                .unwrap_or_else(|| {
                    generated_pattern(asset_id, source_frame, canvas.width, canvas.height)
                });
            let graded = apply_grade_rgba(&frame_image, &clip.grade);
            let trans_alpha = transition_opacity_factor(
                &project.timeline.transitions,
                track.id,
                clip.start_frame,
                frame,
            );
            let final_opacity = effective.opacity.clamp(0.0, 1.0) * trans_alpha;
            overlay_transformed(&mut canvas, &graded, &effective, final_opacity);
        }
    }
    if !any_clip {
        canvas = generated_pattern(0, frame, canvas.width, canvas.height);
    }
    pipeline.process_image(&canvas)
}

/// Streaming frame encoder abstraction.
pub trait FrameEncoder {
    fn write_frame(&mut self, image: &RgbaImage) -> Result<(), ExportError>;
    fn finish(&mut self) -> Result<(), ExportError>;
}

/// Writes a lossless PNG image sequence (`prefix_000000.png`, ...) into a directory.
#[derive(Debug)]
pub struct PngSequenceEncoder {
    dir: PathBuf,
    prefix: String,
    written: usize,
}

impl PngSequenceEncoder {
    pub fn new(dir: &Path, prefix: &str) -> Result<Self, ExportError> {
        fs::create_dir_all(dir).map_err(|e| ExportError::Io(e.to_string()))?;
        Ok(Self {
            dir: dir.to_path_buf(),
            prefix: prefix.to_owned(),
            written: 0,
        })
    }

    #[must_use]
    pub const fn written_frames(&self) -> usize {
        self.written
    }
}

impl FrameEncoder for PngSequenceEncoder {
    fn write_frame(&mut self, image: &RgbaImage) -> Result<(), ExportError> {
        let expected = (image.width as usize)
            .checked_mul(image.height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| ExportError::Encoder("image dimension overflow".to_owned()))?;
        if image.data.len() != expected || image.width == 0 || image.height == 0 {
            return Err(ExportError::Encoder(
                "RGBA buffer does not match dimensions".to_owned(),
            ));
        }
        let path = self
            .dir
            .join(format!("{}_{:06}.png", self.prefix, self.written));
        let buffer = image::RgbaImage::from_raw(image.width, image.height, image.data.clone())
            .ok_or_else(|| ExportError::Encoder("failed to construct RGBA image".to_owned()))?;
        buffer
            .save_with_format(&path, image::ImageFormat::Png)
            .map_err(|e| ExportError::Encoder(format!("PNG write failed: {e}")))?;
        self.written += 1;
        Ok(())
    }

    fn finish(&mut self) -> Result<(), ExportError> {
        if self.written == 0 {
            return Err(ExportError::Encoder("no frames were written".to_owned()));
        }
        Ok(())
    }
}

/// Real H.264/HEVC/ProRes/DNxHR/AV1/VP9/raw encoder driven by the `ffmpeg` executable over stdin raw RGBA.
#[derive(Debug)]
pub struct FfmpegEncoder {
    child: Child,
    stdin: Option<ChildStdin>,
    output: PathBuf,
    frames_written: usize,
    finished: bool,
    /// Temporary WAV holding the mixed timeline audio for the export range (removed on finish/drop).
    audio_input: Option<PathBuf>,
}

impl FfmpegEncoder {
    pub fn spawn(output: &Path, preset: &ExportPreset) -> Result<Self, ExportError> {
        Self::spawn_with_audio(output, preset, None)
    }

    /// Spawns ffmpeg like [`Self::spawn`], additionally muxing `audio_input` (a PCM WAV file
    /// holding the mixed timeline audio for the export range) as an AAC stream. The encoder
    /// takes ownership of the audio file and removes it on finish, drop or spawn failure.
    pub fn spawn_with_audio(
        output: &Path,
        preset: &ExportPreset,
        audio_input: Option<PathBuf>,
    ) -> Result<Self, ExportError> {
        match Self::spawn_inner(output, preset, audio_input.as_deref()) {
            Ok(encoder) => Ok(encoder),
            Err(err) => {
                if let Some(path) = audio_input {
                    let _ = fs::remove_file(path);
                }
                Err(err)
            }
        }
    }

    fn spawn_inner(
        output: &Path,
        preset: &ExportPreset,
        audio_input: Option<&Path>,
    ) -> Result<Self, ExportError> {
        preset.validate()?;
        let ffmpeg = resolve_tool("ffmpeg").ok_or(ExportError::ToolUnavailable("ffmpeg"))?;
        if let Some(parent) = output.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| ExportError::Io(e.to_string()))?;
        }
        let mut args: Vec<String> = vec![
            "-y".to_owned(),
            "-hide_banner".to_owned(),
            "-loglevel".to_owned(),
            "error".to_owned(),
            "-f".to_owned(),
            "rawvideo".to_owned(),
            "-pix_fmt".to_owned(),
            "rgba".to_owned(),
            "-s".to_owned(),
            format!("{}x{}", preset.width, preset.height),
            "-r".to_owned(),
            preset.fps.to_string(),
            "-i".to_owned(),
            "pipe:0".to_owned(),
        ];
        if let Some(wav) = audio_input {
            args.push("-i".to_owned());
            args.push(wav.to_string_lossy().into_owned());
            args.push("-map".to_owned());
            args.push("0:v:0".to_owned());
            args.push("-map".to_owned());
            args.push("1:a:0".to_owned());
        } else {
            args.push("-an".to_owned());
        }
        let (codec, pix_fmt) = ffmpeg_codec_args(preset);
        args.push("-c:v".to_owned());
        args.push(codec.to_owned());
        args.push("-pix_fmt".to_owned());
        args.push(pix_fmt.to_owned());
        args.push("-b:v".to_owned());
        args.push(format!("{}k", preset.video_bitrate_kbps));
        if audio_input.is_some() {
            args.push("-c:a".to_owned());
            args.push("aac".to_owned());
            args.push("-b:a".to_owned());
            args.push("192k".to_owned());
            args.push("-ar".to_owned());
            args.push(preset.sample_rate.max(1).to_string());
            args.push("-ac".to_owned());
            args.push(preset.channels.max(1).to_string());
        }
        if let Some(fmt) = container_muxer(preset.container) {
            args.push("-f".to_owned());
            args.push(fmt.to_owned());
        }
        if matches!(
            preset.container,
            ContainerFormat::Mp4 | ContainerFormat::Mov
        ) {
            args.push("-movflags".to_owned());
            args.push("+faststart".to_owned());
        }
        args.push(output.to_string_lossy().into_owned());
        let mut child = Command::new(ffmpeg)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| ExportError::Io(e.to_string()))?;
        let stdin = child.stdin.take();
        Ok(Self {
            child,
            stdin,
            output: output.to_path_buf(),
            frames_written: 0,
            finished: false,
            audio_input: audio_input.map(Path::to_path_buf),
        })
    }

    #[must_use]
    pub const fn frames_written(&self) -> usize {
        self.frames_written
    }
}

fn ffmpeg_codec_args(preset: &ExportPreset) -> (&'static str, &'static str) {
    match preset.codec {
        CodecFamily::ProRes => ("prores_ks", "yuv422p10le"),
        CodecFamily::DnxHr => ("dnxhd", "yuv422p10le"),
        CodecFamily::Hevc => (
            "libx265",
            if matches!(preset.bit_depth, BitDepth::Bit10 | BitDepth::Bit12) {
                "yuv420p10le"
            } else {
                "yuv420p"
            },
        ),
        CodecFamily::Av1 => ("libaom-av1", "yuv420p"),
        CodecFamily::Vp9 => ("libvpx-vp9", "yuv420p"),
        CodecFamily::Raw => ("rawvideo", "rgba"),
        CodecFamily::Pcm => ("pcm_s16le", "s16le"),
        CodecFamily::H264 | CodecFamily::Unknown => (
            "libx264",
            if matches!(preset.bit_depth, BitDepth::Bit10 | BitDepth::Bit12) {
                "yuv420p10le"
            } else {
                "yuv420p"
            },
        ),
    }
}

fn container_muxer(container: ContainerFormat) -> Option<&'static str> {
    match container {
        ContainerFormat::Mov => Some("mov"),
        ContainerFormat::Mp4 => Some("mp4"),
        ContainerFormat::Mkv => Some("matroska"),
        ContainerFormat::Avi => Some("avi"),
        ContainerFormat::Mxf => Some("mxf"),
        ContainerFormat::Wav => Some("wav"),
        ContainerFormat::PngSequence | ContainerFormat::Unknown => None,
    }
}

impl FrameEncoder for FfmpegEncoder {
    fn write_frame(&mut self, image: &RgbaImage) -> Result<(), ExportError> {
        let expected = (image.width as usize)
            .checked_mul(image.height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| ExportError::Encoder("image dimension overflow".to_owned()))?;
        if image.data.len() != expected {
            return Err(ExportError::Encoder(
                "RGBA buffer does not match dimensions".to_owned(),
            ));
        }
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| ExportError::Encoder("ffmpeg stdin already closed".to_owned()))?;
        stdin
            .write_all(&image.data)
            .map_err(|e| ExportError::Encoder(format!("ffmpeg stdin write failed: {e}")))?;
        self.frames_written += 1;
        Ok(())
    }

    fn finish(&mut self) -> Result<(), ExportError> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        drop(self.stdin.take());
        let mut stderr_text = String::new();
        if let Some(mut stderr) = self.child.stderr.take() {
            let mut buf = Vec::new();
            let _ = stderr.by_ref().take(64 * 1024).read_to_end(&mut buf);
            stderr_text = String::from_utf8_lossy(&buf).trim().to_owned();
        }
        let status = self
            .child
            .wait()
            .map_err(|e| ExportError::Io(e.to_string()))?;
        if let Some(path) = self.audio_input.take() {
            let _ = fs::remove_file(path);
        }
        if !status.success() {
            return Err(ExportError::FfmpegFailed(if stderr_text.is_empty() {
                format!("ffmpeg exited with {status}")
            } else {
                stderr_text
            }));
        }
        if self.frames_written == 0 {
            return Err(ExportError::Encoder("no frames were written".to_owned()));
        }
        if !self.output.is_file() {
            return Err(ExportError::Encoder(format!(
                "ffmpeg reported success but {} was not created",
                self.output.display()
            )));
        }
        Ok(())
    }
}

impl Drop for FfmpegEncoder {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(path) = self.audio_input.take() {
            let _ = fs::remove_file(path);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportSourceMode {
    Synthetic,
    Media,
}

/// One queued export. `project`, `preset` and range are snapshotted at submission time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportJob {
    pub label: String,
    pub project: Project,
    pub preset: ExportPreset,
    pub output: PathBuf,
    pub start_frame: i64,
    pub end_frame: i64,
    pub source_mode: ExportSourceMode,
}

impl ExportJob {
    pub fn validate(&self) -> Result<(), ExportError> {
        self.preset.validate()?;
        if self.start_frame < 0 || self.end_frame < self.start_frame {
            return Err(ExportError::InvalidRange(format!(
                "range {}..={} is invalid",
                self.start_frame, self.end_frame
            )));
        }
        let count = self
            .end_frame
            .saturating_sub(self.start_frame)
            .saturating_add(1);
        if count <= 0 || count > MAX_EXPORT_FRAMES {
            return Err(ExportError::InvalidRange(format!(
                "frame count {count} exceeds limit {MAX_EXPORT_FRAMES}"
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobStatus {
    pub id: u64,
    pub label: String,
    pub state: JobState,
    pub frames_done: i64,
    pub total_frames: i64,
    pub progress: f32,
    pub output: Option<PathBuf>,
    pub error: Option<String>,
}

struct QueueState {
    pending: VecDeque<(u64, ExportJob)>,
    statuses: BTreeMap<u64, JobStatus>,
    cancel: BTreeSet<u64>,
    shutdown: bool,
}

/// Bounded multi-worker render queue. All state changes broadcast on one condvar so callers can
/// wait on progress/completion; worker count is clamped to `1..=MAX_RENDER_WORKERS`.
pub struct RenderQueue {
    shared: Arc<(Mutex<QueueState>, Condvar)>,
    next_id: AtomicU64,
    workers: Vec<JoinHandle<()>>,
    shutdown: Arc<AtomicBool>,
}

impl fmt::Debug for RenderQueue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenderQueue")
            .field("next_id", &self.next_id.load(Ordering::SeqCst))
            .field("workers", &self.workers.len())
            .finish_non_exhaustive()
    }
}

impl RenderQueue {
    #[must_use]
    pub fn new(worker_count: usize) -> Self {
        let shared = Arc::new((
            Mutex::new(QueueState {
                pending: VecDeque::new(),
                statuses: BTreeMap::new(),
                cancel: BTreeSet::new(),
                shutdown: false,
            }),
            Condvar::new(),
        ));
        let shutdown = Arc::new(AtomicBool::new(false));
        let workers_count = worker_count.clamp(1, MAX_RENDER_WORKERS);
        let mut workers = Vec::with_capacity(workers_count);
        for idx in 0..workers_count {
            let shared = Arc::clone(&shared);
            let shutdown = Arc::clone(&shutdown);
            let handle = thread::Builder::new()
                .name(format!("prismlab-render-{idx}"))
                .spawn(move || worker_loop(&shared, &shutdown))
                .ok();
            if let Some(handle) = handle {
                workers.push(handle);
            }
        }
        Self {
            shared,
            next_id: AtomicU64::new(1),
            workers,
            shutdown,
        }
    }

    /// Queues a job after validating preset and range.
    pub fn submit(&self, job: ExportJob) -> Result<u64, ExportError> {
        job.validate()?;
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let total = job
            .end_frame
            .saturating_sub(job.start_frame)
            .saturating_add(1);
        let status = JobStatus {
            id,
            label: job.label.clone(),
            state: JobState::Queued,
            frames_done: 0,
            total_frames: total,
            progress: 0.0,
            output: None,
            error: None,
        };
        let (lock, cv) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
        if state.shutdown {
            return Err(ExportError::Cancelled);
        }
        state.statuses.insert(id, status);
        state.pending.push_back((id, job));
        cv.notify_all();
        Ok(id)
    }

    #[must_use]
    pub fn job_status(&self, id: u64) -> Option<JobStatus> {
        let (lock, _) = &*self.shared;
        let state = lock.lock().unwrap_or_else(PoisonError::into_inner);
        state.statuses.get(&id).cloned()
    }

    #[must_use]
    pub fn all_jobs(&self) -> Vec<JobStatus> {
        let (lock, _) = &*self.shared;
        let state = lock.lock().unwrap_or_else(PoisonError::into_inner);
        state.statuses.values().cloned().collect()
    }

    /// Cancels a queued or running job. Returns false if the job id is unknown or already finished.
    pub fn cancel(&self, id: u64) -> bool {
        let (lock, cv) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(status) = state.statuses.get_mut(&id) else {
            return false;
        };
        if matches!(
            status.state,
            JobState::Done | JobState::Failed | JobState::Cancelled
        ) {
            return false;
        }
        if status.state == JobState::Queued {
            state.pending.retain(|(job_id, _)| *job_id != id);
            if let Some(status) = state.statuses.get_mut(&id) {
                status.state = JobState::Cancelled;
                status.error = Some("cancelled before start".to_owned());
            }
            cv.notify_all();
            return true;
        }
        state.cancel.insert(id);
        cv.notify_all();
        true
    }

    /// Waits until `id` reaches a terminal state or `timeout` elapses.
    #[must_use]
    pub fn wait_for(&self, id: u64, timeout: Duration) -> Option<JobStatus> {
        let (lock, cv) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            let status = state.statuses.get(&id).cloned()?;
            if matches!(
                status.state,
                JobState::Done | JobState::Failed | JobState::Cancelled
            ) {
                return Some(status);
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Some(status);
            };
            let (next, _) = cv
                .wait_timeout(state, remaining)
                .unwrap_or_else(PoisonError::into_inner);
            state = next;
        }
    }

    /// Waits until no jobs are queued or running, or `timeout` elapses.
    #[must_use]
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let (lock, cv) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            let active = state
                .statuses
                .values()
                .any(|s| matches!(s.state, JobState::Queued | JobState::Running));
            if !active {
                return true;
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (next, _) = cv
                .wait_timeout(state, remaining)
                .unwrap_or_else(PoisonError::into_inner);
            state = next;
        }
    }
}

impl Drop for RenderQueue {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        {
            let (lock, cv) = &*self.shared;
            let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
            state.shutdown = true;
            for status in state.statuses.values_mut() {
                if matches!(status.state, JobState::Queued | JobState::Running) {
                    status.state = JobState::Cancelled;
                }
            }
            state.pending.clear();
            cv.notify_all();
        }
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }
}

fn set_running(shared: &(Mutex<QueueState>, Condvar), id: u64) -> bool {
    let (lock, cv) = shared;
    let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
    if state.cancel.remove(&id) {
        if let Some(status) = state.statuses.get_mut(&id) {
            status.state = JobState::Cancelled;
            status.error = Some("cancelled".to_owned());
        }
        cv.notify_all();
        return false;
    }
    if let Some(status) = state.statuses.get_mut(&id) {
        status.state = JobState::Running;
    }
    cv.notify_all();
    true
}

fn update_progress(shared: &(Mutex<QueueState>, Condvar), id: u64, frames_done: i64) {
    let (lock, cv) = shared;
    let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(status) = state.statuses.get_mut(&id) {
        status.frames_done = frames_done;
        status.progress = if status.total_frames > 0 {
            (frames_done as f32 / status.total_frames as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
    }
    cv.notify_all();
}

fn is_cancelled(shared: &(Mutex<QueueState>, Condvar), id: u64) -> bool {
    let (lock, _) = shared;
    let state = lock.lock().unwrap_or_else(PoisonError::into_inner);
    state.cancel.contains(&id)
}

fn finish_job(
    shared: &(Mutex<QueueState>, Condvar),
    id: u64,
    result: &Result<PathBuf, ExportError>,
) {
    let (lock, cv) = shared;
    let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(status) = state.statuses.get_mut(&id) {
        match result {
            Ok(output) => {
                status.state = JobState::Done;
                status.frames_done = status.total_frames;
                status.progress = 1.0;
                status.output = Some(output.clone());
                status.error = None;
            }
            Err(ExportError::Cancelled) => {
                status.state = JobState::Cancelled;
                status.error = Some("cancelled".to_owned());
            }
            Err(err) => {
                status.state = JobState::Failed;
                status.error = Some(err.to_string());
            }
        }
    }
    state.cancel.remove(&id);
    cv.notify_all();
}

fn worker_loop(shared: &Arc<(Mutex<QueueState>, Condvar)>, shutdown: &Arc<AtomicBool>) {
    loop {
        let next = {
            let (lock, cv) = &**shared;
            let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if shutdown.load(Ordering::SeqCst) || state.shutdown {
                    return;
                }
                if let Some(job) = state.pending.pop_front() {
                    break Some(job);
                }
                let (guard, _) = cv
                    .wait_timeout(state, Duration::from_millis(20))
                    .unwrap_or_else(PoisonError::into_inner);
                state = guard;
            }
        };
        let Some((id, job)) = next else {
            continue;
        };
        if !set_running(shared, id) {
            continue;
        }
        let result = execute_export_job(&job, shared, id, shutdown);
        finish_job(shared, id, &result);
    }
}

fn execute_export_job(
    job: &ExportJob,
    shared: &(Mutex<QueueState>, Condvar),
    id: u64,
    shutdown: &AtomicBool,
) -> Result<PathBuf, ExportError> {
    job.validate()?;
    let png = job.preset.container == ContainerFormat::PngSequence
        || job
            .output
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("png"));

    // Task 6.3: encode single-file outputs to a temp path and rename only on clean finish,
    // so cancelled or failed renders never leave a half-written file looking valid.
    let target_ext = job
        .output
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mp4");
    let tmp_output = if png {
        job.output.clone()
    } else {
        // Keep the real container extension last so Media Foundation / ffmpeg picks the right muxer.
        let stem = job
            .output
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("output");
        job.output
            .with_file_name(format!("{stem}.prismlab_tmp.{target_ext}"))
    };

    // Mixed timeline audio for this export range, written to a temporary WAV that the ffmpeg
    // encoder muxes as AAC. Missing audio (no audio-bearing clips / decode failure) simply
    // produces a video-only file as before.
    let audio_wav = if png {
        None
    } else {
        build_export_audio(&job.project, &job.preset, job.start_frame, job.end_frame).and_then(
            |pcm| {
                let bytes = crate::audio::encode_wav_pcm16(&pcm).ok()?;
                let path = tmp_output.with_file_name(format!(
                    "{}.audio.wav",
                    tmp_output
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("prismlab_tmp")
                ));
                fs::write(&path, bytes).ok()?;
                Some(path)
            },
        )
    };

    let mut encoder: Box<dyn FrameEncoder> = if png {
        Box::new(PngSequenceEncoder::new(&job.output, "frame")?)
    } else {
        match FfmpegEncoder::spawn_with_audio(&tmp_output, &job.preset, audio_wav) {
            Ok(enc) => Box::new(enc),
            Err(ff_err) => {
                #[cfg(windows)]
                {
                    if matches!(
                        job.preset.container,
                        ContainerFormat::Mp4 | ContainerFormat::Mov
                    ) && matches!(job.preset.codec, CodecFamily::H264 | CodecFamily::Hevc)
                    {
                        let audio_arg =
                            build_windows_export_audio(&job.project, &job.preset, job.start_frame);
                        Box::new(crate::native::win_media::WmfEncoder::new(
                            &tmp_output,
                            &job.preset,
                            audio_arg,
                        )?)
                    } else {
                        return Err(ff_err);
                    }
                }
                #[cfg(not(windows))]
                {
                    return Err(ff_err);
                }
            }
        }
    };
    let mut source: Box<dyn RenderSource> = match job.source_mode {
        ExportSourceMode::Synthetic => Box::new(SyntheticRenderSource),
        ExportSourceMode::Media => Box::new(FfmpegRenderSource::from_project(&job.project)),
    };
    // Task 6.1: load the project LUT into the export render graph so export matches viewer.
    let mut pipeline = ColorPipeline::default();
    if let Some(lut_path) = &job.project.lut_path
        && let Ok(lut) = crate::color::Lut3d::load(Path::new(lut_path))
    {
        pipeline.lut = Some(lut);
    }
    let total = job
        .end_frame
        .saturating_sub(job.start_frame)
        .saturating_add(1);
    let mut done = 0_i64;
    for frame in job.start_frame..=job.end_frame {
        if shutdown.load(Ordering::SeqCst) || is_cancelled(shared, id) {
            drop(encoder);
            if !png {
                let _ = fs::remove_file(&tmp_output);
            }
            return Err(ExportError::Cancelled);
        }
        let image = render_timeline_frame(
            &mut *source,
            &job.project,
            frame,
            job.preset.width,
            job.preset.height,
            &pipeline,
        );
        if let Err(err) = encoder.write_frame(&image) {
            drop(encoder);
            if !png {
                let _ = fs::remove_file(&tmp_output);
            }
            return Err(err);
        }
        done += 1;
        if done == 1 || done == total || done % 4 == 0 {
            update_progress(shared, id, done);
        }
    }
    if let Err(err) = encoder.finish() {
        drop(encoder);
        if !png {
            let _ = fs::remove_file(&tmp_output);
        }
        return Err(err);
    }
    drop(encoder);
    if !png {
        fs::rename(&tmp_output, &job.output)
            .map_err(|e| ExportError::Io(format!("rename {}: {e}", job.output.display())))?;
    }
    update_progress(shared, id, total);
    Ok(job.output.clone())
}

/// Loads PCM audio for every audio-bearing asset in the project. WAV files are parsed directly;
/// other containers are decoded through ffmpeg (falling back to Media Foundation on Windows
/// when ffmpeg is unavailable).
fn load_project_audio(project: &Project) -> HashMap<u64, crate::audio::PcmBuffer> {
    let mut media_audio: HashMap<u64, crate::audio::PcmBuffer> = HashMap::new();
    for asset in &project.media_pool {
        if !asset.has_audio {
            continue;
        }
        let Some(path) = asset.path.as_deref() else {
            continue;
        };
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if ext == "wav"
            && let Ok(pcm) = crate::audio::load_wav_file(path)
        {
            media_audio.insert(asset.id, pcm);
            continue;
        }
        if let Ok(mut dec) = FfmpegSubprocessAdapter::open(path)
            && let Ok(decoded) = dec.decode_all_audio()
            && !decoded.samples.is_empty()
        {
            media_audio.insert(
                asset.id,
                crate::audio::PcmBuffer {
                    sample_rate: decoded.sample_rate_hz.max(1),
                    channels: decoded.channels.max(1),
                    samples: decoded.samples,
                },
            );
            continue;
        }
        #[cfg(windows)]
        if let Ok(mut dec) = crate::native::win_media::WmfDecoder::open(path)
            && let Ok(decoded) = dec.decode_all_audio()
            && !decoded.samples.is_empty()
        {
            media_audio.insert(
                asset.id,
                crate::audio::PcmBuffer {
                    sample_rate: decoded.sample_rate_hz.max(1),
                    channels: decoded.channels.max(1),
                    samples: decoded.samples,
                },
            );
        }
    }
    media_audio
}

/// Mixes the project's audio tracks and slices the result to the export range
/// (`start_frame..=end_frame`), ready to be encoded as a WAV and muxed into the output file.
fn build_export_audio(
    project: &Project,
    preset: &ExportPreset,
    start_frame: i64,
    end_frame: i64,
) -> Option<crate::audio::PcmBuffer> {
    let media_audio = load_project_audio(project);
    if media_audio.is_empty() {
        return None;
    }
    let sample_rate = preset.sample_rate.max(1);
    let channels = preset.channels.max(1);
    let mixed = crate::audio::mix_timeline_audio(project, &media_audio, sample_rate, channels);
    let total_frames = mixed.frames();
    if total_frames == 0 {
        return None;
    }
    let fps = f64::from(project.timeline.fps.max(1));
    let start_idx = (((start_frame.max(0) as f64 / fps) * f64::from(sample_rate)).round() as usize)
        .min(total_frames);
    let export_frames = end_frame
        .saturating_sub(start_frame)
        .saturating_add(1)
        .max(0) as f64;
    let wanted = (((export_frames / fps) * f64::from(sample_rate)).round() as usize)
        .min(total_frames.saturating_sub(start_idx));
    if wanted == 0 {
        return None;
    }
    let ch = usize::from(channels);
    let samples = mixed
        .samples
        .get(start_idx * ch..(start_idx + wanted) * ch)?
        .to_vec();
    Some(crate::audio::PcmBuffer {
        sample_rate,
        channels,
        samples,
    })
}

#[cfg(windows)]
fn build_windows_export_audio(
    project: &Project,
    preset: &ExportPreset,
    start_frame: i64,
) -> Option<(crate::audio::PcmBuffer, usize)> {
    let media_audio = load_project_audio(project);
    if media_audio.is_empty() {
        return None;
    }
    let sample_rate = preset.sample_rate.max(1);
    let channels = preset.channels.max(1);
    let mixed = crate::audio::mix_timeline_audio(project, &media_audio, sample_rate, channels);
    if mixed.samples.is_empty() {
        return None;
    }
    let fps = f64::from(project.timeline.fps.max(1));
    let start_sample_frame =
        ((start_frame.max(0) as f64 / fps) * f64::from(sample_rate)).round() as usize;
    Some((mixed, start_sample_frame))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Clip, ClipTransform, ColorGrade, CompositeMode, Timeline, Track};

    struct SolidSource {
        color: [u8; 4],
    }

    impl RenderSource for SolidSource {
        fn frame_at(
            &mut self,
            _asset_id: u64,
            _source_frame: i64,
            width: u32,
            height: u32,
        ) -> Option<RgbaImage> {
            Some(RgbaImage::new(width, height, self.color))
        }
    }

    fn make_test_project(clip: Clip) -> Project {
        Project {
            schema_version: crate::model::PROJECT_SCHEMA_VERSION,
            name: "Step4Parity".to_owned(),
            media_pool: Vec::new(),
            timeline: Timeline {
                name: "Main".to_owned(),
                fps: 24,
                playhead_frame: 0,
                mark_in: None,
                mark_out: None,
                tracks: vec![Track {
                    id: 1,
                    name: "V1".to_owned(),
                    kind: TrackKind::Video,
                    muted: false,
                    solo: false,
                    locked: false,
                    clips: vec![clip],
                }],
                markers: Vec::new(),
                transitions: Vec::new(),
            },
            lut_path: None,
            selected_lut: None,
            extra_timelines: Vec::new(),
            active_timeline_idx: 0,
        }
    }

    #[test]
    fn render_timeline_frame_is_deterministic_with_title_grade_and_transform() {
        let clip = Clip {
            id: 1,
            asset_id: Some(42),
            linked_clip_id: None,
            title_text: Some("Opening Title".to_owned()),
            name: "Hero".to_owned(),
            track_id: 1,
            start_frame: 0,
            duration_frames: 48,
            source_in_frame: 0,
            color_hex: "#4488cc".to_owned(),
            grade: ColorGrade {
                lift: 0.05,
                gamma: 0.02,
                gain: 1.1,
                offset: 0.0,
                contrast: 1.05,
                saturation: 1.1,
            },
            transform: ClipTransform {
                pos_x: 40.0,
                pos_y: -20.0,
                scale_x: 0.8,
                scale_y: 0.8,
                rotation_deg: 5.0,
                crop_left: 0.05,
                crop_right: 0.05,
                opacity: 0.85,
                composite_mode: CompositeMode::Screen,
                flip_x: true,
                ..ClipTransform::default()
            },
            keyframes: Vec::new(),
            selected_lut: None,
            transition_spec: None,
            node_graph: None,
        };
        let project = make_test_project(clip);
        let pipeline = ColorPipeline::default();
        let mut src_a = SolidSource {
            color: [120, 80, 200, 255],
        };
        let mut src_b = SolidSource {
            color: [120, 80, 200, 255],
        };

        let frame_a = render_timeline_frame(&mut src_a, &project, 12, 64, 36, &pipeline);
        let frame_b = render_timeline_frame(&mut src_b, &project, 12, 64, 36, &pipeline);

        assert_eq!(frame_a.width, frame_b.width);
        assert_eq!(frame_a.height, frame_b.height);
        assert_eq!(frame_a.data, frame_b.data);
    }

    #[test]
    fn composite_modes_blend_channels_correctly() {
        assert!((blend_channel(0.2, 0.7, CompositeMode::Normal) - 0.7).abs() < 1e-6);
        assert!((blend_channel(0.6, 0.7, CompositeMode::Add) - 1.0).abs() < 1e-6);
        assert!((blend_channel(0.5, 0.4, CompositeMode::Multiply) - 0.2).abs() < 1e-6);
        assert!((blend_channel(0.5, 0.5, CompositeMode::Screen) - 0.75).abs() < 1e-6);
        assert!((blend_channel(0.25, 0.5, CompositeMode::Overlay) - 0.25).abs() < 1e-6);
        assert!((blend_channel(0.3, 0.8, CompositeMode::Darken) - 0.3).abs() < 1e-6);
        assert!((blend_channel(0.3, 0.8, CompositeMode::Lighten) - 0.8).abs() < 1e-6);
        assert!((blend_channel(0.5, 0.5, CompositeMode::SoftLight) - 0.5).abs() < 1e-6);
    }
}
