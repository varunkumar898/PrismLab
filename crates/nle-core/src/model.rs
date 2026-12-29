use crate::ffi::{ColorInfo, RationalFps};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;
use std::path::PathBuf;

/// Studio workflow pages using PrismLab's own naming.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Page {
    Media,
    Cut,
    Edit,
    #[serde(alias = "compose")]
    Fusion,
    Color,
    #[serde(alias = "audio")]
    Fairlight,
    #[serde(alias = "export")]
    Deliver,
    Plugins,
}

impl Page {
    pub const ALL: [Self; 8] = [
        Self::Media,
        Self::Cut,
        Self::Edit,
        Self::Fusion,
        Self::Color,
        Self::Fairlight,
        Self::Deliver,
        Self::Plugins,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Media => "Media",
            Self::Cut => "Cut",
            Self::Edit => "Edit",
            Self::Fusion => "Compose",
            Self::Color => "Color",
            Self::Fairlight => "Audio",
            Self::Deliver => "Export",
            Self::Plugins => "Plugins",
        }
    }

    #[must_use]
    pub const fn shortcut_hint(self) -> &'static str {
        match self {
            Self::Media => "Shift+2",
            Self::Cut => "Shift+3",
            Self::Edit => "Shift+4",
            Self::Fusion => "Shift+5",
            Self::Color => "Shift+6",
            Self::Fairlight => "Shift+7",
            Self::Deliver => "Shift+8",
            Self::Plugins => "Shift+9",
        }
    }
}

/// Active timeline editing tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Select,
    Blade,
}

/// Active viewer focus toggled with `Q`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewerFocus {
    Source,
    Timeline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackKind {
    Video,
    Audio,
}

/// Default SMPTE timeline start hour (`01:00:00:00`).
pub const DEFAULT_TIMELINE_START_HOUR: i64 = 1;

/// Rational frame-based timecode helper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timecode {
    pub fps: u32,
}

impl Timecode {
    #[must_use]
    pub fn format_frames(self, frame: i64) -> String {
        let fps = i64::from(self.fps.max(1));
        let safe = frame.max(0);
        let frames = safe % fps;
        let total_secs = safe / fps;
        let secs = total_secs % 60;
        let total_mins = total_secs / 60;
        let mins = total_mins % 60;
        let hours = total_mins / 60;
        format!("{hours:02}:{mins:02}:{secs:02}:{frames:02}")
    }

    /// Formats a zero-based timeline frame with an SMPTE hour offset (e.g. `01:00:00:00`).
    #[must_use]
    pub fn format_timeline_frames(self, frame: i64, start_hour: i64) -> String {
        let fps = i64::from(self.fps.max(1));
        let offset = start_hour.max(0).saturating_mul(3600).saturating_mul(fps);
        self.format_frames(frame.max(0).saturating_add(offset))
    }

