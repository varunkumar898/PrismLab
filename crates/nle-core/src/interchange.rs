//! Timeline interchange in open formats: CMX3600 EDL (parse + export), FCPXML export,
//! OpenTimelineIO JSON export/summary import. AAF is intentionally reported as unsupported
//! because producing a spec-valid AAF container safely requires the AAF SDK/structured storage.

use crate::model::{Clip, Project, TrackKind};
use serde::{Deserialize, Serialize};
use std::fmt;

pub const MAX_INTERCHANGE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_EDL_EVENTS: usize = 100_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InterchangeError {
    TooLarge { bytes: usize, limit: usize },
    TooManyEvents,
    Syntax { line: usize, message: String },
    Json(String),
    Unsupported(String),
}

impl fmt::Display for InterchangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { bytes, limit } => {
                write!(f, "interchange file is {bytes} bytes (limit {limit})")
            }
            Self::TooManyEvents => write!(f, "interchange file exceeds {MAX_EDL_EVENTS} events"),
            Self::Syntax { line, message } => {
                write!(f, "interchange syntax error on line {line}: {message}")
            }
            Self::Json(msg) => write!(f, "interchange JSON error: {msg}"),
            Self::Unsupported(msg) => write!(f, "unsupported interchange feature: {msg}"),
        }
    }
}

