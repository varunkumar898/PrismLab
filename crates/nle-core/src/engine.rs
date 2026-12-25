use crate::CoreError;
use crate::commands::UndoStack;
use crate::model::{
    Clip, ColorGrade, Marker, MediaAsset, Page, Project, Timecode, Timeline, Tool, Track,
    TrackKind, ViewerFocus,
};
use crate::shortcuts::Action;
use rayon::prelude::*;
use rayon::{ThreadPool, ThreadPoolBuilder};
use serde::{Deserialize, Serialize};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Serializable view of the entire editor state for UI rendering.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditorSnapshot {
    pub project: Project,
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

/// Core pure-Rust NLE state machine with a bounded `rayon` work-stealing pool.
#[derive(Debug)]
pub struct EditorEngine {
    project: Project,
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
        let mut engine = Self {
            project,
            active_page: Page::Edit,
            active_tool: Tool::Select,
            viewer_focus: ViewerFocus::Timeline,
            selected_clip_id: Some(101),
            playing: false,
            shuttle_speed: 0,
            zoom_to_fit: true,
            next_id: 500,
            history: UndoStack::default(),
            last_status: "Ready — Press Shift+2..8 for pages, Space/J/K/L for transport".to_owned(),
            pool,
            waveform_samples: Vec::new(),
        };
        engine.waveform_samples = engine.compute_waveform_summary(64);
        Ok(engine)
    }

    /// Creates a fresh empty project (no pre-seeded cached clips on timeline or media pool).
    pub fn new_empty() -> Result<Self, CoreError> {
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
            name: "New Project 1".to_owned(),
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
        Ok(Self {
            project,
            active_page: Page::Edit,
            active_tool: Tool::Select,
            viewer_focus: ViewerFocus::Timeline,
            selected_clip_id: None,
            playing: false,
            shuttle_speed: 0,
            zoom_to_fit: true,
            next_id: 1,
            history: UndoStack::default(),
            last_status: String::new(),
            pool,
            waveform_samples: Vec::new(),
        })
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
            project: self.project.clone(),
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
        self.project.timeline.playhead_frame = frame.clamp(0, max_frame);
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
            self.last_status = format!("Updated grade on clip #{target_id}");
        }
    }

    /// Frame-accurate non-destructive trim of a clip's left (`in`) or right (`out`) edge.
    /// `edge`: `"left"` or `"right"`. `delta` is measured in frames.
    pub fn trim_clip(&mut self, clip_id: u64, edge: &str, delta: i64) -> bool {
        let prev = self.project.timeline.clone();
        let mut changed = false;

        for track in &mut self.project.timeline.tracks {
            if track.locked {
                continue;
            }
            if let Some(clip) = track.clips.iter_mut().find(|c| c.id == clip_id) {
                match edge {
                    "left" => {
                        let max_shift = clip.duration_frames - 1;
                        let applied = delta.clamp(-clip.start_frame, max_shift);
                        if applied != 0 && clip.source_in_frame + applied >= 0 {
                            clip.start_frame += applied;
                            clip.duration_frames -= applied;
                            clip.source_in_frame += applied;
                            changed = true;
                        }
                    }
                    "right" => {
                        let min_dur = 1_i64;
                        let new_dur = (clip.duration_frames + delta).max(min_dur);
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
            self.last_status = format!("Trimmed clip #{clip_id} {edge} edge by {delta:+}f");
        } else {
            self.last_status = format!("Trim ignored on clip #{clip_id} (locked, boundary, or invalid edge)");
        }
        changed
    }

    /// Moves a clip to a new start frame and optionally onto a different unlocked track.
    pub fn move_clip(&mut self, clip_id: u64, new_start_frame: i64, target_track_id: Option<u64>) -> bool {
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

        let dest_idx = target_track_id
            .and_then(|tid| self.project.timeline.tracks.iter().position(|t| t.id == tid && !t.locked))
            .unwrap_or(src_idx);

        clip.start_frame = new_start_frame.max(0);
        clip.track_id = self.project.timeline.tracks[dest_idx].id;
        self.project.timeline.tracks[dest_idx].clips.push(clip);
        self.project.timeline.tracks[dest_idx]
            .clips
            .sort_by_key(|c| c.start_frame);

        self.history.push(prev);
        self.last_status = format!("Moved clip #{clip_id} to frame {}", new_start_frame.max(0));
        true
    }

    /// Toggles track mute state.
    pub fn toggle_track_mute(&mut self, track_id: u64) -> bool {
        for track in &mut self.project.timeline.tracks {
            if track.id == track_id {
                track.muted = !track.muted;
                self.last_status = format!(
                    "Track {} {}",
                    track.name,
                    if track.muted { "muted" } else { "unmuted" }
                );
                return true;
            }
        }
        false
    }

    /// Toggles track lock state.
    pub fn toggle_track_lock(&mut self, track_id: u64) -> bool {
        for track in &mut self.project.timeline.tracks {
            if track.id == track_id {
                track.locked = !track.locked;
                self.last_status = format!(
                    "Track {} {}",
                    track.name,
                    if track.locked { "locked" } else { "unlocked" }
                );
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
        self.next_id += 1;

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
            TrackKind::Video => "#2b6cb0",
            TrackKind::Audio => "#2f855a",
        };
        track.clips.push(Clip {
            id: new_id,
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
        self.last_status = format!("Added {} (#{new_id}) at frame {}", asset.name, place_at.max(0));
        Some(new_id)
    }

    /// Exports the current project as pretty-printed JSON.
    pub fn export_project_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(&self.project)
    }

    /// Replaces the current project from a validated JSON payload.
    pub fn import_project_json(&mut self, json: &str) -> Result<(), serde_json::Error> {
        let project: Project = serde_json::from_str(json)?;
        self.project = project;
        self.history = UndoStack::default();
        self.selected_clip_id = None;
        self.waveform_samples = self.compute_waveform_summary(64);
        self.last_status = format!("Loaded project '{}'", self.project.name);
        Ok(())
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
                let f = self.project.timeline.playhead_frame;
                self.project.timeline.mark_in = Some(f);
                self.last_status = format!("Mark In set at frame {f}");
            }
            Action::MarkOut => {
                let f = self.project.timeline.playhead_frame;
                self.project.timeline.mark_out = Some(f);
                self.last_status = format!("Mark Out set at frame {f}");
            }
            Action::ClearMarks => {
                self.project.timeline.mark_in = None;
                self.project.timeline.mark_out = None;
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
                    color_hex: "#38bdf8".to_owned(),
                });
                self.history.push(prev);
                self.last_status = format!("Added marker at frame {frame}");
            }
            Action::DeleteClip { ripple } => self.delete_selected_clip(ripple),
            Action::Undo => {
                if let Some(prev) = self.history.undo(&self.project.timeline) {
                    self.project.timeline = prev;
                    self.last_status = "Undo applied".to_owned();
                } else {
                    self.last_status = "Nothing to undo".to_owned();
                }
            }
            Action::Redo => {
                if let Some(next) = self.history.redo(&self.project.timeline) {
                    self.project.timeline = next;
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
            },
            MediaAsset {
                id: 2,
                name: "A002_CloseUp_Dialogue.mov".to_owned(),
                duration_frames: 144,
                resolution: "3840x2160".to_owned(),
                codec: "DNxHR HQX".to_owned(),
                fps: 24,
            },
            MediaAsset {
                id: 3,
                name: "B001_B_Roll_Motion.mov".to_owned(),
                duration_frames: 120,
                resolution: "1920x1080".to_owned(),
                codec: "H.265 10-bit".to_owned(),
                fps: 24,
            },
            MediaAsset {
                id: 4,
                name: "MX_Score_Stem_Stereo.wav".to_owned(),
                duration_frames: 360,
                resolution: "48kHz / 24-bit".to_owned(),
                codec: "PCM".to_owned(),
                fps: 24,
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
