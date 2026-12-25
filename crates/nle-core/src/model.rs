use serde::{Deserialize, Serialize};

/// Studio workflow pages modeled after professional color/NLE suites.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Page {
    Media,
    Cut,
    Edit,
    Fusion,
    Color,
    Fairlight,
    Deliver,
}

impl Page {
    pub const ALL: [Self; 7] = [
        Self::Media,
        Self::Cut,
        Self::Edit,
        Self::Fusion,
        Self::Color,
        Self::Fairlight,
        Self::Deliver,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Media => "Media",
            Self::Cut => "Cut",
            Self::Edit => "Edit",
            Self::Fusion => "Fusion",
            Self::Color => "Color",
            Self::Fairlight => "Fairlight",
            Self::Deliver => "Deliver",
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
pub struct Clip {
    pub id: u64,
    pub name: String,
    pub track_id: u64,
    pub start_frame: i64,
    pub duration_frames: i64,
    pub source_in_frame: i64,
    pub color_hex: String,
    pub grade: ColorGrade,
}

impl Clip {
    #[must_use]
    pub const fn end_frame(&self) -> i64 {
        self.start_frame + self.duration_frames
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: u64,
    pub name: String,
    pub kind: TrackKind,
    pub muted: bool,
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
}