impl std::error::Error for InterchangeError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdlEvent {
    pub number: u32,
    pub reel: String,
    pub track: String,
    pub transition: String,
    pub source_in: i64,
    pub source_out: i64,
    pub record_in: i64,
    pub record_out: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Edl {
    pub title: String,
    pub fps: u32,
    pub events: Vec<EdlEvent>,
}

fn parse_timecode(text: &str, fps: u32) -> Option<i64> {
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() != 4 || fps == 0 {
        return None;
    }
    let h = parts[0].parse::<i64>().ok()?;
    let m = parts[1].parse::<i64>().ok()?;
    let s = parts[2].parse::<i64>().ok()?;
    let f = parts[3].parse::<i64>().ok()?;
    let fps_i = i64::from(fps);
    if h < 0 || !(0..60).contains(&m) || !(0..60).contains(&s) || !(0..fps_i).contains(&f) {
        return None;
    }
    Some(((h * 60 + m) * 60 + s) * fps_i + f)
}

fn format_timecode(frame: i64, fps: u32) -> String {
    let fps_i = i64::from(fps.max(1));
    let safe = frame.max(0);
    let f = safe % fps_i;
    let total_s = safe / fps_i;
    let s = total_s % 60;
    let total_m = total_s / 60;
    let m = total_m % 60;
    let h = total_m / 60;
    format!("{h:02}:{m:02}:{s:02}:{f:02}")
}

/// Parses a CMX3600 EDL, rejecting malformed timecodes, negative durations and oversized inputs.
pub fn parse_edl(text: &str, fps: u32) -> Result<Edl, InterchangeError> {
    if text.len() > MAX_INTERCHANGE_BYTES {
        return Err(InterchangeError::TooLarge {
            bytes: text.len(),
            limit: MAX_INTERCHANGE_BYTES,
        });
    }
    if fps == 0 {
        return Err(InterchangeError::Syntax {
            line: 0,
            message: "fps must be > 0".to_owned(),
        });
    }
    let mut edl = Edl {
        title: String::new(),
        fps,
        events: Vec::new(),
    };
    for (idx, raw) in text.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('*') || line.starts_with('@') {
            continue;
        }
        let upper = line.to_ascii_uppercase();
        if let Some(title) = upper.strip_prefix("TITLE:") {
            let start = line.len() - title.len();
            edl.title = line[start..].trim().to_owned();
            continue;
        }
        if upper.starts_with("FCM:") {
            continue;
        }
        let Some(first) = line.chars().next() else {
            continue;
        };
        if !first.is_ascii_digit() {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 8 {
            return Err(InterchangeError::Syntax {
                line: line_no,
                message: "CMX3600 event needs at least 8 fields".to_owned(),
            });
        }
        let number = tokens[0]
            .parse::<u32>()
            .map_err(|_| InterchangeError::Syntax {
                line: line_no,
                message: "event number is not an integer".to_owned(),
            })?;
        let reel = tokens[1].to_owned();
        let track = tokens[2].to_owned();
        let transition = tokens[3].to_owned();
        let tc_tokens: Vec<&str> = tokens
            .iter()
            .skip(4)
            .filter(|t| t.matches(':').count() == 3)
            .copied()
            .collect();
        if tc_tokens.len() < 4 {
            return Err(InterchangeError::Syntax {
                line: line_no,
                message: "event is missing four timecodes".to_owned(),
            });
        }
        let parse_tc = |value: &str| {
            parse_timecode(value, fps).ok_or_else(|| InterchangeError::Syntax {
                line: line_no,
                message: format!("invalid timecode '{value}'"),
            })
        };
        let source_in = parse_tc(tc_tokens[0])?;
        let source_out = parse_tc(tc_tokens[1])?;
        let record_in = parse_tc(tc_tokens[2])?;
        let record_out = parse_tc(tc_tokens[3])?;
        if source_out < source_in || record_out < record_in {
            return Err(InterchangeError::Syntax {
                line: line_no,
                message: "event out timecode precedes in timecode".to_owned(),
            });
        }
        if edl.events.len() >= MAX_EDL_EVENTS {
            return Err(InterchangeError::TooManyEvents);
        }
        edl.events.push(EdlEvent {
            number,
            reel,
            track,
            transition,
            source_in,
            source_out,
            record_in,
            record_out,
        });
    }
    Ok(edl)
}

fn edl_reel(clip: &Clip, project: &Project) -> String {
    let source = clip
        .asset_id
        .and_then(|id| project.media_pool.iter().find(|a| a.id == id))
        .map(|a| a.name.as_str())
        .unwrap_or(clip.name.as_str());
    let stem = source.rsplit('/').next().unwrap_or(source);
    let cleaned: String = stem
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect::<String>()
        .to_ascii_uppercase();
    if cleaned.is_empty() {
        "AX".to_owned()
    } else {
        cleaned
    }
}

/// Exports a project timeline as a CMX3600 EDL with 3+ digit event numbers.
#[must_use]
pub fn write_edl(project: &Project) -> String {
    let fps = project.timeline.fps.max(1);
    let mut out = format!("TITLE: {}\nFCM: NON-DROP FRAME\n", project.name);
    let mut events: Vec<(&Clip, &str)> = Vec::new();
    for track in &project.timeline.tracks {
        let track_code = match track.kind {
            TrackKind::Video => "V",
            TrackKind::Audio => "A",
        };
        for clip in &track.clips {
            events.push((clip, track_code));
        }
    }
    events.sort_by_key(|(clip, code)| (clip.start_frame, *code, clip.id));
    for (idx, (clip, code)) in events.iter().enumerate() {
        let source_in = clip.source_in_frame.max(0);
        let source_out = source_in.saturating_add(clip.duration_frames.max(0));
        let record_in = clip.start_frame.max(0);
        let record_out = record_in.saturating_add(clip.duration_frames.max(0));
        out.push_str(&format!(
            "{:03}  {:<8} {:<5} C        {} {} {} {}\n",
            idx + 1,
            edl_reel(clip, project),
            code,
            format_timecode(source_in, fps),
            format_timecode(source_out, fps),
            format_timecode(record_in, fps),
            format_timecode(record_out, fps)
        ));
    }
    out
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Exports a project as FCPXML 1.9 (open XML compatible with major NLE tools).
#[must_use]
pub fn export_fcpxml(project: &Project) -> String {
    let fps = project.timeline.fps.max(1);
    let total = project.timeline.total_duration_frames().max(0);
    let first_video = project
        .timeline
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Video)
        .and_then(|t| t.clips.first())
        .cloned();
    let (width, height) = first_video
        .as_ref()
        .and_then(|c| c.asset_id)
        .and_then(|id| project.media_pool.iter().find(|a| a.id == id))
        .map(|a| (a.width.max(1920), a.height.max(1080)))
        .unwrap_or((1920, 1080));
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE fcpxml>\n<fcpxml version=\"1.9\">\n  <resources>\n",
    );
    out.push_str(&format!(
        "    <format id=\"r1\" name=\"FFVideoFormat{}p{}\" frameDuration=\"1/{}s\" width=\"{}\" height=\"{}\"/>\n",
        height, fps, fps, width, height
    ));
    for (i, asset) in project.media_pool.iter().enumerate() {
        let src = asset
            .path
            .as_ref()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| format!("file:///offline/{}", asset.name));
        out.push_str(&format!(
            "    <asset id=\"r{}\" name=\"{}\" src=\"{}\" start=\"0s\" duration=\"{}s\" hasVideo=\"{}\" hasAudio=\"{}\" format=\"r1\"/>\n",
            i + 2,
            xml_escape(&asset.name),
            xml_escape(&src),
            rational_time(asset.duration_frames.max(0), fps),
            if asset.width > 0 && asset.height > 0 { "1" } else { "0" },
            if asset.has_audio { "1" } else { "0" }
        ));
    }
    out.push_str("  </resources>\n  <library>\n    <event name=\"PrismLab\">\n");
    out.push_str(&format!(
        "      <project name=\"{}\">\n        <sequence format=\"r1\" duration=\"{}\" tcStart=\"0s\" tcFormat=\"NDF\">\n          <spine>\n",
        xml_escape(&project.name),
        rational_time(total, fps)
    ));
    let mut clips: Vec<&Clip> = project
        .timeline
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Video && !t.muted)
        .flat_map(|t| t.clips.iter())
        .collect();
    clips.sort_by_key(|c| (c.start_frame, c.id));
    for clip in clips {
        let asset_index = clip
            .asset_id
            .and_then(|id| project.media_pool.iter().position(|a| a.id == id));
        let ref_id = match asset_index {
            Some(i) => format!("r{}", i + 2),
            None => "r999".to_owned(),
        };
        let lane = "0";
        out.push_str(&format!(
            "            <asset-clip ref=\"{}\" lane=\"{}\" offset=\"{}s\" name=\"{}\" duration=\"{}s\" start=\"{}s\"/>\n",
            ref_id,
            lane,
            rational_time(clip.start_frame.max(0), fps),
            xml_escape(&clip.name),
            rational_time(clip.duration_frames.max(0), fps),
            rational_time(clip.source_in_frame.max(0), fps)
        ));
    }
    out.push_str("          </spine>\n        </sequence>\n      </project>\n    </event>\n  </library>\n</fcpxml>\n");
    out
}

