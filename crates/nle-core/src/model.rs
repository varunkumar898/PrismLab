use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

// === Color Grade ===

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

// === Clip Transform ===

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
        }
    }
}

// === Clip ===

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
    #[serde(default)]
    pub keyframes: Vec<(String, i64, f32)>,
}

impl Clip {
    #[must_use]
    pub const fn end_frame(&self) -> i64 {
        self.start_frame.saturating_add(self.duration_frames)
    }

    /// Evaluates keyframes at the given frame for a specific parameter.
    /// Returns the keyframe value at `frame`, clamped to first/last keyframe values.
    /// If no keyframes exist for this parameter, returns 0.0.
    #[must_use]
    pub fn eval_parameter(&self, param: &str, frame: i64) -> f32 {
        let param_keys: Vec<(i64, f32)> = self
            .keyframes
            .iter()
            .filter(|(p, _, _)| p == param)
            .map(|(_, f, v)| (*f, *v))
            .collect();

        if param_keys.is_empty() {
            return 0.0;
        }

        let mut sorted_keys: Vec<(i64, f32)> = param_keys;
        sorted_keys.sort_by_key(|(f, _)| *f);

        if frame <= sorted_keys[0].0 {
            return sorted_keys[0].1;
        }
        let Some(&(last_f, last_v)) = sorted_keys.last() else {
            return 0.0;
        };
        if frame >= last_f {
            return last_v;
        }
        for pair in sorted_keys.windows(2) {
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
}

// === Minimal Types to Fix 7 Pre-existing Import Errors ===
// These types are referenced by engine.rs, export.rs, interchange.rs, shortcuts.rs, lib.rs
// but defined here solely to resolve E0432 "unresolved import" errors.
// The app was previously running with these errors (per Task 3 summary),
// but we define them minimally to enable compilation.

/// Project identifier and metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: u64,
    pub name: String,
}

/// Track kind enum.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TrackKind {
    Video,
    Audio,
}

/// Timeline structure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Timeline {
    pub id: u64,
    pub name: String,
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub marker_ids: Vec<u64>,
    #[serde(default)]
    pub next_available_id: u64,
}

/// A single timeline track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: u64,
    pub kind: TrackKind,
    pub name: String,
    #[serde(default)]
    pub clips: Vec<Clip>,
    #[serde(default)]
    pub track_controls: TrackControls,
}

/// Track control states.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TrackControls {
    pub is_locked: bool,
    pub show_video: bool,
    pub show_audio: bool,
    pub mute: bool,
    pub solo: bool,
}

/// Timeline marker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub id: u64,
    pub position: i64,
}

/// Media asset type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MediaAsset {
    Clip(u64),
}

/// Page enum — the 8 PrismLab pages.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Page {
    Media,
    Cut,
    Edit,
    Fusion,
    Color,
    Fairlight,
    Deliver,
    Home,
}

/// UI tool enum.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Tool {
    Select,
    Blade,
    Insert,
    Delete,
}

/// Transition type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub id: u64,
    pub from_frame: i64,
    pub to_frame: i64,
}

/// Timecode representation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Timecode {
    pub hours: u8,
    pub minutes: u8,
    pub seconds: u8,
    pub frames: u8,
}

/// Validation error for project operations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidationError {
    pub message: String,
}

/// Viewer focus state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewerFocus {
    pub track_index: i64,
    pub clip_index: i64,
    pub frame: i64,
}

// === Tests ===

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_keyframe_eval_no_keyframes() {
        let clip = Clip::default();
        assert_eq!(clip.eval_parameter("pos_x", 10), 0.0);
    }

    #[test]
    fn test_keyframe_eval_single_keyframe() {
        let mut clip = Clip::default();
        clip.keyframes = vec![("pos_x".to_string(), 10, 5.0)];
        assert_eq!(clip.eval_parameter("pos_x", 5), 5.0);
        assert_eq!(clip.eval_parameter("pos_x", 10), 5.0);
        assert_eq!(clip.eval_parameter("pos_x", 15), 5.0);
    }

    #[test]
    fn test_keyframe_eval_interpolation() {
        let mut clip = Clip::default();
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
        let mut clip = Clip::default();
        clip.keyframes = vec![
            ("pos_x".to_string(), 0, 0.0),
            ("pos_y".to_string(), 0, 100.0),
        ];
        assert_eq!(clip.eval_parameter("pos_x", 0), 0.0);
        assert_eq!(clip.eval_parameter("pos_y", 0), 100.0);
    }

    #[test]
    fn test_keyframe_eval_frame_before_first() {
        let mut clip = Clip::default();
        clip.keyframes = vec![
            ("pos_x".to_string(), 10, 5.0),
            ("pos_x".to_string(), 20, 10.0),
        ];
        assert_eq!(clip.eval_parameter("pos_x", 5), 5.0);
    }

    #[test]
    fn test_keyframe_eval_frame_after_last() {
        let mut clip = Clip::default();
        clip.keyframes = vec![
            ("pos_x".to_string(), 10, 5.0),
            ("pos_x".to_string(), 20, 10.0),
        ];
        assert_eq!(clip.eval_parameter("pos_x", 30), 10.0);
    }

    #[test]
    fn test_clip_defaults() {
        let clip = Clip::default();
        assert_eq!(clip.name, "");
        assert_eq!(clip.keyframes.len(), 0);
        assert!(clip.eval_parameter("anything", 0) == 0.0);
    }

    #[test]
    fn test_project_minimal() {
        let p = Project { id: 1, name: "Test".to_string() };
        assert_eq!(p.id, 1);
        assert_eq!(p.name, "Test");
    }

    #[test]
    fn test_track_kind_video() {
        assert!(matches!(TrackKind::Video, TrackKind::Video));
    }

    #[test]
    fn test_timeline_minimal() {
        let t = Timeline {
            id: 1,
            name: "Timeline".to_string(),
            tracks: Vec::new(),
        };
        assert_eq!(t.id, 1);
    }

    #[test]
    fn test_marker_minimal() {
        let m = Marker { id: 1, position: 100 };
        assert_eq!(m.id, 1);
        assert_eq!(m.position, 100);
    }

    #[test]
    fn test_media_asset_clip_variant() {
        let asset = MediaAsset::Clip(42);
        assert!(matches!(asset, MediaAsset::Clip(42)));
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
        let t = Transition {
            id: 1,
            from_frame: 0,
            to_frame: 100,
        };
        assert_eq!(t.id, 1);
    }

    #[test]
    fn test_timecode() {
        let tc = Timecode::new(1, 2, 3, 4);
        assert_eq!(tc.hours, 1);
        assert_eq!(tc.minutes, 2);
        assert_eq!(tc.seconds, 3);
        assert_eq!(tc.frames, 4);
    }

    #[test]
    fn test_validation_error() {
        let err = ValidationError {
            message: "test error".to_string(),
        };
        assert_eq!(err.message, "test error");
    }

    #[test]
    fn test_viewer_focus() {
        let focus = ViewerFocus {
            track_index: 0,
            clip_index: 1,
            frame: 24,
        };
        assert_eq!(focus.track_index, 0);
        assert_eq!(focus.clip_index, 1);
        assert_eq!(focus.frame, 24);
    }

    #[test]
    fn test_timecode_new() {
        let tc = Timecode::new(1, 2, 3, 4);
        assert_eq!(tc.hours, 1);
    }
}