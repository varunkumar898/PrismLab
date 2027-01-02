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
    #[serde(alias = "plugins", alias = "pixellab")]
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
            Self::Plugins => "Pixel Lab",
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

/// Current project schema version written into `.plp.json` files.
pub const PROJECT_SCHEMA_VERSION: u32 = 2;

const fn default_schema_version_v1() -> u32 {
    1
}

const fn default_one_f32() -> f32 {
    1.0
}

const fn default_dynamic_zoom_end() -> f32 {
    1.15
}

const fn default_transition_duration() -> i64 {
    24
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompositeMode {
    #[default]
    Normal,
    Add,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    SoftLight,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RetimeProcess {
    #[default]
    Nearest,
    FrameBlend,
    OpticalFlow,
    /// Frame generation using RIFE-tiny model for motion-based interpolation
    FrameGeneration,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum EqBandKind {
    LowShelf,
    #[default]
    Bell,
    HighShelf,
    HighPass,
    LowPass,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EqBand {
    pub freq_hz: f32,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default = "default_one_f32")]
    pub q: f32,
    #[serde(default)]
    pub kind: EqBandKind,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

const fn default_true() -> bool {
    true
}

#[must_use]
pub fn default_eq_bands() -> [EqBand; 6] {
    [
        EqBand {
            freq_hz: 60.0,
            gain_db: 0.0,
            q: 0.707,
            kind: EqBandKind::LowShelf,
            enabled: true,
        },
        EqBand {
            freq_hz: 200.0,
            gain_db: 0.0,
            q: 1.0,
            kind: EqBandKind::Bell,
            enabled: true,
        },
        EqBand {
            freq_hz: 800.0,
            gain_db: 0.0,
            q: 1.0,
            kind: EqBandKind::Bell,
            enabled: true,
        },
        EqBand {
            freq_hz: 2_000.0,
            gain_db: 0.0,
            q: 1.0,
            kind: EqBandKind::Bell,
            enabled: true,
        },
        EqBand {
            freq_hz: 6_000.0,
            gain_db: 0.0,
            q: 1.0,
            kind: EqBandKind::Bell,
            enabled: true,
        },
        EqBand {
            freq_hz: 16_000.0,
            gain_db: 0.0,
            q: 0.707,
            kind: EqBandKind::HighShelf,
            enabled: true,
        },
    ]
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransitionAlignment {
    Start,
    #[default]
    Center,
    End,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransitionEase {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipTransitionSpec {
    pub kind: String,
    #[serde(default = "default_transition_duration")]
    pub duration_frames: i64,
    #[serde(default)]
    pub alignment: TransitionAlignment,
    #[serde(default)]
    pub ease: TransitionEase,
}

impl Default for ClipTransitionSpec {
    fn default() -> Self {
        Self {
            kind: "Cross Dissolve".to_owned(),
            duration_frames: default_transition_duration(),
            alignment: TransitionAlignment::Center,
            ease: TransitionEase::Linear,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageScaling {
    #[default]
    Project,
    Crop,
    Fit,
    Fill,
    Stretch,
}

/// Typed, serializable parameters stored per [`ClipGraphNode`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum NodeGraphParams {
    #[default]
    Identity,
    Transform {
        pos_x: f32,
        pos_y: f32,
        scale: f32,
        rotation_deg: f32,
    },
    ColorCorrect {
        lift: f32,
        gamma: f32,
        gain: f32,
        saturation: f32,
    },
    Blur {
        radius: f32,
    },
    Merge {
        opacity: f32,
        mode: CompositeMode,
    },
    Lut {
        name: String,
        pre_gain: f32,
        post_gain: f32,
        pre_divide: bool,
    },
}

/// Per-clip serializable node graph node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipGraphNode {
    pub id: u64,
    pub name: String,
    pub kind: String,
    pub pos_x: f32,
    pub pos_y: f32,
    #[serde(default)]
    pub bypassed: bool,
    #[serde(default)]
    pub params: NodeGraphParams,
    #[serde(default)]
    pub comments: String,
    #[serde(default)]
    pub frame_script: String,
    /// Per-parameter keyframes stored as `(parameter, frame, value)`.
    #[serde(default)]
    pub keyframes: Vec<(String, i64, f32)>,
}

/// Per-clip serializable node link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipGraphLink {
    pub from: u64,
    pub to: u64,
}

/// Per-clip Compose node graph stored inside `.plp.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ClipNodeGraph {
    #[serde(default)]
    pub nodes: Vec<ClipGraphNode>,
    #[serde(default)]
    pub links: Vec<ClipGraphLink>,
    #[serde(default)]
    pub selected: Option<u64>,
    #[serde(default)]
    pub apply_mask_inverted: bool,
    #[serde(default)]
    pub multiply_by_mask: bool,
    #[serde(default)]
    pub use_object: bool,
    #[serde(default)]
    pub use_material: bool,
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
    #[serde(default)]
    pub crop_softness: f32,
    #[serde(default)]
    pub retain_image_pos: bool,
    #[serde(default)]
    pub composite_mode: CompositeMode,
    pub opacity: f32,
    #[serde(default)]
    pub anchor_x: f32,
    #[serde(default)]
    pub anchor_y: f32,
    #[serde(default)]
    pub pitch_deg: f32,
    #[serde(default)]
    pub yaw_deg: f32,
    #[serde(default)]
    pub flip_x: bool,
    #[serde(default)]
    pub flip_y: bool,
    #[serde(default)]
    pub dynamic_zoom_enabled: bool,
    #[serde(default = "default_one_f32")]
    pub dynamic_zoom_start: f32,
    #[serde(default = "default_dynamic_zoom_end")]
    pub dynamic_zoom_end: f32,
    pub speed: f32,
    #[serde(default)]
    pub retime_process: RetimeProcess,
    pub volume_db: f32,
    #[serde(default)]
    pub audio_pan: f32,
    #[serde(default)]
    pub audio_pitch_semitones: f32,
    #[serde(default)]
    pub audio_pitch_cents: f32,
    #[serde(default)]
    pub voice_isolation: bool,
    #[serde(default)]
    pub dialogue_leveler: bool,
    #[serde(default = "default_eq_bands")]
    pub eq_bands: [EqBand; 6],
    #[serde(default)]
    pub lens_distortion: f32,
    #[serde(default)]
    pub image_scaling: ImageScaling,
    #[serde(default)]
    pub image_sharpness: f32,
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
            crop_softness: 0.0,
            retain_image_pos: false,
            composite_mode: CompositeMode::Normal,
            opacity: 1.0,
            anchor_x: 0.0,
            anchor_y: 0.0,
            pitch_deg: 0.0,
            yaw_deg: 0.0,
            flip_x: false,
            flip_y: false,
            dynamic_zoom_enabled: false,
            dynamic_zoom_start: 1.0,
            dynamic_zoom_end: 1.15,
            speed: 1.0,
            retime_process: RetimeProcess::Nearest,
            volume_db: 0.0,
            audio_pan: 0.0,
            audio_pitch_semitones: 0.0,
            audio_pitch_cents: 0.0,
            voice_isolation: false,
            dialogue_leveler: false,
            eq_bands: default_eq_bands(),
            lens_distortion: 0.0,
            image_scaling: ImageScaling::Project,
            image_sharpness: 0.0,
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
    #[serde(default)]
    pub alignment: TransitionAlignment,
    #[serde(default)]
    pub ease: TransitionEase,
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
    /// Per-clip selected LUT identifier or path.
    #[serde(default)]
    pub selected_lut: Option<String>,
    /// Per-clip transition settings (type, duration, alignment, ease).
    #[serde(default)]
    pub transition_spec: Option<ClipTransitionSpec>,
    /// Per-clip Compose node graph stored directly in the project.
    #[serde(default)]
    pub node_graph: Option<ClipNodeGraph>,
}

/// Interpolation mode used between adjacent keyframes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KeyframeInterp {
    Hold,
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Bezier,
}

/// Evaluates normalized progress `t` in `[0.0, 1.0]` using `interp`.
/// Non-finite `NaN` inputs return `0.0`; values outside `[0.0, 1.0]` are clamped.
#[must_use]
pub fn eval_interp(t: f32, interp: KeyframeInterp) -> f32 {
    if t.is_nan() {
        return 0.0;
    }
    let u = t.clamp(0.0, 1.0);
    match interp {
        KeyframeInterp::Hold => {
            if u < 1.0 {
                0.0
            } else {
                1.0
            }
        }
        KeyframeInterp::Linear => u,
        KeyframeInterp::EaseIn => u * u * u,
        KeyframeInterp::EaseOut => {
            let inv = 1.0 - u;
            1.0 - inv * inv * inv
        }
        KeyframeInterp::EaseInOut => u * u * (3.0 - 2.0 * u),
        KeyframeInterp::Bezier => eval_cubic_bezier_y(u, 0.42, 0.0, 0.58, 1.0),
    }
}

/// Evaluates `y` on the cubic Bezier curve `[(0,0), (x1,y1), (x2,y2), (1,1)]` at `x = target_x`.
fn eval_cubic_bezier_y(target_x: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    if target_x <= 0.0 {
        return 0.0;
    }
    if target_x >= 1.0 {
        return 1.0;
    }
    let mut lo = 0.0_f32;
    let mut hi = 1.0_f32;
    let mut s = target_x;
    for _ in 0..16 {
        s = 0.5 * (lo + hi);
        let x = cubic_bezier_sample(s, x1, x2);
        if x < target_x {
            lo = s;
        } else {
            hi = s;
        }
    }
    cubic_bezier_sample(s, y1, y2).clamp(0.0, 1.0)
}

#[inline]
fn cubic_bezier_sample(s: f32, p1: f32, p2: f32) -> f32 {
    let inv = 1.0 - s;
    3.0 * inv * inv * s * p1 + 3.0 * inv * s * s * p2 + s * s * s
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

    /// Evaluates keyframes at the given clip-local frame for a specific parameter using linear interpolation.
    /// Returns the keyframe value at `frame`, clamped to first/last keyframe values.
    /// If no keyframes exist for this parameter, returns 0.0.
    #[must_use]
    pub fn eval_parameter(&self, param: &str, frame: i64) -> f32 {
        self.eval_parameter_with_interp(param, frame, KeyframeInterp::Linear)
    }

    /// Evaluates keyframes at the given clip-local frame for a specific parameter using `interp`.
    /// Returns the keyframe value at `frame`, clamped to first/last keyframe values.
    /// If no keyframes exist for this parameter, returns 0.0.
    #[must_use]
    pub fn eval_parameter_with_interp(
        &self,
        param: &str,
        frame: i64,
        interp: KeyframeInterp,
    ) -> f32 {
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
                let eased = eval_interp(t, interp);
                return v0 + (v1 - v0) * eased;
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
    #[serde(default = "default_schema_version_v1")]
    pub schema_version: u32,
    pub name: String,
    pub media_pool: Vec<MediaAsset>,
    pub timeline: Timeline,
    #[serde(default)]
    pub lut_path: Option<String>,
    #[serde(default)]
    pub selected_lut: Option<String>,
    #[serde(default)]
    pub extra_timelines: Vec<Timeline>,
    #[serde(default)]
    pub active_timeline_idx: usize,
    /// Shared active version identity. Older projects default cleanly to `main` / `Main`.
    #[serde(default = "default_active_version_id")]
    pub active_version_id: String,
    #[serde(default = "default_active_version_label")]
    pub active_version_label: String,
    /// Optional collaborator / owner label attached to the active version.
    #[serde(default)]
    pub owner_label: Option<String>,
    /// Stable host identifier for host-isolated versions and merge attribution.
    #[serde(default = "default_host_id")]
    pub host_id: String,
}

fn default_active_version_id() -> String {
    "main".to_owned()
}

fn default_active_version_label() -> String {
    "Main".to_owned()
}

fn default_host_id() -> String {
    "Host".to_owned()
}

/// Migrates older project schemas forward to [`PROJECT_SCHEMA_VERSION`].
/// Returns `true` if any migration step ran.
pub fn migrate_project(project: &mut Project) -> bool {
    if project.schema_version >= PROJECT_SCHEMA_VERSION {
        return false;
    }
    if project.schema_version < 2 {
        // v1 -> v2: initialize explicit selected_lut from lut_path when absent.
        if project.selected_lut.is_none() && project.lut_path.is_some() {
            project.selected_lut = project.lut_path.clone();
        }
        project.schema_version = PROJECT_SCHEMA_VERSION;
    }
    true
}

impl Project {
    /// Compact global active-version badge, e.g. `v: Main - Host`.
    #[must_use]
    pub fn active_version_badge(&self) -> String {
        let owner = self
            .owner_label
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(self.host_id.as_str());
        format!("v: {} \u{00b7} {owner}", self.active_version_label)
    }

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
            selected_lut: None,
            transition_spec: None,
            node_graph: None,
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
            schema_version: PROJECT_SCHEMA_VERSION,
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
            selected_lut: None,
            extra_timelines: Vec::new(),
            active_timeline_idx: 0,
            active_version_id: "main".to_owned(),
            active_version_label: "Main".to_owned(),
            owner_label: None,
            host_id: "Host".to_owned(),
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
            alignment: TransitionAlignment::Center,
            ease: TransitionEase::Linear,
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

    #[test]
    fn step1_roundtrip_all_new_fields_and_legacy_v1_migration()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut eq = default_eq_bands();
        eq[0].gain_db = -3.5;
        eq[2].gain_db = 4.25;
        eq[2].q = 2.1;
        eq[4].enabled = false;

        let mut clip = sample_clip();
        clip.name = "Hero".to_owned();
        clip.transform = ClipTransform {
            pos_x: 12.0,
            pos_y: -8.0,
            scale_x: 1.4,
            scale_y: 1.3,
            rotation_deg: 15.0,
            crop_left: 5.0,
            crop_right: 4.0,
            crop_top: 2.0,
            crop_bottom: 3.0,
            crop_softness: 12.5,
            retain_image_pos: true,
            composite_mode: CompositeMode::Overlay,
            opacity: 0.78,
            anchor_x: 0.25,
            anchor_y: -0.1,
            pitch_deg: 3.0,
            yaw_deg: -4.0,
            flip_x: true,
            flip_y: false,
            dynamic_zoom_enabled: true,
            dynamic_zoom_start: 1.0,
            dynamic_zoom_end: 1.35,
            speed: 1.5,
            retime_process: RetimeProcess::OpticalFlow,
            volume_db: -2.0,
            audio_pan: 0.35,
            audio_pitch_semitones: 2.0,
            audio_pitch_cents: -15.0,
            voice_isolation: true,
            dialogue_leveler: true,
            eq_bands: eq,
            lens_distortion: -0.18,
            image_scaling: ImageScaling::Fill,
            image_sharpness: 0.4,
        };
        clip.selected_lut = Some("LogC to Rec.709".to_owned());
        clip.transition_spec = Some(ClipTransitionSpec {
            kind: "Dip to Color".to_owned(),
            duration_frames: 18,
            alignment: TransitionAlignment::End,
            ease: TransitionEase::EaseInOut,
        });
        clip.node_graph = Some(ClipNodeGraph {
            nodes: vec![ClipGraphNode {
                id: 1,
                name: "FileLUT1".to_owned(),
                kind: "Lut".to_owned(),
                pos_x: 120.0,
                pos_y: 80.0,
                bypassed: false,
                params: NodeGraphParams::Lut {
                    name: "Film Print 2383".to_owned(),
                    pre_gain: 1.2,
                    post_gain: 0.9,
                    pre_divide: true,
                },
                comments: "hero grade".to_owned(),
                frame_script: "gain = 1.0".to_owned(),
                keyframes: vec![("pre_gain".to_owned(), 10, 1.4)],
            }],
            links: vec![ClipGraphLink { from: 1, to: 1 }],
            selected: Some(1),
            apply_mask_inverted: true,
            multiply_by_mask: false,
            use_object: true,
            use_material: false,
        });

        let project = Project {
            schema_version: PROJECT_SCHEMA_VERSION,
            name: "Unified".to_owned(),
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
                transitions: vec![Transition {
                    id: 9,
                    track_id: 1,
                    frame: 12,
                    duration_frames: 24,
                    kind: "Cross Dissolve".to_owned(),
                    alignment: TransitionAlignment::Start,
                    ease: TransitionEase::EaseOut,
                }],
            },
            lut_path: Some("rec709.cube".to_owned()),
            selected_lut: Some("Rec.709 Linear".to_owned()),
            extra_timelines: Vec::new(),
            active_timeline_idx: 0,
            active_version_id: "main".to_owned(),
            active_version_label: "Main".to_owned(),
            owner_label: Some("Varun".to_owned()),
            host_id: "Host".to_owned(),
        };

        let json = serde_json::to_string(&project)?;
        let reloaded: Project = serde_json::from_str(&json)?;
        assert_eq!(reloaded, project);

        // Legacy v1 JSON (missing schema_version and all new Step 1 fields) must load & migrate.
        let legacy_json = r##"{
            "name": "Legacy v1",
            "media_pool": [],
            "lut_path": "old_show.cube",
            "timeline": {
                "name": "T1",
                "fps": 24,
                "playhead_frame": 0,
                "mark_in": null,
                "mark_out": null,
                "tracks": [{
                    "id": 1,
                    "name": "Video 1",
                    "kind": "video",
                    "muted": false,
                    "solo": false,
                    "locked": false,
                    "clips": [{
                        "id": 10,
                        "name": "OldClip",
                        "track_id": 1,
                        "start_frame": 0,
                        "duration_frames": 48,
                        "source_in_frame": 0,
                        "color_hex": "#4a6fa5",
                        "grade": { "lift": 0.0, "gamma": 0.0, "gain": 1.0, "offset": 0.0, "contrast": 1.0, "saturation": 1.0 },
                        "transform": {
                            "pos_x": 0.0, "pos_y": 0.0,
                            "scale_x": 1.0, "scale_y": 1.0,
                            "rotation_deg": 0.0,
                            "crop_left": 0.0, "crop_right": 0.0, "crop_top": 0.0, "crop_bottom": 0.0,
                            "opacity": 1.0, "speed": 1.0, "volume_db": 0.0
                        }
                    }]
                }],
                "markers": []
            }
        }"##;
        let mut legacy: Project = serde_json::from_str(legacy_json)?;
        assert_eq!(legacy.schema_version, 1);
        assert!(migrate_project(&mut legacy));
        assert_eq!(legacy.schema_version, PROJECT_SCHEMA_VERSION);
        assert_eq!(legacy.selected_lut.as_deref(), Some("old_show.cube"));
        assert_eq!(
            legacy.timeline.tracks[0].clips[0].transform.eq_bands.len(),
            6
        );
        assert!(legacy.timeline.tracks[0].clips[0].node_graph.is_none());
        assert!(!migrate_project(&mut legacy));
        // Old project JSON without version fields defaults to Main/Host cleanly.
        assert_eq!(legacy.active_version_id, "main");
        assert_eq!(legacy.active_version_label, "Main");
        assert_eq!(legacy.owner_label, None);
        assert_eq!(legacy.host_id, "Host");
        Ok(())
    }

    #[test]
    fn active_version_fields_roundtrip_and_serde_default_compat()
    -> Result<(), Box<dyn std::error::Error>> {
        // Legacy JSON lacking all active-version fields must still deserialize.
        let legacy_json = r#"{
            "schema_version": 2,
            "name": "Legacy No Version",
            "media_pool": [],
            "timeline": {
                "name": "T1", "fps": 24, "playhead_frame": 0,
                "mark_in": null, "mark_out": null, "tracks": [], "markers": []
            }
        }"#;
        let legacy: Project = serde_json::from_str(legacy_json)?;
        assert_eq!(legacy.active_version_id, "main");
        assert_eq!(legacy.active_version_label, "Main");
        assert_eq!(legacy.owner_label, None);
        assert_eq!(legacy.host_id, "Host");
        assert_eq!(legacy.active_version_badge(), "v: Main \u{00b7} Host");

        let mut project = legacy;
        project.active_version_id = "ver-7".to_owned();
        project.active_version_label = "Tighten Cuts".to_owned();
        project.owner_label = Some("Partner".to_owned());
        project.host_id = "Studio-A".to_owned();
        let json = serde_json::to_string(&project)?;
        let back: Project = serde_json::from_str(&json)?;
        assert_eq!(back.active_version_id, "ver-7");
        assert_eq!(back.active_version_label, "Tighten Cuts");
        assert_eq!(back.owner_label.as_deref(), Some("Partner"));
        assert_eq!(back.host_id, "Studio-A");
        assert_eq!(
            back.active_version_badge(),
            "v: Tighten Cuts \u{00b7} Partner"
        );
        Ok(())
    }

    #[test]
    fn step3_keyframe_interp_curves_serde_and_zoom_opacity_parity()
    -> Result<(), Box<dyn std::error::Error>> {
        let approx = |a: f32, b: f32| (a - b).abs() < 1e-3;

        // Endpoints and NaN/clamping safety for all modes.
        let all_modes = [
            KeyframeInterp::Hold,
            KeyframeInterp::Linear,
            KeyframeInterp::EaseIn,
            KeyframeInterp::EaseOut,
            KeyframeInterp::EaseInOut,
            KeyframeInterp::Bezier,
        ];
        for mode in all_modes {
            assert!(approx(eval_interp(-0.5, mode), 0.0));
            assert!(approx(eval_interp(0.0, mode), 0.0));
            assert!(approx(eval_interp(1.0, mode), 1.0));
            assert!(approx(eval_interp(1.5, mode), 1.0));
            assert!(approx(eval_interp(f32::NAN, mode), 0.0));

            let json = serde_json::to_string(&mode)?;
            let back: KeyframeInterp = serde_json::from_str(&json)?;
            assert_eq!(back, mode);
        }

        // #[serde(default)] defaults to Linear when omitted.
        #[derive(Deserialize)]
        struct InterpHolder {
            #[serde(default)]
            interp: KeyframeInterp,
        }
        let holder: InterpHolder = serde_json::from_str("{}")?;
        assert_eq!(holder.interp, KeyframeInterp::Linear);

        // Curve shapes at interior points.
        assert!(approx(eval_interp(0.5, KeyframeInterp::Hold), 0.0));
        assert!(approx(eval_interp(0.99, KeyframeInterp::Hold), 0.0));
        assert!(approx(eval_interp(0.5, KeyframeInterp::Linear), 0.5));
        assert!(approx(eval_interp(0.5, KeyframeInterp::EaseIn), 0.125));
        assert!(approx(eval_interp(0.5, KeyframeInterp::EaseOut), 0.875));
        assert!(approx(eval_interp(0.5, KeyframeInterp::EaseInOut), 0.5));
        assert!(eval_interp(0.25, KeyframeInterp::EaseInOut) < 0.25);
        assert!(eval_interp(0.75, KeyframeInterp::EaseInOut) > 0.75);
        assert!(approx(eval_interp(0.5, KeyframeInterp::Bezier), 0.5));
        assert!(eval_interp(0.25, KeyframeInterp::Bezier) < 0.25);
        assert!(eval_interp(0.75, KeyframeInterp::Bezier) > 0.75);

        // Zoom (scale_x/scale_y) and Opacity parity between eval_transform and eval_parameter*.
        let mut clip = sample_clip();
        clip.keyframes = vec![
            ("scale_x".to_owned(), 0, 1.0),
            ("scale_x".to_owned(), 100, 2.0),
            ("scale_y".to_owned(), 0, 1.0),
            ("scale_y".to_owned(), 100, 2.0),
            ("opacity".to_owned(), 0, 0.2),
            ("opacity".to_owned(), 100, 1.0),
        ];
        for frame in [-10_i64, 0, 25, 50, 75, 100, 120] {
            let tr = clip.eval_transform(frame);
            assert!(approx(tr.scale_x, clip.eval_parameter("scale_x", frame)));
            assert!(approx(tr.scale_y, clip.eval_parameter("scale_y", frame)));
            assert!(approx(tr.opacity, clip.eval_parameter("opacity", frame)));
            assert!(approx(
                tr.scale_x,
                clip.eval_parameter_with_interp("scale_x", frame, KeyframeInterp::Linear)
            ));
            assert!(approx(
                tr.opacity,
                clip.eval_parameter_with_interp("opacity", frame, KeyframeInterp::Linear)
            ));
        }
        assert!(approx(
            clip.eval_parameter_with_interp("scale_x", 50, KeyframeInterp::Hold),
            1.0
        ));
        assert!(approx(
            clip.eval_parameter_with_interp("opacity", 50, KeyframeInterp::EaseIn),
            0.2 + 0.8 * 0.125
        ));
        Ok(())
    }
}