fn rational_time(frames: i64, fps: u32) -> String {
    format!("{}/{}s", frames.max(0), fps.max(1))
}

/// Exports an OpenTimelineIO JSON timeline (OTIO 0.15 schema) with tracks, clips and media references.
#[must_use]
pub fn export_otio(project: &Project) -> String {
    let fps = project.timeline.fps.max(1);
    let tracks: Vec<serde_json::Value> = project
        .timeline
        .tracks
        .iter()
        .map(|track| {
            let children: Vec<serde_json::Value> = track
                .clips
                .iter()
                .map(|clip| {
                    let target = clip
                        .asset_id
                        .and_then(|id| project.media_pool.iter().find(|a| a.id == id))
                        .and_then(|a| a.path.as_ref())
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let available = clip
                        .asset_id
                        .and_then(|id| project.media_pool.iter().find(|a| a.id == id))
                        .map(|a| a.duration_frames.max(0))
                        .unwrap_or(clip.duration_frames.max(0));
                    serde_json::json!({
                        "OTIO_SCHEMA": "Clip.1",
                        "name": clip.name,
                        "source_range": time_range(clip.start_frame.max(0), clip.duration_frames.max(0), fps),
                        "media_reference": {
                            "OTIO_SCHEMA": "ExternalReference.1",
                            "target_url": target,
                            "available_range": time_range(0, available, fps)
                        },
                        "metadata": {
                            "prismlab": {
                                "clip_id": clip.id,
                                "track_id": clip.track_id,
                                "start_frame": clip.start_frame,
                                "source_in_frame": clip.source_in_frame,
                                "duration_frames": clip.duration_frames
                            }
                        }
                    })
                })
                .collect();
            let kind = match track.kind {
                TrackKind::Video => "Video",
                TrackKind::Audio => "Audio",
            };
            serde_json::json!({
                "OTIO_SCHEMA": "Track.1",
                "name": track.name,
                "kind": kind,
                "metadata": {},
                "source_range": null,
                "children": children
            })
        })
        .collect();
    let timeline = serde_json::json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": project.name,
        "global_start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": fps, "value": 0 },
        "metadata": { "prismlab": { "fps": fps } },
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "name": "tracks",
            "metadata": {},
            "source_range": null,
            "children": tracks
        }
    });
    serde_json::to_string_pretty(&timeline).unwrap_or_else(|_| "{}".to_owned())
}