    /// Formats a frame index as SMPTE 29.97 drop-frame timecode (`HH:MM:SS;FF`).
    #[must_use]
    pub fn format_drop_frame_2997(frame: i64, start_hour: i64) -> String {
        const DROP_FRAMES: i64 = 2;
        const FRAMES_PER_10_MIN: i64 = 17_982;
        const FRAMES_PER_MIN: i64 = 1_798;
        let offset = start_hour.max(0).saturating_mul(107_892);
        let mut f = frame.max(0).saturating_add(offset);
        let d = f / FRAMES_PER_10_MIN;
        let m = f % FRAMES_PER_10_MIN;
        if m > DROP_FRAMES {
            f += DROP_FRAMES * 9 * d + DROP_FRAMES * ((m - DROP_FRAMES) / FRAMES_PER_MIN);
        } else {
            f += DROP_FRAMES * 9 * d;
        }
        let frames = f % 30;
        let secs = (f / 30) % 60;
        let mins = (f / 1_800) % 60;
        let hours = f / 108_000;
        format!("{hours:02}:{mins:02}:{secs:02};{frames:02}")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorGrade {
    pub lift: f32,
    pub gamma: f32,
    pub gain: f32,
    pub offset: f32,
    pub contrast: f32,
    pub saturation: f32,
}

impl Default for ColorGrade {
    fn default() -> Self {
        Self {
            lift: 0.0,
            gamma: 0.0,
            gain: 1.0,
            offset: 0.0,
            contrast: 1.0,
            saturation: 1.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipTransform {
    pub pos_x: f32,
    pub pos_y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub rotation_deg: f32,
    pub crop_left: f32,
    pub crop_right: f32,
    pub crop_top: f32,
    pub crop_bottom: f32,
    pub opacity: f32,
    pub speed: f32,
    pub volume_db: f32,
}

impl Default for ClipTransform {
    fn default() -> Self {
        Self {
            pos_x: 0.0,
            pos_y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            rotation_deg: 0.0,
            crop_left: 0.0,
            crop_right: 0.0,
            crop_top: 0.0,
            crop_bottom: 0.0,
            opacity: 1.0,
            speed: 1.0,
            volume_db: 0.0,
        }
    }
}

/// Reads a keyframe-able parameter (`KEYFRAME_PARAMS` key) from a transform.
#[must_use]
pub fn transform_param(tr: &ClipTransform, key: &str) -> Option<f32> {
    match key {
        "pos_x" => Some(tr.pos_x),
        "pos_y" => Some(tr.pos_y),
        "scale_x" => Some(tr.scale_x),
        "scale_y" => Some(tr.scale_y),
        "rotation" => Some(tr.rotation_deg),
        "opacity" => Some(tr.opacity),
        "crop_left" => Some(tr.crop_left),
        "crop_right" => Some(tr.crop_right),
        "crop_top" => Some(tr.crop_top),
        "crop_bottom" => Some(tr.crop_bottom),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transition {
    pub id: u64,
    pub track_id: u64,
    pub frame: i64,
    pub duration_frames: i64,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: u64,
    #[serde(default)]
    pub asset_id: Option<u64>,
    #[serde(default)]
    pub linked_clip_id: Option<u64>,
    #[serde(default)]
    pub title_text: Option<String>,
    pub name: String,
    pub track_id: u64,
    pub start_frame: i64,
    pub duration_frames: i64,
    pub source_in_frame: i64,
    pub color_hex: String,
    pub grade: ColorGrade,
    #[serde(default)]
    pub transform: ClipTransform,
    /// Per-parameter keyframes stored as `(parameter, frame, value)`.
    #[serde(default)]
    pub keyframes: Vec<(String, i64, f32)>,
}

/// Animatable clip parameters stored in [`Clip::keyframes`] as `(param_key, clip_local_frame, value)`.
pub const KEYFRAME_PARAMS: [(&str, &str); 10] = [
    ("pos_x", "Pos X"),
    ("pos_y", "Pos Y"),
    ("scale_x", "Scale X"),
    ("scale_y", "Scale Y"),
    ("rotation", "Rotate"),
    ("opacity", "Opacity"),
    ("crop_left", "Crop L"),
    ("crop_right", "Crop R"),
    ("crop_top", "Crop T"),
    ("crop_bottom", "Crop B"),
];

impl Clip {
    #[must_use]
    pub const fn end_frame(&self) -> i64 {
        self.start_frame.saturating_add(self.duration_frames)
    }

    /// Returns true when at least one keyframe exists for `param`.
    #[must_use]
    pub fn has_keyframes(&self, param: &str) -> bool {
        self.keyframes.iter().any(|(p, _, _)| p == param)
    }

    /// Returns the value of a keyframe exactly at `frame` (clip-local) for `param`, if present.
    #[must_use]
    pub fn keyframe_at(&self, param: &str, frame: i64) -> Option<f32> {
        self.keyframes
            .iter()
            .find(|(p, f, _)| p == param && *f == frame)
            .map(|(_, _, v)| *v)
    }

    /// Evaluates keyframes at the given clip-local frame for a specific parameter.
    /// Returns the keyframe value at `frame`, clamped to first/last keyframe values.
    /// If no keyframes exist for this parameter, returns 0.0.
    #[must_use]
    pub fn eval_parameter(&self, param: &str, frame: i64) -> f32 {
        let mut keys: Vec<(i64, f32)> = self
            .keyframes
            .iter()
            .filter(|(p, _, _)| p == param)
            .map(|(_, f, v)| (*f, *v))
            .collect();

        if keys.is_empty() {
            return 0.0;
        }

        keys.sort_by_key(|(f, _)| *f);

        if frame <= keys[0].0 {
            return keys[0].1;
        }
        let Some(&(last_f, last_v)) = keys.last() else {
            return 0.0;
        };
        if frame >= last_f {
            return last_v;
        }
        for pair in keys.windows(2) {
            let (f0, v0) = pair[0];
            let (f1, v1) = pair[1];
            if frame >= f0 && frame <= f1 {
                if f1 == f0 {
                    return v1;
                }
                let t = (frame - f0) as f32 / (f1 - f0) as f32;
                return v0 + (v1 - v0) * t;
            }
        }
        0.0
    }

    /// Evaluates the clip's effective transform at `local_frame` (frames since clip start).
    /// Static transform values are used for any parameter without keyframes; animated
    /// parameters are linearly interpolated between their surrounding keyframes.
    #[must_use]
    pub fn eval_transform(&self, local_frame: i64) -> ClipTransform {
        let mut tr = self.transform.clone();
        if self.has_keyframes("pos_x") {
            tr.pos_x = self.eval_parameter("pos_x", local_frame);
        }
        if self.has_keyframes("pos_y") {
            tr.pos_y = self.eval_parameter("pos_y", local_frame);
        }
        if self.has_keyframes("scale_x") {
            tr.scale_x = self.eval_parameter("scale_x", local_frame);
        }
        if self.has_keyframes("scale_y") {
            tr.scale_y = self.eval_parameter("scale_y", local_frame);
        }
        if self.has_keyframes("rotation") {
            tr.rotation_deg = self.eval_parameter("rotation", local_frame);
        }
        if self.has_keyframes("opacity") {
            tr.opacity = self.eval_parameter("opacity", local_frame);
        }
        if self.has_keyframes("crop_left") {
            tr.crop_left = self.eval_parameter("crop_left", local_frame);
        }
        if self.has_keyframes("crop_right") {
            tr.crop_right = self.eval_parameter("crop_right", local_frame);
        }
        if self.has_keyframes("crop_top") {
            tr.crop_top = self.eval_parameter("crop_top", local_frame);
        }
        if self.has_keyframes("crop_bottom") {
            tr.crop_bottom = self.eval_parameter("crop_bottom", local_frame);
        }
        tr
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: u64,
    pub name: String,
    pub kind: TrackKind,
    pub muted: bool,
    /// Audio solo state. When any audio track is soloed, only soloed (and unmuted) audio tracks
    /// contribute to monitor/export mixes.
    #[serde(default)]
    pub solo: bool,
    pub locked: bool,
    pub clips: Vec<Clip>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    pub id: u64,
    pub frame: i64,
    pub label: String,
    pub color_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaAsset {
    pub id: u64,
    pub name: String,
    pub duration_frames: i64,
    pub resolution: String,
    pub codec: String,
    pub fps: u32,
    /// Absolute or project-relative media location. Missing files are reported as offline and can be relinked.
    #[serde(default)]
    pub path: Option<PathBuf>,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub fps_rational: Option<RationalFps>,
    #[serde(default)]
    pub color: Option<ColorInfo>,
    #[serde(default)]
    pub has_audio: bool,
    #[serde(default)]
    pub sample_rate_hz: u32,
    #[serde(default)]
    pub channels: u16,
    #[serde(default)]
    pub proxy_path: Option<PathBuf>,
}

impl MediaAsset {
    /// True when the asset points at a file that currently exists on disk.
    #[must_use]
    pub fn is_online(&self) -> bool {
        self.path.as_ref().is_some_and(|path| path.is_file())
    }

    /// Effective stream profile used by the lossless-first export planner.
    #[must_use]
    pub fn stream_profile(&self) -> crate::media_engine::StreamProfile {
        use crate::media_engine::{BitDepth, CodecFamily, ContainerFormat, StreamProfile};
        let codec_text = self.codec.to_ascii_lowercase();
        let codec = if codec_text.contains("prores") {
            CodecFamily::ProRes
        } else if codec_text.contains("dnx") {
            CodecFamily::DnxHr
        } else if codec_text.contains("hevc")
            || codec_text.contains("h265")
            || codec_text.contains("h.265")
        {
            CodecFamily::Hevc
        } else if codec_text.contains("av1") {
            CodecFamily::Av1
        } else if codec_text.contains("vp9") {
            CodecFamily::Vp9
        } else if codec_text.contains("h264") || codec_text.contains("h.264") {
            CodecFamily::H264
        } else if codec_text.contains("pcm") || codec_text.contains("wav") {
            CodecFamily::Pcm
        } else if codec_text.contains("raw") {
            CodecFamily::Raw
        } else {
            CodecFamily::Unknown
        };
        let bit_depth = if codec_text.contains("12") {
            BitDepth::Bit12
        } else if codec_text.contains("16f") || codec_text.contains("float16") {
            BitDepth::Float16
        } else if codec_text.contains("10") {
            BitDepth::Bit10
        } else {
            BitDepth::Bit8
        };
        let container = match self
            .path
            .as_ref()
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("mov") => ContainerFormat::Mov,
            Some("mp4" | "m4v") => ContainerFormat::Mp4,
            Some("mkv") => ContainerFormat::Mkv,
            Some("mxf") => ContainerFormat::Mxf,
            Some("avi") => ContainerFormat::Avi,
            Some("wav") => ContainerFormat::Wav,
            _ => ContainerFormat::Unknown,
        };
        StreamProfile {
            container,
            codec,
            bit_depth,
            width: self.width,
            height: self.height,
            fps: self.fps,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Timeline {
    pub name: String,
    pub fps: u32,
    pub playhead_frame: i64,
    pub mark_in: Option<i64>,
    pub mark_out: Option<i64>,
    pub tracks: Vec<Track>,
    pub markers: Vec<Marker>,
    #[serde(default)]
    pub transitions: Vec<Transition>,
}

impl Timeline {
    #[must_use]
    pub fn total_duration_frames(&self) -> i64 {
        self.tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .map(Clip::end_frame)
            .max()
            .unwrap_or(0)
    }

    #[must_use]
    pub fn edit_points(&self) -> Vec<i64> {
        let mut pts = vec![0_i64];
        for track in &self.tracks {
            for clip in &track.clips {
                pts.push(clip.start_frame);
                pts.push(clip.end_frame());
            }
        }
        pts.sort_unstable();
        pts.dedup();
        pts
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub media_pool: Vec<MediaAsset>,
    pub timeline: Timeline,
    #[serde(default)]
    pub lut_path: Option<String>,
    #[serde(default)]
    pub extra_timelines: Vec<Timeline>,
    #[serde(default)]
    pub active_timeline_idx: usize,
}

impl Project {
    /// Counts how many clips across all timelines (active + extra) reference `asset_id`.
    /// Drives the Media Pool "used" indicator badge.
    #[must_use]
    pub fn usage_count_for_asset(&self, asset_id: u64) -> usize {
        let count_in = |tl: &Timeline| -> usize {
            tl.tracks
                .iter()
                .flat_map(|t| t.clips.iter())
                .filter(|c| c.asset_id == Some(asset_id))
                .count()
        };
        count_in(&self.timeline) + self.extra_timelines.iter().map(count_in).sum::<usize>()
    }
}

/// Validation failure returned when loading or importing a malformed project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    pub message: String,
}

impl ValidationError {
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ValidationError {}

/// Validates project integrity: unique IDs, valid FPS, non-negative bounds,
/// overflow safety, valid media/track references, and marker/mark invariants.
pub fn validate_project(project: &Project) -> Result<(), ValidationError> {
    let tl = &project.timeline;
    if tl.fps == 0 || tl.fps > 240 {
        return Err(ValidationError::new(format!(
            "invalid timeline fps: {} (expected 1..=240)",
            tl.fps
        )));
    }
    if tl.playhead_frame < 0 {
        return Err(ValidationError::new(format!(
            "negative playhead_frame: {}",
            tl.playhead_frame
        )));
    }
    if let Some(mi) = tl.mark_in
        && mi < 0
    {
        return Err(ValidationError::new(format!("negative mark_in: {mi}")));
    }
    if let Some(mo) = tl.mark_out
        && mo < 0
    {
        return Err(ValidationError::new(format!("negative mark_out: {mo}")));
    }
    if let (Some(mi), Some(mo)) = (tl.mark_in, tl.mark_out)
        && mo < mi
    {
        return Err(ValidationError::new(format!(
            "mark_out ({mo}) must be >= mark_in ({mi})"
        )));
    }

    // Validate media pool assets and collect valid IDs.
    let mut asset_ids = BTreeSet::new();
    for asset in &project.media_pool {
        if !asset_ids.insert(asset.id) {
            return Err(ValidationError::new(format!(
                "duplicate media asset id: {}",
                asset.id
            )));
        }
        if asset.fps == 0 || asset.fps > 240 {
            return Err(ValidationError::new(format!(
                "invalid media asset {} fps: {}",
                asset.id, asset.fps
            )));
        }
        if asset.duration_frames <= 0 {
            return Err(ValidationError::new(format!(
                "media asset {} duration_frames must be > 0, got {}",
                asset.id, asset.duration_frames
            )));
        }
        if asset.width > 16_384 || asset.height > 16_384 {
            return Err(ValidationError::new(format!(
                "media asset {} dimensions {}x{} exceed the 16384 px limit",
                asset.id, asset.width, asset.height
            )));
        }
        if let Some(path) = &asset.path {
            let raw = path.to_string_lossy();
            if raw.trim().is_empty() || raw.contains('\0') {
                return Err(ValidationError::new(format!(
                    "media asset {} has an invalid media path reference",
                    asset.id
                )));
            }
        }
        if let Some(fps) = asset.fps_rational
            && (fps.num == 0 || fps.den == 0 || fps.num > 1000 * fps.den)
        {
            return Err(ValidationError::new(format!(
                "media asset {} has invalid rational fps {}/{}",
                asset.id, fps.num, fps.den
            )));
        }
        if asset.sample_rate_hz > 384_000 || asset.channels > 32 {
            return Err(ValidationError::new(format!(
                "media asset {} has invalid audio parameters ({} Hz, {} ch)",
                asset.id, asset.sample_rate_hz, asset.channels
            )));
        }
    }

    // Validate tracks & clips.
    let mut track_ids = BTreeSet::new();
    let mut clip_ids = BTreeSet::new();
    for track in &tl.tracks {
        if !track_ids.insert(track.id) {
            return Err(ValidationError::new(format!(
                "duplicate track id: {}",
                track.id
            )));
        }
        for clip in &track.clips {
            if !clip_ids.insert(clip.id) {
                return Err(ValidationError::new(format!(
                    "duplicate clip id: {}",
                    clip.id
                )));
            }
            if clip.track_id != track.id {
                return Err(ValidationError::new(format!(
                    "clip {} track_id ({}) does not match parent track {}",
                    clip.id, clip.track_id, track.id
                )));
            }
            if clip.start_frame < 0 {
                return Err(ValidationError::new(format!(
                    "clip {} has negative start_frame: {}",
                    clip.id, clip.start_frame
                )));
            }
            if clip.duration_frames <= 0 {
                return Err(ValidationError::new(format!(
                    "clip {} duration_frames must be > 0, got {}",
                    clip.id, clip.duration_frames
                )));
            }
            if clip.source_in_frame < 0 {
                return Err(ValidationError::new(format!(
                    "clip {} has negative source_in_frame: {}",
                    clip.id, clip.source_in_frame
                )));
            }
            if clip.start_frame.checked_add(clip.duration_frames).is_none() {
                return Err(ValidationError::new(format!(
                    "clip {} overflows end_frame ({} + {})",
                    clip.id, clip.start_frame, clip.duration_frames
                )));
            }
            if let Some(aid) = clip.asset_id
                && !asset_ids.contains(&aid)
            {
                return Err(ValidationError::new(format!(
                    "clip {} references missing media asset id {aid}",
                    clip.id
                )));
            }
        }
    }

    // Validate markers.
    let mut marker_ids = BTreeSet::new();
    for marker in &tl.markers {
        if !marker_ids.insert(marker.id) {
            return Err(ValidationError::new(format!(
                "duplicate marker id: {}",
                marker.id
            )));
        }
        if marker.frame < 0 {
            return Err(ValidationError::new(format!(
                "marker {} has negative frame: {}",
                marker.id, marker.frame
            )));
        }
    }

    Ok(())
}

/// Computes the next safe unused entity ID across tracks, clips, assets, and markers.
#[must_use]
pub fn next_available_id(project: &Project) -> u64 {
    let mut max_id = 0_u64;
    for asset in &project.media_pool {
        max_id = max_id.max(asset.id);
    }
    for track in &project.timeline.tracks {
        max_id = max_id.max(track.id);
        for clip in &track.clips {
            max_id = max_id.max(clip.id);
        }
    }
    for marker in &project.timeline.markers {
        max_id = max_id.max(marker.id);
    }
    max_id.saturating_add(1)
}

// === Tests ===

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_clip() -> Clip {
        Clip {
            id: 1,
            asset_id: None,
            linked_clip_id: None,
            title_text: None,
            name: String::new(),
            track_id: 1,
            start_frame: 0,
            duration_frames: 100,
            source_in_frame: 0,
            color_hex: "#3e4c5c".to_owned(),
            grade: ColorGrade::default(),
            transform: ClipTransform::default(),
            keyframes: Vec::new(),
        }
    }

    #[test]
    fn test_keyframe_eval_no_keyframes() {
        let clip = sample_clip();
        assert_eq!(clip.eval_parameter("pos_x", 10), 0.0);
    }

    #[test]
    fn test_keyframe_eval_single_keyframe() {
        let mut clip = sample_clip();
        clip.keyframes = vec![("pos_x".to_string(), 10, 5.0)];
        assert_eq!(clip.eval_parameter("pos_x", 5), 5.0);
        assert_eq!(clip.eval_parameter("pos_x", 10), 5.0);
        assert_eq!(clip.eval_parameter("pos_x", 15), 5.0);
    }

    #[test]
    fn test_keyframe_eval_interpolation() {
        let mut clip = sample_clip();
        clip.keyframes = vec![
            ("pos_x".to_string(), 0, 0.0),
            ("pos_x".to_string(), 100, 10.0),
        ];
        assert_eq!(clip.eval_parameter("pos_x", 50), 5.0);
        assert_eq!(clip.eval_parameter("pos_x", 0), 0.0);
        assert_eq!(clip.eval_parameter("pos_x", 100), 10.0);
    }

    #[test]
    fn test_keyframe_eval_different_params_independent() {
        let mut clip = sample_clip();
        clip.keyframes = vec![
            ("pos_x".to_string(), 0, 0.0),
            ("pos_y".to_string(), 0, 100.0),
        ];
        assert_eq!(clip.eval_parameter("pos_x", 0), 0.0);
        assert_eq!(clip.eval_parameter("pos_y", 0), 100.0);
    }

    #[test]
    fn test_keyframe_eval_frame_before_first() {
        let mut clip = sample_clip();
        clip.keyframes = vec![
            ("pos_x".to_string(), 10, 5.0),
            ("pos_x".to_string(), 20, 10.0),
        ];
        assert_eq!(clip.eval_parameter("pos_x", 5), 5.0);
    }

    #[test]
    fn test_keyframe_eval_frame_after_last() {
        let mut clip = sample_clip();
        clip.keyframes = vec![
            ("pos_x".to_string(), 10, 5.0),
            ("pos_x".to_string(), 20, 10.0),
        ];
        assert_eq!(clip.eval_parameter("pos_x", 30), 10.0);
    }

    #[test]
    fn test_clip_defaults() {
        let clip = sample_clip();
        assert_eq!(clip.name, "");
        assert_eq!(clip.keyframes.len(), 0);
        assert!(clip.eval_parameter("anything", 0) == 0.0);
    }

    #[test]
    fn test_project_minimal() {
        let project = Project {
            name: "Test".to_string(),
            media_pool: Vec::new(),
            timeline: Timeline {
                name: "Timeline".to_string(),
                fps: 24,
                playhead_frame: 0,
                mark_in: None,
                mark_out: None,
                tracks: Vec::new(),
                markers: Vec::new(),
                transitions: Vec::new(),
            },
            lut_path: None,
            extra_timelines: Vec::new(),
            active_timeline_idx: 0,
        };
        assert_eq!(project.name, "Test");
        assert!(validate_project(&project).is_ok());
    }

    #[test]
    fn test_track_kind_video() {
        assert!(matches!(TrackKind::Video, TrackKind::Video));
    }

    #[test]
    fn test_timeline_minimal() {
        let timeline = Timeline {
            name: "Timeline".to_string(),
            fps: 24,
            playhead_frame: 0,
            mark_in: None,
            mark_out: None,
            tracks: Vec::new(),
            markers: Vec::new(),
            transitions: Vec::new(),
        };
        assert_eq!(timeline.fps, 24);
        assert_eq!(timeline.total_duration_frames(), 0);
    }

    #[test]
    fn test_marker_minimal() {
        let marker = Marker {
            id: 1,
            frame: 100,
            label: "Marker".to_string(),
            color_hex: "#ffffff".to_string(),
        };
        assert_eq!(marker.id, 1);
        assert_eq!(marker.frame, 100);
    }

    #[test]
    fn test_media_asset_offline() {
        let asset = MediaAsset {
            id: 42,
            name: "clip.mp4".to_string(),
            duration_frames: 100,
            resolution: "1920x1080".to_string(),
            codec: "h264".to_string(),
            fps: 24,
            path: None,
            width: 1920,
            height: 1080,
            fps_rational: None,
            color: None,
            has_audio: false,
            sample_rate_hz: 0,
            channels: 0,
            proxy_path: None,
        };
        assert!(!asset.is_online());
    }

    #[test]
    fn test_page_enum() {
        assert!(matches!(Page::Media, Page::Media));
        assert!(matches!(Page::Cut, Page::Cut));
        assert!(matches!(Page::Edit, Page::Edit));
    }

    #[test]
    fn test_tool_select() {
        assert!(matches!(Tool::Select, Tool::Select));
    }

    #[test]
    fn test_transition_minimal() {
        let transition = Transition {
            id: 1,
            track_id: 1,
            frame: 0,
            duration_frames: 100,
            kind: "cross-dissolve".to_string(),
        };
        assert_eq!(transition.id, 1);
    }

    #[test]
    fn test_timecode() {
        let tc = Timecode { fps: 24 };
        assert_eq!(tc.format_frames(0), "00:00:00:00");
        assert_eq!(tc.format_frames(25), "00:00:01:01");
        assert_eq!(
            tc.format_timeline_frames(0, DEFAULT_TIMELINE_START_HOUR),
            "01:00:00:00"
        );
        assert_eq!(
            tc.format_timeline_frames(25, DEFAULT_TIMELINE_START_HOUR),
            "01:00:01:01"
        );
        assert_eq!(
            Timecode::format_drop_frame_2997(0, DEFAULT_TIMELINE_START_HOUR),
            "01:00:00;00"
        );
        // At 29.97 DF, frame 1800 skips 00:01:00;00 and 00:01:00;01 -> lands on 00:01:00;02.
        assert_eq!(Timecode::format_drop_frame_2997(1800, 0), "00:01:00;02");
    }

    #[test]
    fn test_validation_error() {
        let err = ValidationError::new("test error");
        assert_eq!(err.message, "test error");
    }

    #[test]
    fn test_viewer_focus() {
        assert!(matches!(ViewerFocus::Source, ViewerFocus::Source));
    }

    #[test]
    fn test_timecode_new() {
        let tc = Timecode { fps: 24 };
        assert_eq!(tc.fps, 24);
    }
}