fn time_range(start: i64, duration: i64, fps: u32) -> serde_json::Value {
    serde_json::json!({
        "OTIO_SCHEMA": "TimeRange.1",
        "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": fps, "value": start },
        "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": fps, "value": duration }
    })
}

/// Lightweight summary produced when inspecting an OTIO JSON timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtioSummary {
    pub name: String,
    pub fps: u32,
    pub track_count: usize,
    pub clip_count: usize,
}

/// Parses an OTIO JSON document exported by [`export_otio`] (or compatible tools) and returns a summary.
pub fn import_otio_summary(json: &str) -> Result<OtioSummary, InterchangeError> {
    if json.len() > MAX_INTERCHANGE_BYTES {
        return Err(InterchangeError::TooLarge {
            bytes: json.len(),
            limit: MAX_INTERCHANGE_BYTES,
        });
    }
    let root: serde_json::Value =
        serde_json::from_str(json).map_err(|e| InterchangeError::Json(e.to_string()))?;
    let schema = root
        .get("OTIO_SCHEMA")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    if !schema.starts_with("Timeline.") {
        return Err(InterchangeError::Unsupported(format!(
            "expected OTIO Timeline schema, found '{schema}'"
        )));
    }
    let tracks = root
        .get("tracks")
        .and_then(|t| t.get("children"))
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let clip_count = tracks
        .iter()
        .map(|t| {
            t.get("children")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len)
        })
        .sum();
    let fps = root
        .get("global_start_time")
        .and_then(|t| t.get("rate"))
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(24.0)
        .round()
        .clamp(1.0, 240.0) as u32;
    Ok(OtioSummary {
        name: root
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_owned(),
        fps,
        track_count: tracks.len(),
        clip_count,
    })
}

/// AAF export is deliberately rejected: writing a valid structured-storage AAF requires the
/// AAF SDK (or a complete clean-room structured storage writer) and is not claimed here.
pub fn export_aaf(_project: &Project) -> Result<Vec<u8>, InterchangeError> {
    Err(InterchangeError::Unsupported(
        "AAF export is not implemented: it requires structured storage + AAF object model support"
            .to_owned(),
    ))
}

/// Built-in sample EDL for tests and the demo media bin.
#[must_use]
pub fn sample_edl() -> &'static str {
    "TITLE: PRISMLAB SAMPLE\nFCM: NON-DROP FRAME\n001  AX       V     C        00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00\n002  AX       A     C        00:00:00:00 00:00:03:00 01:00:00:00 01:00:03:00\n"
}
