use crate::icons::{self, TransportIcon};
use crate::preview::PreviewTexture;
use crate::theme;
use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Vec2,
};
use nle_core::graph::{FX_CORE_FAMILIES, FxDescriptor, FxParamSpec, fx_descriptors_in_family};
use nle_core::{
    Action, Clip, ClipGraphLink, ClipGraphNode, ClipNodeGraph, ClipTransitionSpec,
    DEFAULT_TIMELINE_START_HOUR, EditorEngine, EditorSnapshot, KEYFRAME_PARAMS, NodeGraphParams,
    Timecode, Tool, TrackKind, transform_param,
};
use std::collections::HashMap;

// Typography scale: one hierarchy across every Edit page panel.
const FONT_PANEL_TITLE: f32 = 11.0_f32;
const FONT_SECTION: f32 = 9.5_f32;
const FONT_BODY: f32 = 10.5_f32;
const FONT_META: f32 = 9.0_f32;
const FONT_TC: f32 = 12.5_f32;

fn panel_title(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .strong()
            .size(FONT_PANEL_TITLE)
            .color(theme::TEXT_PRIMARY),
    );
}

fn section_label(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .strong()
            .size(FONT_SECTION)
            .color(theme::TEXT_SECONDARY),
    );
}

fn meta_label(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(FONT_META)
            .color(theme::TEXT_MUTED),
    );
}

/// True when the timeline should be displayed with SMPTE 29.97 drop-frame timecode.
fn timeline_drop_frame(snap: &EditorSnapshot) -> bool {
    let tl = &snap.project.timeline;
    tl.fps == 29
        || snap
            .project
            .media_pool
            .iter()
            .filter_map(|a| a.fps_rational)
            .any(|r| r.num == 30_000 && r.den == 1_001)
}

/// Formats a timeline frame as SMPTE timecode starting at the project's 1-hour start
/// (`01:00:00:00`, or drop-frame `01:00:00;00` for 29.97 projects).
fn timeline_tc(tc: Timecode, drop_frame: bool, frame: i64) -> String {
    if drop_frame {
        Timecode::format_drop_frame_2997(frame, DEFAULT_TIMELINE_START_HOUR)
    } else {
        tc.format_timeline_frames(frame, DEFAULT_TIMELINE_START_HOUR)
    }
}

/// Returns the longest prefix of `text` that fits `max_w`, appending an ellipsis when clipped.
fn truncate_to_width(painter: &egui::Painter, text: &str, font: FontId, max_w: f32) -> String {
    if max_w <= 2.0_f32 || text.is_empty() {
        return String::new();
    }
    if painter
        .layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE)
        .size()
        .x
        <= max_w
    {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0_usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let mut candidate: String = chars[..mid].iter().collect();
        candidate.push('…');
        let width = painter
            .layout_no_wrap(candidate, font.clone(), Color32::WHITE)
            .size()
            .x;
        if width <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo == 0 {
        String::new()
    } else {
        let mut out: String = chars[..lo].iter().collect();
        out.push('…');
        out
    }
}

fn track_kind_color(kind: TrackKind) -> Color32 {
    match kind {
        TrackKind::Video => theme::ACCENT_BLUE,
        TrackKind::Audio => theme::ACCENT_GREEN,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditDragKind {
    VideoTransition,
    AudioTransition,
    Title,
    Subtitle,
    VideoFx,
    AudioFx,
}

#[derive(Debug, Clone)]
struct EditDragPayload {
    kind: EditDragKind,
    label: String,
    tag: &'static str,
    color: Color32,
}

#[derive(Debug, Clone)]
enum EditDropTarget {
    Clip {
        clip_id: u64,
        track_id: u64,
        track_kind: TrackKind,
        clip_start: i64,
        clip_duration: i64,
        drop_frame: i64,
    },
    Track {
        track_id: u64,
        track_kind: TrackKind,
        drop_frame: i64,
    },
}

fn node_params_for_fx(label: &str) -> NodeGraphParams {
    let lower = label.to_ascii_lowercase();
    if lower.contains("blur") || lower.contains("cinefocus") {
        NodeGraphParams::Blur { radius: 6.0_f32 }
    } else if lower.contains("contrast") {
        NodeGraphParams::ColorCorrect {
            lift: -0.04_f32,
            gamma: 0.0_f32,
            gain: 1.15_f32,
            saturation: 1.08_f32,
        }
    } else if lower.contains("dehaze") {
        NodeGraphParams::ColorCorrect {
            lift: -0.06_f32,
            gamma: 0.05_f32,
            gain: 1.12_f32,
            saturation: 1.15_f32,
        }
    } else if lower.contains("color")
        || lower.contains("gamut")
        || lower.contains("chromatic")
        || lower.contains("despill")
        || lower.contains("glow")
        || lower.contains("haze")
        || lower.contains("light")
        || lower.contains("flare")
    {
        NodeGraphParams::ColorCorrect {
            lift: 0.0_f32,
            gamma: 0.0_f32,
            gain: 1.0_f32,
            saturation: 1.0_f32,
        }
    } else {
        NodeGraphParams::Identity
    }
}

fn apply_fx_node_to_clip(
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    clip_id: u64,
    payload: &EditDragPayload,
) {
    let existing = snap
        .project
        .timeline
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter())
        .find(|c| c.id == clip_id)
        .and_then(|c| c.node_graph.clone());
    let mut graph = existing.unwrap_or_else(ClipNodeGraph::default);
    let prev_id = graph.nodes.last().map(|n| n.id);
    let next_id = graph
        .nodes
        .iter()
        .map(|n| n.id)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let idx = graph.nodes.len() as f32;
    let node_kind = if payload.kind == EditDragKind::AudioFx {
        "AudioFX"
    } else {
        "VideoFX"
    };
    graph.nodes.push(ClipGraphNode {
        id: next_id,
        name: payload.label.clone(),
        kind: node_kind.to_owned(),
        pos_x: 120.0_f32 + idx * 140.0_f32,
        pos_y: 80.0_f32,
        bypassed: false,
        params: node_params_for_fx(&payload.label),
        comments: String::new(),
        frame_script: String::new(),
        keyframes: Vec::new(),
    });
    if let Some(from) = prev_id {
        graph.links.push(ClipGraphLink { from, to: next_id });
    }
    graph.selected = Some(next_id);
    engine.select_clip(Some(clip_id));
    engine.set_selected_clip_node_graph(Some(graph));
}

fn apply_edit_drop(
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    payload: &EditDragPayload,
    target: EditDropTarget,
) {
    let tl = &snap.project.timeline;
    let fps = i64::from(tl.fps.max(1));
    let title_dur = fps.saturating_mul(3);
    let transition_dur = (fps / 2).max(12);

    let first_video_track = || {
        tl.tracks
            .iter()
            .find(|t| t.kind == TrackKind::Video && !t.locked)
            .map(|t| t.id)
    };

    match payload.kind {
        EditDragKind::VideoTransition | EditDragKind::AudioTransition => {
            let spec = ClipTransitionSpec {
                kind: payload.label.clone(),
                duration_frames: transition_dur,
                ..ClipTransitionSpec::default()
            };
            match target {
                EditDropTarget::Clip {
                    clip_id,
                    track_id,
                    clip_start,
                    clip_duration,
                    drop_frame,
                    ..
                } => {
                    let clip_end = clip_start.saturating_add(clip_duration);
                    let edge_frame =
                        if (drop_frame - clip_start).abs() <= (clip_end - drop_frame).abs() {
                            clip_start
                        } else {
                            clip_end
                        };
                    engine.select_clip(Some(clip_id));
                    engine.set_selected_clip_transition(Some(spec));
                    engine.add_transition(track_id, edge_frame, &payload.label, transition_dur);
                }
                EditDropTarget::Track {
                    track_id,
                    drop_frame,
                    ..
                } => {
                    engine.add_transition(track_id, drop_frame, &payload.label, transition_dur);
                    if let Some(clip) = tl.tracks.iter().find(|t| t.id == track_id).and_then(|t| {
                        t.clips.iter().min_by_key(|c| {
                            let mid = c.start_frame + c.duration_frames / 2;
                            (mid - drop_frame).abs()
                        })
                    }) {
                        engine.select_clip(Some(clip.id));
                        engine.set_selected_clip_transition(Some(spec));
                    }
                }
            }
        }
        EditDragKind::Title | EditDragKind::Subtitle => {
            let (track_id, track_kind, drop_frame) = match target {
                EditDropTarget::Clip {
                    track_id,
                    track_kind,
                    drop_frame,
                    ..
                }
                | EditDropTarget::Track {
                    track_id,
                    track_kind,
                    drop_frame,
                } => (track_id, track_kind, drop_frame),
            };
            let target_tid = if track_kind == TrackKind::Video {
                Some(track_id)
            } else {
                first_video_track()
            }
            .unwrap_or_else(|| engine.add_track("Video 1", TrackKind::Video));
            engine.add_title_clip(target_tid, drop_frame, title_dur, &payload.label);
        }
        EditDragKind::VideoFx | EditDragKind::AudioFx => match target {
            EditDropTarget::Clip { clip_id, .. } => {
                apply_fx_node_to_clip(engine, snap, clip_id, payload);
            }
            EditDropTarget::Track {
                track_id,
                drop_frame,
                ..
            } => {
                let target_clip_id = tl.tracks.iter().find(|t| t.id == track_id).and_then(|t| {
                    t.clips
                        .iter()
                        .find(|c| {
                            drop_frame >= c.start_frame
                                && drop_frame <= c.start_frame.saturating_add(c.duration_frames)
                        })
                        .or_else(|| {
                            t.clips.iter().min_by_key(|c| {
                                let mid = c.start_frame + c.duration_frames / 2;
                                (mid - drop_frame).abs()
                            })
                        })
                        .map(|c| c.id)
                });
                if let Some(clip_id) = target_clip_id {
                    apply_fx_node_to_clip(engine, snap, clip_id, payload);
                }
            }
        },
    }
}

pub struct EditPageState {
    pub left_tab: usize, // 0=Media Pool, 1=Effects, 2=Index, 3=Sound Library, 4=Keyframes
    pub inspector_tab: usize, // 0=Video, 1=Audio, 2=Effects, 3=Transition, 4=Image, 5=File
    pub show_mixer: bool,
    pub show_metadata: bool,
    pub show_inspector: bool,
    pub show_parameters: bool,
    pub bins_ratio: f32,
    pub pool_ratio: f32,
    pub insp_ratio: f32,
    pub upper_ratio: f32,
    pub timeline_zoom: f32,
    pub timeline_scroll_frames: f32,
    pub params_height: f32,
    pub dim_audio: bool,
    pub monitor_volume: f32,
    pub preview: PreviewTexture,
    pub thumb_cache: HashMap<(u64, i64), TextureHandle>,
    pub waveform_cache: HashMap<(u64, usize), Vec<f32>>,
    pub fx_param_overrides: HashMap<(&'static str, &'static str), f32>,
    pub expanded_fx_family: Option<&'static str>,
    pub expanded_fx_id: Option<&'static str>,
    dragging_item: Option<EditDragPayload>,
}

impl std::fmt::Debug for EditPageState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditPageState")
            .field("left_tab", &self.left_tab)
            .field("inspector_tab", &self.inspector_tab)
            .field("thumb_cache_len", &self.thumb_cache.len())
            .field("waveform_cache_len", &self.waveform_cache.len())
            .field("fx_override_count", &self.fx_param_overrides.len())
            .finish_non_exhaustive()
    }
}

impl Default for EditPageState {
    fn default() -> Self {
        Self::new()
    }
}

impl EditPageState {
    pub fn new() -> Self {
        Self {
            left_tab: 0,
            inspector_tab: 0,
            show_mixer: false,
            show_metadata: false,
            show_inspector: true,
            show_parameters: true,
            bins_ratio: 0.09_f32,
            pool_ratio: 0.20_f32,
            insp_ratio: 0.24_f32,
            upper_ratio: 0.50_f32,
            timeline_zoom: 1.0_f32,
            timeline_scroll_frames: 0.0_f32,
            params_height: 118.0_f32,
            dim_audio: false,
            monitor_volume: 0.85_f32,
            preview: PreviewTexture::default(),
            thumb_cache: HashMap::new(),
            waveform_cache: HashMap::new(),
            fx_param_overrides: HashMap::new(),
            expanded_fx_family: None,
            expanded_fx_id: None,
            dragging_item: None,
        }
    }
}

fn draw_top_tab_icon(painter: &egui::Painter, idx: usize, center: Pos2, color: Color32) {
    let s = Stroke::new(1.15_f32, color);
    let r = 4.6_f32;
    match idx {
        0 => {
            // Media Pool: layered bin folder
            let body = Rect::from_center_size(
                Pos2::new(center.x, center.y + 0.8_f32),
                Vec2::new(r * 2.1_f32, r * 1.4_f32),
            );
            painter.rect_stroke(body, CornerRadius::same(1), s, StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(body.left() + 0.5_f32, body.top() - 2.0_f32),
                    Pos2::new(body.left() + 4.5_f32, body.top() - 2.0_f32),
                ],
                s,
            );
        }
        1 => {
            // Effects: sparkle diamond
            icons::draw_badge_fx(painter, center, 10.5_f32, color);
        }
        2 => {
            // Index: stacked list bars
            for dy in [-3.0_f32, 0.0_f32, 3.0_f32] {
                painter.circle_filled(Pos2::new(center.x - 4.0_f32, center.y + dy), 0.9_f32, color);
                painter.line_segment(
                    [
                        Pos2::new(center.x - 1.5_f32, center.y + dy),
                        Pos2::new(center.x + 4.5_f32, center.y + dy),
                    ],
                    Stroke::new(1.1_f32, color),
                );
            }
        }
        3 => {
            // Sound Library: audio waveform bars
            for (dx, h) in [
                (-4.0_f32, 2.2_f32),
                (-1.4_f32, 4.4_f32),
                (1.4_f32, 3.2_f32),
                (4.0_f32, 1.8_f32),
            ] {
                painter.line_segment(
                    [
                        Pos2::new(center.x + dx, center.y - h),
                        Pos2::new(center.x + dx, center.y + h),
                    ],
                    Stroke::new(1.25_f32, color),
                );
            }
        }
        _ => {
            // Keyframes: hollow diamond
            painter.add(egui::Shape::closed_line(
                vec![
                    Pos2::new(center.x, center.y - r),
                    Pos2::new(center.x + r, center.y),
                    Pos2::new(center.x, center.y + r),
                    Pos2::new(center.x - r, center.y),
                ],
                s,
            ));
        }
    }
}

fn draw_top_right_icon(painter: &egui::Painter, kind: &str, center: Pos2, color: Color32) {
    let s = Stroke::new(1.15_f32, color);
    match kind {
        "mixer" => {
            for (dx, ky) in [
                (-3.6_f32, -1.5_f32),
                (0.0_f32, 2.0_f32),
                (3.6_f32, -0.5_f32),
            ] {
                painter.line_segment(
                    [
                        Pos2::new(center.x + dx, center.y - 4.5_f32),
                        Pos2::new(center.x + dx, center.y + 4.5_f32),
                    ],
                    Stroke::new(0.95_f32, color),
                );
                painter.rect_filled(
                    Rect::from_center_size(
                        Pos2::new(center.x + dx, center.y + ky),
                        Vec2::new(3.0_f32, 2.0_f32),
                    ),
                    CornerRadius::ZERO,
                    color,
                );
            }
        }
        "metadata" => {
            let tag = Rect::from_center_size(center, Vec2::new(9.5_f32, 7.5_f32));
            painter.rect_stroke(tag, CornerRadius::same(1), s, StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(tag.left() + 2.0_f32, center.y - 1.2_f32),
                    Pos2::new(tag.right() - 2.0_f32, center.y - 1.2_f32),
                ],
                Stroke::new(0.9_f32, color),
            );
            painter.line_segment(
                [
                    Pos2::new(tag.left() + 2.0_f32, center.y + 1.5_f32),
                    Pos2::new(tag.right() - 3.5_f32, center.y + 1.5_f32),
                ],
                Stroke::new(0.9_f32, color),
            );
        }
        "inspector" => {
            let box_r = Rect::from_center_size(center, Vec2::new(9.5_f32, 8.5_f32));
            painter.rect_stroke(box_r, CornerRadius::same(1), s, StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(box_r.right() - 3.2_f32, box_r.top() + 0.5_f32),
                    Pos2::new(box_r.right() - 3.2_f32, box_r.bottom() - 0.5_f32),
                ],
                s,
            );
        }
        _ => {
            // Quick Export: tray + up arrow
            let tray = Rect::from_center_size(
                Pos2::new(center.x, center.y + 1.6_f32),
                Vec2::new(9.0_f32, 4.6_f32),
            );
            painter.line_segment([tray.left_top(), tray.left_bottom()], s);
            painter.line_segment([tray.left_bottom(), tray.right_bottom()], s);
            painter.line_segment([tray.right_bottom(), tray.right_top()], s);
            painter.line_segment(
                [
                    Pos2::new(center.x, center.y + 1.5_f32),
                    Pos2::new(center.x, center.y - 4.2_f32),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - 2.4_f32, center.y - 1.8_f32),
                    Pos2::new(center.x, center.y - 4.2_f32),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x + 2.4_f32, center.y - 1.8_f32),
                    Pos2::new(center.x, center.y - 4.2_f32),
                ],
                s,
            );
        }
    }
}

fn top_toolbar_chip(
    ui: &mut egui::Ui,
    icon_kind: &str,
    tab_idx: Option<usize>,
    label: &str,
    active: bool,
    tooltip: &str,
) -> egui::Response {
    let text_color = if active {
        Color32::WHITE
    } else {
        theme::TEXT_SECONDARY
    };
    let font = FontId::proportional(FONT_BODY);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), text_color);
    let w = 18.0_f32 + galley.size().x + 10.0_f32;
    let h = 21.0_f32;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let resp = resp.on_hover_text(tooltip);
    let hovered = resp.hovered();
    let p = ui.painter_at(rect);
    if active || hovered {
        p.rect_filled(
            rect,
            CornerRadius::same(2),
            if active {
                theme::BG_PANEL_RAISED
            } else {
                theme::BG_PANEL
            },
        );
    }
    let ic_col = if active {
        Color32::WHITE
    } else if hovered {
        theme::TEXT_PRIMARY
    } else {
        theme::TEXT_SECONDARY
    };
    let ic_center = Pos2::new(rect.left() + 10.5_f32, rect.center().y);
    if let Some(i) = tab_idx {
        draw_top_tab_icon(&p, i, ic_center, ic_col);
    } else {
        draw_top_right_icon(&p, icon_kind, ic_center, ic_col);
    }
    p.text(
        Pos2::new(rect.left() + 20.0_f32, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        ic_col,
    );
    if active {
        p.line_segment(
            [
                Pos2::new(rect.left() + 2.0_f32, rect.bottom() - 0.5_f32),
                Pos2::new(rect.right() - 2.0_f32, rect.bottom() - 0.5_f32),
            ],
            Stroke::new(1.8_f32, theme::ACCENT_RED),
        );
    }
    resp
}

pub fn draw_edit_toolbar(
    ui: &mut egui::Ui,
    state: &mut EditPageState,
    snap: &EditorSnapshot,
    engine: &mut EditorEngine,
) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0_f32;
        for (i, label) in [
            "Media Pool",
            "Effects",
            "Index",
            "Sound Library",
            "Keyframes",
        ]
        .iter()
        .enumerate()
        {
            let active = state.left_tab == i;
            if top_toolbar_chip(
                ui,
                "",
                Some(i),
                label,
                active,
                &format!("Show {label} panel"),
            )
            .clicked()
            {
                state.left_tab = i;
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 3.0_f32;
            if top_toolbar_chip(
                ui,
                "inspector",
                None,
                "Inspector",
                state.show_inspector,
                "Toggle clip properties Inspector",
            )
            .clicked()
            {
                state.show_inspector = !state.show_inspector;
            }
            if top_toolbar_chip(
                ui,
                "metadata",
                None,
                "Metadata",
                state.show_metadata,
                "Toggle metadata panel",
            )
            .clicked()
            {
                state.show_metadata = !state.show_metadata;
            }
            if top_toolbar_chip(
                ui,
                "mixer",
                None,
                "Mixer",
                state.show_mixer,
                "Toggle audio mixer panel",
            )
            .clicked()
            {
                state.show_mixer = !state.show_mixer;
            }
            if top_toolbar_chip(
                ui,
                "export",
                None,
                "Quick Export",
                false,
                "Open Deliver page for export settings",
            )
            .clicked()
            {
                engine.apply_action(Action::SwitchPage {
                    page: nle_core::Page::Deliver,
                });
            }
            ui.separator();
            let (dirty_label, dirty_color) = if snap.dirty {
                ("Edited", theme::ACCENT_AMBER)
            } else {
                ("Saved", theme::TEXT_MUTED)
            };
            ui.label(
                egui::RichText::new(dirty_label)
                    .strong()
                    .size(FONT_META)
                    .color(dirty_color),
            );
            ui.label(
                egui::RichText::new(&snap.project.name)
                    .size(FONT_META)
                    .color(theme::TEXT_SECONDARY),
            );
        });
    });
}

pub fn draw_edit_page(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    state: &mut EditPageState,
) {
    let tl = &snap.project.timeline;
    let tc = Timecode { fps: tl.fps };
    let drop_frame = timeline_drop_frame(snap);
    let playhead_tc = timeline_tc(tc, drop_frame, tl.playhead_frame);
    let total_tc = timeline_tc(tc, drop_frame, tl.total_duration_frames());
    let avail = ui.available_size();
    let tool_strip_h = 28.0_f32;
    let params_h = if state.show_parameters {
        state.params_height.clamp(68.0_f32, 240.0_f32)
    } else {
        0.0_f32
    };
    let upper_h = (avail.y * state.upper_ratio).clamp(
        160.0_f32,
        (avail.y - 190.0_f32 - params_h * 0.45_f32).max(165.0_f32),
    );
    let lower_h = (avail.y - upper_h - tool_strip_h - params_h - 16.0_f32).max(110.0_f32);

    let bins_w = (avail.x * state.bins_ratio).clamp(80.0_f32, (avail.x * 0.22_f32).max(100.0_f32));
    let pool_w = (avail.x * state.pool_ratio).clamp(150.0_f32, (avail.x * 0.36_f32).max(170.0_f32));
    let insp_w = if state.show_inspector {
        (avail.x * state.insp_ratio).clamp(190.0_f32, (avail.x * 0.38_f32).max(210.0_f32))
    } else {
        0.0_f32
    };
    let splitter_total = if state.show_inspector {
        18.0_f32
    } else {
        12.0_f32
    };
    let viewer_w = (avail.x - bins_w - pool_w - insp_w - splitter_total).max(200.0_f32);

    // ── UPPER ROW: Bins | Master Pool | Viewer | Inspector ───────────────────
    ui.horizontal(|ui| {
        // Bins & Smart Bins
        ui.allocate_ui_with_layout(
            Vec2::new(bins_w, upper_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                egui::Frame::NONE
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(bins_w - 12.0_f32, upper_h - 12.0_f32));
                        panel_title(ui, "Bins");
                        ui.separator();
                        // Active (root) bin row with a colored indicator dot.
                        egui::Frame::NONE
                            .fill(theme::BG_PANEL_RAISED)
                            .corner_radius(CornerRadius::same(2))
                            .inner_margin(egui::Margin::symmetric(5, 3))
                            .show(ui, |ui| {
                                ui.set_min_width((bins_w - 24.0_f32).max(40.0_f32));
                                ui.horizontal(|ui| {
                                    let (dot_rect, _) = ui.allocate_exact_size(
                                        Vec2::splat(8.0_f32),
                                        Sense::hover(),
                                    );
                                    ui.painter().circle_filled(
                                        dot_rect.center(),
                                        2.8_f32,
                                        theme::ACCENT_RED,
                                    );
                                    ui.label(
                                        egui::RichText::new("Master")
                                            .strong()
                                            .size(FONT_BODY)
                                            .color(theme::TEXT_PRIMARY),
                                    );
                                });
                            });
                        ui.add_space(10.0_f32);
                        section_label(ui, "Smart Bins");
                        ui.separator();
                        meta_label(ui, "Keywords");
                        meta_label(ui, "Collections");
                    });
            },
        );

        // Splitter: Bins | Pool
        draw_v_splitter(ui, upper_h, |dx| {
            state.bins_ratio =
                (state.bins_ratio + dx / avail.x.max(1.0_f32)).clamp(0.06_f32, 0.22_f32);
        });

        // Master Media Pool / Left Tab
        ui.allocate_ui_with_layout(
            Vec2::new(pool_w, upper_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                egui::Frame::NONE
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(pool_w - 12.0_f32, upper_h - 12.0_f32));
                        let hdr = match state.left_tab {
                            0 => "Master",
                            1 => "Effects",
                            2 => "Index",
                            3 => "Sound Library",
                            _ => "Keyframes",
                        };
                        panel_title(ui, hdr);
                        ui.separator();
                        egui::ScrollArea::vertical()
                            .id_salt("edit_pool_scroll")
                            .show(ui, |ui| {
                                if state.left_tab == 0 && snap.project.media_pool.is_empty() {
                                    ui.add_space(36.0_f32);
                                    ui.vertical_centered(|ui| {
                                        ui.label(
                                            egui::RichText::new("No clips in media pool")
                                                .strong()
                                                .size(12.5_f32)
                                                .color(theme::TEXT_MUTED),
                                        );
                                        ui.label(
                                            egui::RichText::new(
                                                "Add clips from Media Storage to get started",
                                            )
                                            .size(10.0_f32)
                                            .color(theme::TEXT_MUTED),
                                        );
                                    });
                                } else if state.left_tab == 0 {
                                    for asset in &snap.project.media_pool {
                                        let kind = if asset.width == 0
                                            && asset.height == 0
                                            && asset.has_audio
                                        {
                                            TrackKind::Audio
                                        } else {
                                            TrackKind::Video
                                        };
                                        ui.horizontal(|ui| {
                                            let (dot_rect, _) = ui.allocate_exact_size(
                                                Vec2::splat(8.0_f32),
                                                Sense::hover(),
                                            );
                                            ui.painter().circle_filled(
                                                dot_rect.center(),
                                                2.6_f32,
                                                track_kind_color(kind),
                                            );
                                            let name_w = (ui.available_width() - 38.0_f32).max(24.0_f32);
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(name_w, 16.0_f32),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(&asset.name)
                                                                .size(FONT_BODY)
                                                                .color(theme::TEXT_PRIMARY),
                                                        )
                                                        .truncate(),
                                                    )
                                                    .on_hover_text(&asset.name);
                                                },
                                            );
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        egui::RichText::new("Add")
                                                            .size(FONT_META)
                                                            .color(theme::TEXT_PRIMARY),
                                                    )
                                                    .fill(theme::BG_PANEL_RAISED)
                                                    .stroke(Stroke::new(
                                                        1.0_f32,
                                                        theme::BORDER_STRONG,
                                                    )),
                                                )
                                                .on_hover_text("Append asset to the first unlocked matching track")
                                                .clicked()
                                            {
                                                let tid = snap
                                                    .project
                                                    .timeline
                                                    .tracks
                                                    .iter()
                                                    .find(|t| t.kind == kind && !t.locked)
                                                    .map(|t| t.id)
                                                    .or_else(|| {
                                                        let count = snap
                                                            .project
                                                            .timeline
                                                            .tracks
                                                            .iter()
                                                            .filter(|t| t.kind == kind)
                                                            .count()
                                                            + 1;
                                                        let label = if kind == TrackKind::Video {
                                                            format!("Video {count}")
                                                        } else {
                                                            format!("Audio {count}")
                                                        };
                                                        Some(engine.add_track(&label, kind))
                                                    });
                                                if let Some(tid) = tid {
                                                    engine.append_media_asset(asset.id, tid, None);
                                                }
                                            }
                                        });
                                    }
                                } else if state.left_tab == 4 {
                                    draw_keyframes_panel(ui, snap, engine);
                                } else {
                                    let mut draw_fx_card = |ui: &mut egui::Ui,
                                                            label: &str,
                                                            col: Color32,
                                                            tag: &'static str,
                                                            drag_kind: Option<EditDragKind>| {
                                        let w = (ui.available_width() - 4.0_f32).max(110.0_f32);
                                        let h = 24.0_f32;
                                        let sense = if drag_kind.is_some() {
                                            Sense::click_and_drag()
                                        } else {
                                            Sense::click()
                                        };
                                        let (cr, resp) = ui.allocate_exact_size(Vec2::new(w, h), sense);
                                        let is_dragging_this = state
                                            .dragging_item
                                            .as_ref()
                                            .is_some_and(|d| d.label == label && d.tag == tag);
                                        if let Some(kind) = drag_kind {
                                            if resp.drag_started() {
                                                state.dragging_item = Some(EditDragPayload {
                                                    kind,
                                                    label: label.to_owned(),
                                                    tag,
                                                    color: col,
                                                });
                                            }
                                            if resp.hovered() {
                                                ui.ctx().set_cursor_icon(CursorIcon::Grab);
                                            }
                                        }
                                        let cp = ui.painter_at(cr);
                                        cp.rect_filled(cr, CornerRadius::same(3), theme::BG_PANEL_RAISED);
                                        cp.rect_stroke(
                                            cr,
                                            CornerRadius::same(3),
                                            Stroke::new(
                                                if is_dragging_this || resp.hovered() {
                                                    1.3_f32
                                                } else {
                                                    0.8_f32
                                                },
                                                if is_dragging_this {
                                                    col
                                                } else if resp.hovered() {
                                                    theme::ACCENT_RED
                                                } else {
                                                    theme::BORDER
                                                },
                                            ),
                                            StrokeKind::Inside,
                                        );
                                        let thumb = Rect::from_min_size(
                                            cr.min + Vec2::new(2.0_f32, 2.0_f32),
                                            Vec2::new(24.0_f32, h - 4.0_f32),
                                        );
                                        cp.rect_filled(
                                            thumb,
                                            CornerRadius::same(2),
                                            Color32::from_rgb(16, 17, 21),
                                        );
                                        cp.rect_stroke(
                                            thumb,
                                            CornerRadius::same(2),
                                            Stroke::new(0.6_f32, col.gamma_multiply(0.55_f32)),
                                            StrokeKind::Inside,
                                        );
                                        cp.text(
                                            thumb.center(),
                                            Align2::CENTER_CENTER,
                                            tag,
                                            FontId::monospace(7.5_f32),
                                            col,
                                        );
                                        let short: String = label.chars().take(22).collect();
                                        cp.text(
                                            Pos2::new(thumb.right() + 6.0_f32, cr.center().y),
                                            Align2::LEFT_CENTER,
                                            short,
                                            FontId::proportional(9.8_f32),
                                            if resp.hovered() || is_dragging_this {
                                                Color32::WHITE
                                            } else {
                                                theme::TEXT_PRIMARY
                                            },
                                        );
                                        if let Some(kind) = drag_kind {
                                            if resp.clicked() {
                                                let payload = EditDragPayload {
                                                    kind,
                                                    label: label.to_owned(),
                                                    tag,
                                                    color: col,
                                                };
                                                let want_kind = if kind == EditDragKind::AudioFx
                                                    || kind == EditDragKind::AudioTransition
                                                {
                                                    TrackKind::Audio
                                                } else {
                                                    TrackKind::Video
                                                };
                                                let fallback_clip = snap
                                                    .project
                                                    .timeline
                                                    .tracks
                                                    .iter()
                                                    .filter(|t| t.kind == want_kind && !t.locked)
                                                    .flat_map(|t| t.clips.iter())
                                                    .next()
                                                    .map(|c| (c.id, c.track_id, c.start_frame, c.duration_frames));
                                                let target_clip = snap
                                                    .selected_clip_id
                                                    .and_then(|sid| {
                                                        snap.project
                                                            .timeline
                                                            .tracks
                                                            .iter()
                                                            .filter(|t| !t.locked)
                                                            .find_map(|t| {
                                                                t.clips
                                                                    .iter()
                                                                    .find(|c| c.id == sid)
                                                                    .map(|c| (c.id, t.id, c.start_frame, c.duration_frames, t.kind))
                                                            })
                                                    })
                                                    .or_else(|| fallback_clip.map(|(cid, tid, s, d)| (cid, tid, s, d, want_kind)));
                                                if let Some((cid, tid, s, d, tk)) = target_clip {
                                                    apply_edit_drop(
                                                        engine,
                                                        snap,
                                                        &payload,
                                                        EditDropTarget::Clip {
                                                            clip_id: cid,
                                                            track_id: tid,
                                                            track_kind: tk,
                                                            clip_start: s,
                                                            clip_duration: d,
                                                            drop_frame: snap.project.timeline.playhead_frame,
                                                        },
                                                    );
                                                } else if let Some(tid) = snap
                                                    .project
                                                    .timeline
                                                    .tracks
                                                    .iter()
                                                    .find(|t| t.kind == want_kind && !t.locked)
                                                    .map(|t| t.id)
                                                {
                                                    apply_edit_drop(
                                                        engine,
                                                        snap,
                                                        &payload,
                                                        EditDropTarget::Track {
                                                            track_id: tid,
                                                            track_kind: want_kind,
                                                            drop_frame: snap.project.timeline.playhead_frame,
                                                        },
                                                    );
                                                }
                                            }
                                            resp.on_hover_text(format!(
                                                "{label} (click to apply or drag onto timeline)"
                                            ));
                                        } else {
                                            resp.on_hover_text(label);
                                        }
                                    };

                                    match state.left_tab {
                                        1 => {
                                            type EditFxSection<'a> = (
                                                &'a str,
                                                &'static str,
                                                Color32,
                                                EditDragKind,
                                                Vec<&'a str>,
                                            );
                                            let sections: Vec<EditFxSection<'_>> = vec![
                                                (
                                                    "Video Transitions",
                                                    "VT",
                                                    theme::ACCENT_AMBER,
                                                    EditDragKind::VideoTransition,
                                                    vec!["Cross Dissolve", "Smooth Cut", "Dip to Color", "Non-Additive", "Blur Dissolve", "Edge Wipe", "Push Left", "Iris Circle", "Eye Iris", "Diamond Iris"],
                                                ),
                                                (
                                                    "Audio Transitions",
                                                    "AT",
                                                    theme::ACCENT_GREEN,
                                                    EditDragKind::AudioTransition,
                                                    vec!["Cross Fade 0dB", "Cross Fade +3dB", "Cross Fade -3dB"],
                                                ),
                                                (
                                                    "Titles",
                                                    "Aa",
                                                    theme::ACCENT_CYAN,
                                                    EditDragKind::Title,
                                                    vec!["Text", "Text+ Studio", "Lower Third", "Fade On Lower Third", "Flip Over", "Glass Title", "Gradient Outline", "Headline", "Scrolling Credits"],
                                                ),
                                                (
                                                    "Subtitles",
                                                    "CC",
                                                    Color32::WHITE,
                                                    EditDragKind::Subtitle,
                                                    vec!["Black on White", "Black on White Rounded", "Black on Yellow Shear", "Simple White", "Simple Yellow", "White on Blue Shear", "White on Red Rounded", "White with Shadow"],
                                                ),
                                                (
                                                    "FX Blur",
                                                    "FX",
                                                    theme::ACCENT_CYAN,
                                                    EditDragKind::VideoFx,
                                                    vec!["Box Blur", "CineFocus", "Directional Blur", "Gaussian Blur", "Lens Blur", "Mosaic Blur", "Radial Blur", "Zoom Blur"],
                                                ),
                                                (
                                                    "FX Color",
                                                    "CL",
                                                    theme::ACCENT_ORANGE,
                                                    EditDragKind::VideoFx,
                                                    vec!["Color Space Transform", "Chromatic Adaptation", "Color Compressor", "Contrast Pop", "Dehaze", "Despill", "False Color", "Gamut Limiter", "Gamut Mapping"],
                                                ),
                                                (
                                                    "All FX Families",
                                                    "RF",
                                                    theme::ACCENT_ORANGE,
                                                    EditDragKind::VideoFx,
                                                    nle_core::RESOLVE_FX_FAMILIES.to_vec(),
                                                ),
                                            ];
                                            for (title, tag, col, drag_kind, items) in sections {
                                                egui::CollapsingHeader::new(
                                                    egui::RichText::new(title)
                                                        .strong()
                                                        .size(10.0_f32)
                                                        .color(theme::TEXT_SECONDARY),
                                                )
                                                .default_open(title == "Video Transitions" || title == "FX Blur")
                                                .show(ui, |ui| {
                                                    for item in items {
                                                        draw_fx_card(ui, item, col, tag, Some(drag_kind));
                                                        ui.add_space(2.0_f32);
                                                    }
                                                });
                                            }
                                        }
                                        2 => {
                                            egui::CollapsingHeader::new(
                                                egui::RichText::new(format!("Tracks ({})", tl.tracks.len()))
                                                    .strong()
                                                    .size(10.0_f32),
                                            )
                                            .default_open(true)
                                            .show(ui, |ui| {
                                                for trk in &tl.tracks {
                                                    let tag = if trk.kind == TrackKind::Audio { "A" } else { "V" };
                                                    let col = if trk.kind == TrackKind::Audio { theme::ACCENT_GREEN } else { theme::CLIP_VIDEO_BLUE };
                                                    draw_fx_card(ui, &format!("{} ({} clips)", trk.name, trk.clips.len()), col, tag, None);
                                                    ui.add_space(2.0_f32);
                                                }
                                            });
                                            egui::CollapsingHeader::new(
                                                egui::RichText::new(format!("Markers ({})", tl.markers.len()))
                                                    .strong()
                                                    .size(10.0_f32),
                                            )
                                            .default_open(true)
                                            .show(ui, |ui| {
                                                for mk in &tl.markers {
                                                    draw_fx_card(ui, &format!("{} · {}f", mk.label, mk.frame), theme::ACCENT_CYAN, "M", None);
                                                    ui.add_space(2.0_f32);
                                                }
                                                if tl.markers.is_empty() {
                                                    ui.label(egui::RichText::new("No markers yet (press M)").size(9.5_f32).color(theme::TEXT_MUTED));
                                                }
                                            });
                                        }
                                        3 => {
                                            for fx in nle_core::FAIRLIGHT_FX_CATALOG {
                                                draw_fx_card(ui, fx, theme::ACCENT_GREEN, "AF", Some(EditDragKind::AudioFx));
                                                ui.add_space(2.0_f32);
                                            }
                                        }
                                        _ => {
                                            draw_fx_card(ui, "Add Keyframe", theme::ACCENT_AMBER, "KF", None);
                                            draw_fx_card(ui, "Remove Keyframe", theme::ACCENT_RED, "KF", None);
                                        }
                                    }
                                }
                            });
                    });
            },
        );

        // Splitter: Pool | Viewer
        draw_v_splitter(ui, upper_h, |dx| {
            state.pool_ratio =
                (state.pool_ratio + dx / avail.x.max(1.0_f32)).clamp(0.12_f32, 0.36_f32);
        });

        // Center Viewer
        ui.allocate_ui_with_layout(
            Vec2::new(viewer_w, upper_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                let hdr_h = 22.0_f32;
                let tr_h = 28.0_f32;
                let scr_h = (upper_h - hdr_h - tr_h - 6.0_f32).max(100.0_f32);
                ui.allocate_ui_with_layout(
                    Vec2::new(viewer_w, hdr_h),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        egui::Frame::NONE
                            .fill(theme::BG_PANEL_RAISED)
                            .corner_radius(CornerRadius::same(2))
                            .inner_margin(egui::Margin::symmetric(5, 1))
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new("FIT")
                                        .monospace()
                                        .strong()
                                        .size(FONT_META)
                                        .color(theme::TEXT_SECONDARY),
                                )
                                .on_hover_text("Viewer zoom level");
                            });
                        ui.label(
                            egui::RichText::new(format!("{} fps", tl.fps.max(1)))
                                .monospace()
                                .size(FONT_META)
                                .color(theme::TEXT_MUTED),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(&total_tc)
                                    .monospace()
                                    .size(FONT_META)
                                    .color(theme::TEXT_MUTED),
                            )
                            .on_hover_text("Timeline duration timecode");
                            ui.label(
                                egui::RichText::new(&playhead_tc)
                                    .monospace()
                                    .strong()
                                    .size(FONT_TC)
                                    .color(theme::TEXT_PRIMARY),
                            )
                            .on_hover_text("Playhead timecode (SMPTE)");
                        });
                    },
                );
                let (rect, _) = ui.allocate_exact_size(Vec2::new(viewer_w, scr_h), Sense::hover());
                let p = ui.painter_at(rect);
                p.rect_filled(rect, CornerRadius::ZERO, theme::BG_VIEWER);
                let (pw, ph) = engine.preview_dimensions(960, 540);
                let frame_img = engine.preview_frame(pw, ph);
                state.preview.paint_with_source(
                    ui,
                    rect,
                    &frame_img,
                    (snap.revision, tl.playhead_frame, 0, "edit_viewer"),
                );
                p.rect_stroke(
                    rect,
                    CornerRadius::ZERO,
                    Stroke::new(1.0_f32, theme::BORDER),
                    StrokeKind::Inside,
                );
                if let Some(clip) = snap.selected_clip_id.and_then(|id| {
                    tl.tracks
                        .iter()
                        .flat_map(|t| t.clips.iter())
                        .find(|c| c.id == id)
                }) {
                    let font = FontId::proportional(11.0_f32);
                    let label = truncate_to_width(&p, &clip.name, font.clone(), (rect.width() - 28.0_f32).max(20.0_f32));
                    if !label.is_empty() {
                        let galley = p.layout_no_wrap(label, font, Color32::from_rgb(240, 240, 245));
                        let plate = Rect::from_min_size(
                            Pos2::new(rect.left() + 8.0_f32, rect.top() + 8.0_f32),
                            galley.size() + Vec2::new(12.0_f32, 6.0_f32),
                        );
                        p.rect_filled(
                            plate,
                            CornerRadius::same(2),
                            Color32::from_rgba_unmultiplied(0, 0, 0, 130),
                        );
                        p.galley(plate.min + Vec2::new(6.0_f32, 3.0_f32), galley, Color32::WHITE);
                    }
                } else if tl.tracks.iter().all(|t| t.clips.is_empty()) {
                    p.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        "Drop video, image, or audio onto timeline",
                        FontId::proportional(11.0_f32),
                        theme::TEXT_MUTED,
                    );
                }
                ui.allocate_ui_with_layout(
                    Vec2::new(viewer_w, tr_h),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 3.0_f32;
                        if viewer_transport_button(
                            ui,
                            ViewerTransport::JumpStart,
                            "Timeline Start (Home)",
                            false,
                        )
                        .clicked()
                        {
                            engine.apply_action(Action::JumpBoundary { to_end: false });
                        }
                        if viewer_transport_button(
                            ui,
                            ViewerTransport::StepBack,
                            "Step Back 1 Frame (Left)",
                            false,
                        )
                        .clicked()
                        {
                            engine.apply_action(Action::StepFrame { delta: -1 });
                        }
                        if viewer_transport_button(ui, ViewerTransport::Stop, "Stop (K)", false)
                            .clicked()
                        {
                            engine.apply_action(Action::ShuttleStop);
                        }
                        let play_icon = if snap.playing {
                            ViewerTransport::Pause
                        } else {
                            ViewerTransport::Play
                        };
                        if viewer_transport_button(
                            ui,
                            play_icon,
                            if snap.playing {
                                "Pause (Space)"
                            } else {
                                "Play (Space)"
                            },
                            snap.playing,
                        )
                        .clicked()
                        {
                            engine.apply_action(Action::TogglePlayPause);
                        }
                        if viewer_transport_button(
                            ui,
                            ViewerTransport::StepForward,
                            "Step Forward 1 Frame (Right)",
                            false,
                        )
                        .clicked()
                        {
                            engine.apply_action(Action::StepFrame { delta: 1 });
                        }
                        if viewer_transport_button(
                            ui,
                            ViewerTransport::JumpEnd,
                            "Timeline End (End)",
                            false,
                        )
                        .clicked()
                        {
                            engine.apply_action(Action::JumpBoundary { to_end: true });
                        }
                        let looping = engine.is_looping();
                        if viewer_transport_button(
                            ui,
                            ViewerTransport::Loop,
                            if looping {
                                "Loop playback ON"
                            } else {
                                "Loop playback OFF"
                            },
                            looping,
                        )
                        .clicked()
                        {
                            engine.set_loop(!looping);
                        }
                        ui.separator();
                        let in_mark = tl.mark_in;
                        let out_mark = tl.mark_out;
                        let in_tip = format!(
                            "Mark In (I){}",
                            in_mark.map_or_else(String::new, |f| format!(
                                " · currently {}",
                                timeline_tc(tc, drop_frame, f)
                            ))
                        );
                        let out_tip = format!(
                            "Mark Out (O){}",
                            out_mark.map_or_else(String::new, |f| format!(
                                " · currently {}",
                                timeline_tc(tc, drop_frame, f)
                            ))
                        );
                        if viewer_transport_button(
                            ui,
                            ViewerTransport::MarkIn,
                            &in_tip,
                            in_mark.is_some(),
                        )
                        .clicked()
                        {
                            engine.apply_action(Action::MarkIn);
                        }
                        if viewer_transport_button(
                            ui,
                            ViewerTransport::MarkOut,
                            &out_tip,
                            out_mark.is_some(),
                        )
                        .clicked()
                        {
                            engine.apply_action(Action::MarkOut);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let out_txt = out_mark.map_or_else(
                                || "--:--:--:--".to_owned(),
                                |f| timeline_tc(tc, drop_frame, f),
                            );
                            let in_txt = in_mark.map_or_else(
                                || "--:--:--:--".to_owned(),
                                |f| timeline_tc(tc, drop_frame, f),
                            );
                            ui.label(
                                egui::RichText::new(format!("OUT {out_txt}"))
                                    .monospace()
                                    .size(FONT_META)
                                    .color(theme::TEXT_MUTED),
                            );
                            ui.label(
                                egui::RichText::new(format!("IN {in_txt}"))
                                    .monospace()
                                    .size(FONT_META)
                                    .color(theme::TEXT_MUTED),
                            );
                        });
                    },
                );
            },
        );

        // Right Inspector (Video | Audio | FX | Trans | Image | File)
        if state.show_inspector {
            draw_v_splitter(ui, upper_h, |dx| {
                state.insp_ratio =
                    (state.insp_ratio - dx / avail.x.max(1.0_f32)).clamp(0.16_f32, 0.38_f32);
            });
            ui.allocate_ui_with_layout(
                Vec2::new(insp_w, upper_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::Frame::NONE
                        .fill(theme::BG_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(insp_w - 12.0_f32, upper_h - 12.0_f32));
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0_f32;
                                for (i, t) in ["Video", "Audio", "FX", "Trans", "Image", "File"]
                                    .iter()
                                    .enumerate()
                                {
                                    let active = state.inspector_tab == i;
                                    if ui
                                        .selectable_label(
                                            active,
                                            egui::RichText::new(*t)
                                                .strong()
                                                .size(FONT_SECTION)
                                                .color(if active {
                                                    Color32::WHITE
                                                } else {
                                                    theme::TEXT_SECONDARY
                                                }),
                                        )
                                        .on_hover_text(format!("{t} Inspector tab"))
                                        .clicked()
                                    {
                                        state.inspector_tab = i;
                                    }
                                }
                            });
                            ui.separator();
                            if state.show_metadata {
                                egui::Frame::NONE
                                    .fill(theme::BG_PANEL_RAISED)
                                    .stroke(Stroke::new(1.0_f32, theme::ACCENT_CYAN))
                                    .corner_radius(CornerRadius::same(4))
                                    .inner_margin(egui::Margin::same(6))
                                    .show(ui, |ui| {
                                        ui.label(
                                            egui::RichText::new("Metadata")
                                                .strong()
                                                .size(FONT_SECTION)
                                                .color(theme::ACCENT_CYAN),
                                        );
                                        if let Some(clip) = snap.selected_clip_id.and_then(|id| {
                                            tl.tracks
                                                .iter()
                                                .flat_map(|t| t.clips.iter())
                                                .find(|c| c.id == id)
                                        }) {
                                            ui.label(
                                                egui::RichText::new(format!("Clip: {}", clip.name))
                                                    .size(FONT_META)
                                                    .color(theme::TEXT_PRIMARY),
                                            );
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "In: {} · Dur: {}f · {} fps",
                                                    tc.format_timeline_frames(
                                                        clip.start_frame,
                                                        nle_core::DEFAULT_TIMELINE_START_HOUR
                                                    ),
                                                    clip.duration_frames,
                                                    tl.fps
                                                ))
                                                .monospace()
                                                .size(FONT_META)
                                                .color(theme::TEXT_SECONDARY),
                                            );
                                            if let Some(asset) = snap
                                                .project
                                                .media_pool
                                                .iter()
                                                .find(|a| Some(a.id) == clip.asset_id)
                                            {
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "{}×{} · {}",
                                                        asset.width,
                                                        asset.height,
                                                        asset
                                                            .path
                                                            .as_ref()
                                                            .map(|p| p.display().to_string())
                                                            .unwrap_or_else(|| "virtual".to_owned())
                                                    ))
                                                    .monospace()
                                                    .size(FONT_META)
                                                    .color(theme::TEXT_MUTED),
                                                );
                                            }
                                        } else {
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "Project: {} · {} fps · {} clips",
                                                    snap.project.name,
                                                    tl.fps,
                                                    tl.tracks
                                                        .iter()
                                                        .map(|t| t.clips.len())
                                                        .sum::<usize>()
                                                ))
                                                .monospace()
                                                .size(FONT_META)
                                                .color(theme::TEXT_SECONDARY),
                                            );
                                        }
                                    });
                                ui.add_space(4.0_f32);
                            }
                            let selected_clip = snap
                                .selected_clip_id
                                .and_then(|id| {
                                    tl.tracks
                                        .iter()
                                        .flat_map(|t| t.clips.iter())
                                        .find(|c| c.id == id)
                                })
                                .cloned();
                            let has_clip = selected_clip.is_some();
                            let clip = selected_clip.unwrap_or_else(|| Clip {
                                id: 0,
                                asset_id: None,
                                linked_clip_id: None,
                                title_text: None,
                                name: "No clip selected (Defaults)".to_owned(),
                                track_id: 0,
                                start_frame: 0,
                                duration_frames: 0,
                                source_in_frame: 0,
                                color_hex: "#4A6FA5".to_owned(),
                                grade: nle_core::ColorGrade::default(),
                                transform: nle_core::ClipTransform::default(),
                                keyframes: Vec::new(),
                                selected_lut: None,
                                transition_spec: None,
                                node_graph: None,
                            });
                            if has_clip {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&clip.name)
                                            .strong()
                                            .size(FONT_PANEL_TITLE)
                                            .color(theme::TEXT_PRIMARY),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&clip.name);
                                let start_tc = timeline_tc(tc, drop_frame, clip.start_frame);
                                let dur_tc = tc.format_frames(clip.duration_frames.max(0));
                                let src_in_tc = tc.format_frames(clip.source_in_frame.max(0));
                                let timing_tip = format!(
                                    "Start {start_tc} ({}f) · Duration {dur_tc} ({}f) · Source In {src_in_tc} ({}f)",
                                    clip.start_frame, clip.duration_frames, clip.source_in_frame
                                );
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!("Start {start_tc}  ·  Dur {dur_tc}"))
                                            .monospace()
                                            .size(FONT_META)
                                            .color(theme::TEXT_SECONDARY),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&timing_tip);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "Source In {src_in_tc}  ·  {} f",
                                            clip.duration_frames
                                        ))
                                        .monospace()
                                        .size(FONT_META)
                                        .color(theme::TEXT_MUTED),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&timing_tip);
                                ui.add_space(2.0_f32);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 3.0_f32;
                                    if compact_button(ui, "L -1f", "Trim left edge back 1 frame").clicked() {
                                        engine.trim_clip(clip.id, "left", -1);
                                    }
                                    if compact_button(ui, "L +1f", "Trim left edge forward 1 frame").clicked() {
                                        engine.trim_clip(clip.id, "left", 1);
                                    }
                                    if compact_button(ui, "R -1f", "Trim right edge back 1 frame").clicked() {
                                        engine.trim_clip(clip.id, "right", -1);
                                    }
                                    if compact_button(ui, "R +1f", "Trim right edge forward 1 frame").clicked() {
                                        engine.trim_clip(clip.id, "right", 1);
                                    }
                                });
                            } else {
                                ui.label(
                                    egui::RichText::new("Defaults · select a clip to apply")
                                        .size(FONT_META)
                                        .color(theme::TEXT_MUTED),
                                );
                            }
                            ui.separator();
                            egui::ScrollArea::vertical()
                                .id_salt("edit_insp_tab_scroll")
                                .show(ui, |ui| {
                                    draw_inspector_tab_body(
                                        ui,
                                        state,
                                        engine,
                                        snap,
                                        &clip,
                                        has_clip,
                                        tl.playhead_frame,
                                        tl.fps,
                                        tc,
                                        drop_frame,
                                    );
                                });
                        });
                },
            );
        }
    });

    // Horizontal splitter: Upper | Toolbar + Timeline
    draw_h_splitter(ui, avail.x, |dy| {
        state.upper_ratio =
            (state.upper_ratio + dy / avail.y.max(1.0_f32)).clamp(0.28_f32, 0.68_f32);
    });

    // ── EDIT TOOLBAR ROW (vector icons matching dark-studio Cut bar) ────────
    egui::Frame::NONE
        .fill(theme::BG_BAR)
        .stroke(Stroke::new(1.0_f32, theme::BORDER))
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.set_min_size(Vec2::new(avail.x - 16.0_f32, tool_strip_h - 6.0_f32));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0_f32;
                if edit_icon_button(
                    ui,
                    EditToolIcon::Select,
                    snap.active_tool == Tool::Select,
                    "Selection Mode (A)",
                )
                .clicked()
                {
                    engine.apply_action(Action::SelectTool { tool: Tool::Select });
                }
                if edit_icon_button(
                    ui,
                    EditToolIcon::Blade,
                    snap.active_tool == Tool::Blade,
                    "Blade / Razor Edit Mode (B)",
                )
                .clicked()
                {
                    engine.apply_action(Action::SelectTool { tool: Tool::Blade });
                }
                ui.separator();
                if edit_icon_button(
                    ui,
                    EditToolIcon::Split,
                    false,
                    "Split clips at playhead (Ctrl+B)",
                )
                .clicked()
                {
                    engine.apply_action(Action::SplitAtPlayhead);
                }
                if edit_icon_button(
                    ui,
                    EditToolIcon::Lift,
                    false,
                    "Lift delete selected clip (Delete)",
                )
                .clicked()
                {
                    engine.apply_action(Action::DeleteClip { ripple: false });
                }
                if edit_icon_button(
                    ui,
                    EditToolIcon::Ripple,
                    false,
                    "Ripple delete selected clip (Backspace)",
                )
                .clicked()
                {
                    engine.apply_action(Action::DeleteClip { ripple: true });
                }
                ui.separator();
                let snapping = engine.is_snapping();
                if edit_icon_button(
                    ui,
                    EditToolIcon::Snap,
                    snapping,
                    "Snapping — snap to edit points, markers, and playhead (N)",
                )
                .clicked()
                {
                    engine.set_snapping(!snapping);
                }
                let linked = engine.is_linked_selection();
                if edit_icon_button(
                    ui,
                    EditToolIcon::Link,
                    linked,
                    "Linked Selection — keep paired video and audio clips linked",
                )
                .clicked()
                {
                    engine.set_linked_selection(!linked);
                }
                ui.separator();
                if edit_icon_button(
                    ui,
                    EditToolIcon::Marker,
                    false,
                    "Add marker at playhead (M)",
                )
                .clicked()
                {
                    engine.apply_action(Action::AddMarker);
                }
                if edit_icon_button(ui, EditToolIcon::MarkIn, false, "Mark In point (I)").clicked()
                {
                    engine.apply_action(Action::MarkIn);
                }
                if edit_icon_button(ui, EditToolIcon::MarkOut, false, "Mark Out point (O)")
                    .clicked()
                {
                    engine.apply_action(Action::MarkOut);
                }
                if edit_icon_button(
                    ui,
                    EditToolIcon::ClearMarks,
                    false,
                    "Clear In/Out marks (Alt+X)",
                )
                .clicked()
                {
                    engine.apply_action(Action::ClearMarks);
                }
                ui.separator();
                if edit_icon_button(ui, EditToolIcon::AddVideo, false, "Add Video track").clicked()
                {
                    let count = tl
                        .tracks
                        .iter()
                        .filter(|t| t.kind == TrackKind::Video)
                        .count()
                        + 1;
                    let _ = engine.add_track(&format!("Video {count}"), TrackKind::Video);
                }
                if edit_icon_button(ui, EditToolIcon::AddAudio, false, "Add Audio track").clicked()
                {
                    let count = tl
                        .tracks
                        .iter()
                        .filter(|t| t.kind == TrackKind::Audio)
                        .count()
                        + 1;
                    let _ = engine.add_track(&format!("Audio {count}"), TrackKind::Audio);
                }
                ui.separator();
                let active_tl_idx = engine.active_timeline_index();
                let tl_names = engine.timeline_names();
                let mut switch_tl_to: Option<usize> = None;
                let mut create_new_tl = false;
                egui::ComboBox::from_id_salt("edit_timeline_switcher")
                    .selected_text(
                        egui::RichText::new(&tl.name)
                            .size(FONT_BODY)
                            .color(theme::TEXT_PRIMARY),
                    )
                    .width(120.0_f32)
                    .show_ui(ui, |ui| {
                        for (idx, name) in tl_names.iter().enumerate() {
                            if ui.selectable_label(idx == active_tl_idx, name).clicked()
                                && idx != active_tl_idx
                            {
                                switch_tl_to = Some(idx);
                            }
                        }
                        ui.separator();
                        if ui.selectable_label(false, "+ New Timeline").clicked() {
                            create_new_tl = true;
                        }
                    });
                if let Some(idx) = switch_tl_to {
                    let _ = engine.switch_timeline(idx);
                } else if create_new_tl {
                    let _ = engine.create_timeline(None);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    ui.label(
                        egui::RichText::new(&playhead_tc)
                            .monospace()
                            .strong()
                            .size(FONT_BODY)
                            .color(theme::TEXT_PRIMARY),
                    )
                    .on_hover_text("Playhead timecode (SMPTE)");
                    ui.separator();
                    // DIM monitor level bar (matching Edit middle bar right side)
                    let eff_vol = if state.dim_audio {
                        state.monitor_volume * 0.25_f32
                    } else {
                        state.monitor_volume
                    };
                    let (bar_r, _) =
                        ui.allocate_exact_size(Vec2::new(56.0_f32, 6.0_f32), Sense::hover());
                    let bp = ui.painter_at(bar_r);
                    bp.rect_filled(bar_r, CornerRadius::same(2), theme::BG_PANEL);
                    bp.rect_filled(
                        Rect::from_min_size(
                            bar_r.min,
                            Vec2::new(
                                bar_r.width() * eff_vol.clamp(0.0_f32, 1.0_f32),
                                bar_r.height(),
                            ),
                        ),
                        CornerRadius::same(2),
                        if state.dim_audio {
                            theme::ACCENT_AMBER
                        } else {
                            theme::ACCENT_GREEN
                        },
                    );
                    let dim_btn = ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new("DIM")
                                    .monospace()
                                    .strong()
                                    .size(8.5_f32)
                                    .color(if state.dim_audio {
                                        Color32::WHITE
                                    } else {
                                        theme::TEXT_SECONDARY
                                    }),
                            )
                            .fill(if state.dim_audio {
                                theme::ACCENT_AMBER
                            } else {
                                theme::BG_PANEL_RAISED
                            })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if state.dim_audio {
                                    theme::ACCENT_AMBER
                                } else {
                                    theme::BORDER_STRONG
                                },
                            ))
                            .corner_radius(CornerRadius::same(2)),
                        )
                        .on_hover_text("Dim audio monitoring output (-12 dB)");
                    if dim_btn.clicked() {
                        state.dim_audio = !state.dim_audio;
                        engine.set_dim_audio(state.dim_audio);
                    }
                    if ui
                        .add(
                            egui::Slider::new(&mut state.monitor_volume, 0.0_f32..=1.0_f32)
                                .show_value(false),
                        )
                        .on_hover_text(format!(
                            "Monitor volume: {:.0}%",
                            state.monitor_volume * 100.0_f32
                        ))
                        .changed()
                    {
                        engine.set_monitor_volume(state.monitor_volume);
                    }
                    ui.separator();
                    ui.add(
                        egui::Slider::new(&mut state.timeline_zoom, 1.0_f32..=8.0_f32)
                            .show_value(false),
                    )
                    .on_hover_text(format!("Timeline zoom: {:.1}×", state.timeline_zoom));
                    let (z_rect, _) = ui.allocate_exact_size(Vec2::splat(13.0_f32), Sense::hover());
                    let zp = ui.painter_at(z_rect);
                    let zc = Pos2::new(z_rect.center().x - 1.5_f32, z_rect.center().y - 1.5_f32);
                    zp.circle_stroke(zc, 3.8_f32, Stroke::new(1.1_f32, theme::TEXT_SECONDARY));
                    zp.line_segment(
                        [
                            Pos2::new(zc.x + 2.6_f32, zc.y + 2.6_f32),
                            Pos2::new(z_rect.right() - 1.5_f32, z_rect.bottom() - 1.5_f32),
                        ],
                        Stroke::new(1.2_f32, theme::TEXT_SECONDARY),
                    );
                });
            });
        });

    ui.add_space(3.0_f32);

    // ── BOTTOM ROW: Clean Multi-Track Timeline (+ optional Mixer) ──────────
    let mixer_w = if state.show_mixer { 168.0_f32 } else { 0.0_f32 };
    let tl_w =
        (avail.x - mixer_w - if state.show_mixer { 6.0_f32 } else { 0.0_f32 }).max(240.0_f32);

    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(tl_w, lower_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(tl_w, lower_h), Sense::hover());
                let p = ui.painter_at(rect);
                p.rect_filled(rect, CornerRadius::ZERO, theme::BG_LANE);
                p.rect_stroke(
                    rect,
                    CornerRadius::ZERO,
                    Stroke::new(1.0_f32, theme::BORDER),
                    StrokeKind::Inside,
                );

                let hdr_w = 140.0_f32;
                let ruler_h = 30.0_f32;
                let corner_rect = Rect::from_min_size(rect.min, Vec2::new(hdr_w, ruler_h));
                let header_col = Rect::from_min_size(
                    Pos2::new(rect.left(), rect.top()),
                    Vec2::new(hdr_w, rect.height()),
                );
                p.rect_filled(header_col, CornerRadius::ZERO, theme::BG_PANEL);
                p.rect_filled(corner_rect, CornerRadius::ZERO, theme::BG_HEADER);
                // Playhead timecode readout in the header corner.
                p.text(
                    Pos2::new(rect.left() + 10.0_f32, corner_rect.center().y),
                    Align2::LEFT_CENTER,
                    &playhead_tc,
                    FontId::monospace(FONT_TC),
                    theme::TEXT_PRIMARY,
                );
                p.circle_filled(
                    Pos2::new(rect.left() + hdr_w - 12.0_f32, corner_rect.center().y),
                    3.0_f32,
                    theme::ACCENT_RED,
                );
                p.line_segment(
                    [
                        Pos2::new(rect.left() + hdr_w, rect.top()),
                        Pos2::new(rect.left() + hdr_w, rect.bottom()),
                    ],
                    Stroke::new(1.0_f32, theme::BORDER_STRONG),
                );

                let base_frames = tl.total_duration_frames().max(24) as f32;
                let lane_left = rect.left() + hdr_w;
                let lane_w = (rect.width() - hdr_w).max(100.0_f32);
                let hover_in_tl = ui
                    .input(|i| i.pointer.hover_pos())
                    .is_some_and(|pos| rect.contains(pos));
                if hover_in_tl {
                    let (zoom_d, pan_x) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta.x));
                    if (zoom_d - 1.0_f32).abs() > 1e-3_f32 {
                        state.timeline_zoom =
                            (state.timeline_zoom * zoom_d).clamp(1.0_f32, 16.0_f32);
                    }
                    if pan_x.abs() > 0.01_f32 {
                        let vis_frames =
                            (base_frames / state.timeline_zoom.max(1.0_f32)).max(12.0_f32);
                        let delta_frames = -(pan_x / lane_w) * vis_frames;
                        state.timeline_scroll_frames += delta_frames;
                    }
                }
                let total_frames = (base_frames / state.timeline_zoom.max(1.0_f32)).max(12.0_f32);
                let max_scroll = (base_frames - total_frames).max(0.0_f32);
                state.timeline_scroll_frames =
                    state.timeline_scroll_frames.clamp(0.0_f32, max_scroll);
                let scroll_frames = state.timeline_scroll_frames;
                let ruler_rect = Rect::from_min_size(
                    Pos2::new(lane_left, rect.top()),
                    Vec2::new(lane_w, ruler_h),
                );
                p.rect_filled(ruler_rect, CornerRadius::ZERO, theme::BG_HEADER);
                p.line_segment(
                    [
                        Pos2::new(rect.left(), rect.top() + ruler_h),
                        Pos2::new(rect.right(), rect.top() + ruler_h),
                    ],
                    Stroke::new(1.0_f32, theme::BORDER_STRONG),
                );
                let ruler_resp = ui.interact(
                    ruler_rect,
                    ui.id().with("edit_tl_ruler"),
                    Sense::click_and_drag(),
                );
                let mut scrub_frame: Option<i64> = None;
                if (ruler_resp.clicked() || ruler_resp.dragged())
                    && let Some(pos) = ruler_resp.interact_pointer_pos()
                {
                    let ratio = ((pos.x - lane_left) / lane_w).clamp(0.0_f32, 1.0_f32);
                    scrub_frame = Some((scroll_frames + ratio * total_frames).round() as i64);
                }

                // Ruler timecode ticks in SMPTE timeline-start timecode.
                let fps = i64::from(tl.fps.max(1));
                let step_secs = (total_frames / fps as f32 / 8.0_f32).ceil().max(1.0_f32) as i64;
                let major_step = step_secs * fps;
                let vis_end = scroll_frames + total_frames;
                let mut tf = (scroll_frames.max(0.0_f32) as i64 / major_step) * major_step;
                while (tf as f32) <= vis_end {
                    let tx = lane_left + ((tf as f32 - scroll_frames) / total_frames) * lane_w;
                    if tx > lane_left + lane_w - 2.0_f32 {
                        break;
                    }
                    if tx >= lane_left {
                        p.line_segment(
                            [
                                Pos2::new(tx, ruler_rect.bottom() - 9.0_f32),
                                Pos2::new(tx, ruler_rect.bottom()),
                            ],
                            Stroke::new(1.0_f32, theme::TEXT_MUTED),
                        );
                        if tx + 62.0_f32 <= lane_left + lane_w {
                            p.text(
                                Pos2::new(tx + 3.0_f32, ruler_rect.top() + 6.0_f32),
                                Align2::LEFT_TOP,
                                timeline_tc(tc, drop_frame, tf),
                                FontId::monospace(8.5_f32),
                                theme::TEXT_MUTED,
                            );
                        }
                    }
                    let mid = tf + (major_step / 2).max(1);
                    if (mid as f32) <= vis_end {
                        let mx = lane_left + ((mid as f32 - scroll_frames) / total_frames) * lane_w;
                        if mx >= lane_left && mx <= lane_left + lane_w {
                            p.line_segment(
                                [
                                    Pos2::new(mx, ruler_rect.bottom() - 5.0_f32),
                                    Pos2::new(mx, ruler_rect.bottom()),
                                ],
                                Stroke::new(0.8_f32, theme::BORDER_STRONG),
                            );
                        }
                    }
                    tf += major_step;
                }
                // Marker dots along the ruler.
                for marker in &tl.markers {
                    if (marker.frame as f32) < scroll_frames || marker.frame as f32 > vis_end {
                        continue;
                    }
                    let mx =
                        lane_left + ((marker.frame as f32 - scroll_frames) / total_frames) * lane_w;
                    let mcol = theme::parse_hex_color(&marker.color_hex, theme::ACCENT_AMBER);
                    p.circle_filled(Pos2::new(mx, ruler_rect.top() + 6.0_f32), 3.2_f32, mcol);
                }

                let row_top = rect.top() + ruler_h + 1.0_f32;
                let row_h =
                    ((lower_h - ruler_h - 2.0_f32) / tl.tracks.len().max(1) as f32).max(42.0_f32);
                let mut clicked_clip: Option<u64> = None;
                let mut blade_frame: Option<(i64, u64)> = None;
                let mut toggle_mute: Option<u64> = None;
                let mut toggle_lock: Option<u64> = None;
                let mut toggle_solo: Option<u64> = None;
                let mut move_op: Option<(u64, i64)> = None;
                let mut move_track_op: Option<(u64, u64, i64)> = None;
                let mut move_new_track_op: Option<(u64, i64, bool)> = None;
                let mut clip_drag_highlight: Option<(usize, TrackKind, f32, f32)> = None;
                let mut new_thumbs_this_frame = 0_usize;
                let mut video_idx = 0_usize;
                let mut audio_idx = 0_usize;
                let active_drag = state.dragging_item.clone();
                let is_busy_drag = scrub_frame.is_some()
                    || active_drag.is_some()
                    || ruler_resp.dragged()
                    || ui.input(|i| i.pointer.is_decidedly_dragging());
                let max_new_thumbs_this_frame: usize = if is_busy_drag { 0 } else { 2 };
                let drag_ptr = if active_drag.is_some() {
                    ui.input(|i| i.pointer.hover_pos().or_else(|| i.pointer.interact_pos()))
                } else {
                    None
                };
                let mut drop_target: Option<EditDropTarget> = None;

                for (ti, track) in tl.tracks.iter().enumerate() {
                    let kind_num = match track.kind {
                        TrackKind::Video => {
                            video_idx += 1;
                            video_idx
                        }
                        TrackKind::Audio => {
                            audio_idx += 1;
                            audio_idx
                        }
                    };
                    let ry = row_top + (ti as f32) * row_h;
                    let stripe = track_kind_color(track.kind);
                    p.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(rect.left(), ry),
                            Vec2::new(3.0_f32, row_h - 2.0_f32),
                        ),
                        CornerRadius::ZERO,
                        stripe,
                    );
                    let badge = if track.kind == TrackKind::Video {
                        format!("V{kind_num}")
                    } else {
                        format!("A{kind_num}")
                    };
                    // Kind pill badge.
                    let pill = Rect::from_min_size(
                        Pos2::new(rect.left() + 9.0_f32, ry + 6.0_f32),
                        Vec2::new(24.0_f32, 15.0_f32),
                    );
                    p.rect_filled(
                        pill,
                        CornerRadius::same(2),
                        Color32::from_rgba_unmultiplied(stripe.r(), stripe.g(), stripe.b(), 52),
                    );
                    p.rect_stroke(
                        pill,
                        CornerRadius::same(2),
                        Stroke::new(1.0_f32, stripe),
                        StrokeKind::Inside,
                    );
                    p.text(
                        pill.center(),
                        Align2::CENTER_CENTER,
                        badge,
                        FontId::monospace(9.0_f32),
                        Color32::WHITE,
                    );
                    let name_font = FontId::proportional(FONT_BODY);
                    let name =
                        truncate_to_width(&p, &track.name, name_font.clone(), hdr_w - 44.0_f32);
                    p.text(
                        Pos2::new(rect.left() + 39.0_f32, pill.center().y),
                        Align2::LEFT_CENTER,
                        name,
                        name_font,
                        if track.muted {
                            theme::TEXT_MUTED
                        } else {
                            theme::TEXT_PRIMARY
                        },
                    );

                    // Round interactive control dots: Lock, Mute, and (audio only) Solo.
                    let dots_y = ry + row_h - 14.0_f32;
                    let solo_slot = track.kind == TrackKind::Audio;
                    let lock_center = Pos2::new(
                        rect.left() + hdr_w - if solo_slot { 70.0_f32 } else { 46.0_f32 },
                        dots_y,
                    );
                    let mute_center = Pos2::new(
                        rect.left() + hdr_w - if solo_slot { 46.0_f32 } else { 22.0_f32 },
                        dots_y,
                    );
                    let lock_hit = Rect::from_center_size(lock_center, Vec2::splat(18.0_f32));
                    let mute_hit = Rect::from_center_size(mute_center, Vec2::splat(18.0_f32));
                    if round_dot_control(
                        ui,
                        ui.id().with(("edit_track_lock", track.id)),
                        lock_hit,
                        track.locked,
                        theme::ACCENT_AMBER,
                        4.2_f32,
                        if track.locked {
                            "Track locked — click to unlock"
                        } else {
                            "Lock track (blocks edits)"
                        },
                    )
                    .clicked()
                    {
                        toggle_lock = Some(track.id);
                    }
                    if round_dot_control(
                        ui,
                        ui.id().with(("edit_track_mute", track.id)),
                        mute_hit,
                        track.muted,
                        theme::ACCENT_RED,
                        4.2_f32,
                        if track.muted {
                            "Track muted — click to unmute"
                        } else {
                            "Mute track"
                        },
                    )
                    .clicked()
                    {
                        toggle_mute = Some(track.id);
                    }
                    if solo_slot {
                        let solo_center = Pos2::new(rect.left() + hdr_w - 22.0_f32, dots_y);
                        let solo_hit = Rect::from_center_size(solo_center, Vec2::splat(18.0_f32));
                        if round_dot_control(
                            ui,
                            ui.id().with(("edit_track_solo", track.id)),
                            solo_hit,
                            track.solo,
                            theme::ACCENT_CYAN,
                            4.2_f32,
                            if track.solo {
                                "Track soloed — click to unsolo"
                            } else {
                                "Solo audio track (only soloed tracks monitor/export)"
                            },
                        )
                        .clicked()
                        {
                            toggle_solo = Some(track.id);
                        }
                    }
                    let clips_txt = format!(
                        "{} clip{}",
                        track.clips.len(),
                        if track.clips.len() == 1 { "" } else { "s" }
                    );
                    let clips_txt = if track.locked {
                        format!("{clips_txt} · Locked")
                    } else if track.muted {
                        format!("{clips_txt} · Muted")
                    } else if track.solo {
                        format!("{clips_txt} · Solo")
                    } else {
                        clips_txt
                    };
                    let meta_font = FontId::proportional(8.5_f32);
                    let meta_w = hdr_w - 16.0_f32 - if solo_slot { 84.0_f32 } else { 60.0_f32 };
                    let clips_txt =
                        truncate_to_width(&p, &clips_txt, meta_font.clone(), meta_w.max(20.0_f32));
                    p.text(
                        Pos2::new(rect.left() + 10.0_f32, dots_y),
                        Align2::LEFT_CENTER,
                        clips_txt,
                        meta_font,
                        theme::TEXT_MUTED,
                    );
                    p.line_segment(
                        [
                            Pos2::new(rect.left(), ry + row_h),
                            Pos2::new(rect.right(), ry + row_h),
                        ],
                        Stroke::new(1.0_f32, theme::BORDER),
                    );
                    let mut clip_hit_on_track = false;

                    for clip in &track.clips {
                        let x0 = lane_left
                            + ((clip.start_frame as f32 - scroll_frames) / total_frames) * lane_w;
                        let cw =
                            ((clip.duration_frames as f32 / total_frames) * lane_w).max(10.0_f32);
                        let crect = Rect::from_min_size(
                            Pos2::new(x0, ry + 3.0_f32),
                            Vec2::new(cw, row_h - 6.0_f32),
                        );
                        let col =
                            theme::parse_hex_color(&clip.color_hex, Color32::from_rgb(66, 68, 76));
                        // Subtle drop shadow + clip body + top bevel highlight for studio depth.
                        p.rect_filled(
                            crect.translate(Vec2::new(0.0_f32, 1.5_f32)),
                            CornerRadius::same(2),
                            Color32::from_rgba_unmultiplied(0, 0, 0, 95),
                        );
                        p.rect_filled(crect, CornerRadius::same(2), col);
                        p.line_segment(
                            [
                                Pos2::new(crect.left() + 1.0_f32, crect.top() + 0.5_f32),
                                Pos2::new(crect.right() - 1.0_f32, crect.top() + 0.5_f32),
                            ],
                            Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(255, 255, 255, 55),
                            ),
                        );

                        let bar_h = 15.0_f32;
                        let bar_rect = Rect::from_min_size(
                            Pos2::new(crect.left(), crect.bottom() - bar_h),
                            Vec2::new(cw, bar_h),
                        );
                        let art_top = crect.top() + 2.0_f32;
                        let art_bot = (bar_rect.top() - 1.0_f32).max(art_top + 4.0_f32);
                        let art_h = art_bot - art_top;

                        let clip_visible =
                            crect.right() >= lane_left && crect.left() <= lane_left + lane_w;
                        // Paint real video filmstrip thumbnails above the clip title bar.
                        if clip_visible
                            && track.kind == TrackKind::Video
                            && let Some(asset_id) = clip.asset_id
                            && art_h >= 10.0_f32
                        {
                            let (src_w, src_h) = snap
                                .project
                                .media_pool
                                .iter()
                                .find(|a| a.id == asset_id)
                                .map(|a| (a.width, a.height))
                                .unwrap_or((16, 9));
                            let aspect = if src_w > 0 && src_h > 0 {
                                (src_w as f32 / src_h as f32).clamp(0.4_f32, 3.0_f32)
                            } else {
                                16.0_f32 / 9.0_f32
                            };
                            let thumb_h = art_h;
                            let thumb_w = (thumb_h * aspect).max(18.0_f32);
                            let req_h =
                                (thumb_h * 2.0_f32).round().clamp(24.0_f32, 96.0_f32) as u32;
                            let req_w = ((req_h as f32 * aspect).round() as u32).clamp(24, 160);
                            let tiles = ((crect.width() / thumb_w).ceil() as usize).clamp(1, 12);
                            let clip_painter = p.with_clip_rect(crect);
                            for tile in 0..tiles {
                                let tx = crect.left() + (tile as f32) * thumb_w;
                                if tx >= crect.right() {
                                    break;
                                }
                                let tw = (crect.right() - tx).min(thumb_w);
                                let trect = Rect::from_min_size(
                                    Pos2::new(tx, art_top),
                                    Vec2::new(tw, thumb_h),
                                );
                                let rel = if tiles <= 1 {
                                    0
                                } else {
                                    (clip.duration_frames.max(1) * tile as i64) / tiles as i64
                                };
                                let src_frame = clip.source_in_frame.saturating_add(rel);
                                let cache_key = (asset_id, src_frame);
                                if !state.thumb_cache.contains_key(&cache_key)
                                    && state.thumb_cache.len() < 64
                                    && new_thumbs_this_frame < max_new_thumbs_this_frame
                                {
                                    if let Some(img) =
                                        engine.clip_thumbnail(asset_id, src_frame, req_w, req_h)
                                    {
                                        let expected = (img.width as usize)
                                            .saturating_mul(img.height as usize)
                                            .saturating_mul(4);
                                        if img.data.len() >= expected {
                                            let ci = ColorImage::from_rgba_unmultiplied(
                                                [img.width as usize, img.height as usize],
                                                &img.data[..expected],
                                            );
                                            let tex = ui.ctx().load_texture(
                                                format!("clip_thumb_{asset_id}_{src_frame}"),
                                                ci,
                                                TextureOptions::LINEAR,
                                            );
                                            state.thumb_cache.insert(cache_key, tex);
                                        }
                                    }
                                    new_thumbs_this_frame += 1;
                                }
                                if let Some(tex) = state.thumb_cache.get(&cache_key) {
                                    let u_max = (tw / thumb_w).clamp(0.0_f32, 1.0_f32);
                                    clip_painter.image(
                                        tex.id(),
                                        trect,
                                        Rect::from_min_max(
                                            Pos2::new(0.0_f32, 0.0_f32),
                                            Pos2::new(u_max, 1.0_f32),
                                        ),
                                        Color32::WHITE,
                                    );
                                }
                            }
                        } else if clip_visible && track.kind == TrackKind::Audio && art_h >= 6.0_f32
                        {
                            // Per-clip decoded PCM waveform peaks (cached in EditPageState by (asset_id, desired_bars)).
                            let desired_bars = ((crect.width() / 2.5_f32) as usize).clamp(8, 256);
                            let per_clip: Option<&[f32]> = if let Some(aid) = clip.asset_id {
                                let cache_key = (aid, desired_bars);
                                if !state.waveform_cache.contains_key(&cache_key) && !is_busy_drag {
                                    if state.waveform_cache.len() >= 256 {
                                        state.waveform_cache.clear();
                                    }
                                    let computed =
                                        engine.waveform_peaks_for_asset(aid, desired_bars);
                                    if !computed.is_empty() {
                                        state.waveform_cache.insert(cache_key, computed);
                                    }
                                }
                                state.waveform_cache.get(&cache_key).map(Vec::as_slice)
                            } else {
                                None
                            };
                            let peaks: &[f32] = per_clip.unwrap_or(&snap.waveform_samples);
                            if !peaks.is_empty() {
                                let mid = (art_top + art_bot) * 0.5_f32;
                                let half_max = (art_h * 0.46_f32).max(1.5_f32);
                                let bars =
                                    ((crect.width() / 2.5_f32) as usize).clamp(1, peaks.len());
                                let step = crect.width() / bars as f32;
                                let clip_painter = p.with_clip_rect(crect);
                                for i in 0..bars {
                                    let sample_idx = i * peaks.len() / bars.max(1);
                                    let peak = peaks[sample_idx].clamp(0.0_f32, 1.0_f32);
                                    let h = (peak * half_max).max(0.5_f32);
                                    let bx = crect.left() + (i as f32) * step + step * 0.5_f32;
                                    clip_painter.line_segment(
                                        [Pos2::new(bx, mid - h), Pos2::new(bx, mid + h)],
                                        Stroke::new(1.5_f32, Color32::from_rgb(168, 232, 198)),
                                    );
                                }
                            }
                        }

                        // Bottom title bar: fixed-slot vector badges, truncated name, right-aligned duration.
                        p.rect_filled(
                            bar_rect,
                            CornerRadius::same(2),
                            Color32::from_rgba_unmultiplied(0, 0, 0, 185),
                        );
                        let mut slot_x = bar_rect.left() + 4.0_f32;
                        let badge_cy = bar_rect.center().y;
                        if clip.linked_clip_id.is_some() && cw >= 34.0_f32 {
                            icons::draw_badge_link(
                                &p,
                                Pos2::new(slot_x + 6.0_f32, badge_cy),
                                9.0_f32,
                                Color32::from_rgb(220, 224, 232),
                            );
                            slot_x += 12.0_f32;
                        }
                        if !clip.keyframes.is_empty() && cw >= 46.0_f32 {
                            icons::draw_badge_fx(
                                &p,
                                Pos2::new(slot_x + 6.0_f32, badge_cy),
                                8.5_f32,
                                theme::ACCENT_CYAN,
                            );
                            slot_x += 12.0_f32;
                        }
                        let dur_font = FontId::monospace(8.5_f32);
                        let frames_total = clip.duration_frames.max(0);
                        let secs = (frames_total / i64::from(tl.fps.max(1))) as u32;
                        let show_dur = cw >= 64.0_f32;
                        let name_right = if show_dur {
                            let dur_label = if cw >= 120.0_f32 {
                                format!("{:02}:{:02} · {}f", secs / 60, secs % 60, frames_total)
                            } else {
                                format!("{}f", frames_total)
                            };
                            let dur_w = p
                                .layout_no_wrap(dur_label.clone(), dur_font.clone(), Color32::WHITE)
                                .size()
                                .x;
                            let dur_x = bar_rect.right() - 4.0_f32 - dur_w;
                            p.text(
                                Pos2::new(dur_x, badge_cy),
                                Align2::LEFT_CENTER,
                                &dur_label,
                                dur_font,
                                Color32::from_rgb(190, 192, 200),
                            );
                            dur_x - 4.0_f32
                        } else {
                            bar_rect.right() - 4.0_f32
                        };
                        let name_font = FontId::proportional(9.0_f32);
                        let name_w = (name_right - slot_x).max(0.0_f32);
                        let label = truncate_to_width(&p, &clip.name, name_font.clone(), name_w);
                        if !label.is_empty() {
                            p.text(
                                Pos2::new(slot_x, badge_cy),
                                Align2::LEFT_CENTER,
                                label,
                                name_font,
                                Color32::WHITE,
                            );
                        }
                        if snap.selected_clip_id == Some(clip.id) {
                            p.rect_stroke(
                                crect,
                                CornerRadius::same(2),
                                Stroke::new(1.5_f32, theme::ACCENT_RED),
                                StrokeKind::Inside,
                            );
                        } else {
                            p.rect_stroke(
                                crect,
                                CornerRadius::same(2),
                                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0, 0, 0, 120)),
                                StrokeKind::Inside,
                            );
                        }
                        if let (Some(drag), Some(pos)) = (&active_drag, drag_ptr)
                            && !track.locked
                            && crect.contains(pos)
                        {
                            clip_hit_on_track = true;
                            let ratio = ((pos.x - lane_left) / lane_w).clamp(0.0_f32, 1.0_f32);
                            let drop_frame = (ratio * total_frames).round() as i64;
                            p.rect_filled(
                                crect,
                                CornerRadius::same(2),
                                drag.color.gamma_multiply(0.18_f32),
                            );
                            p.rect_stroke(
                                crect,
                                CornerRadius::same(2),
                                Stroke::new(2.0_f32, drag.color),
                                StrokeKind::Inside,
                            );
                            drop_target = Some(EditDropTarget::Clip {
                                clip_id: clip.id,
                                track_id: track.id,
                                track_kind: track.kind,
                                clip_start: clip.start_frame,
                                clip_duration: clip.duration_frames,
                                drop_frame,
                            });
                        }
                        let cresp = ui.interact(
                            crect,
                            ui.id().with(("edit_clip", clip.id)),
                            Sense::click_and_drag(),
                        );
                        if cresp.hovered() && snap.active_tool == Tool::Blade {
                            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                            if let Some(hpos) = ui.input(|i| i.pointer.hover_pos()) {
                                p.line_segment(
                                    [Pos2::new(hpos.x, ry), Pos2::new(hpos.x, ry + row_h)],
                                    Stroke::new(1.5_f32, theme::ACCENT_RED),
                                );
                                let badge = Rect::from_min_size(
                                    Pos2::new(hpos.x + 5.0_f32, hpos.y - 16.0_f32),
                                    Vec2::new(36.0_f32, 13.0_f32),
                                );
                                p.rect_filled(badge, CornerRadius::same(2), theme::ACCENT_RED);
                                p.text(
                                    badge.center(),
                                    Align2::CENTER_CENTER,
                                    "CUT",
                                    FontId::monospace(8.0_f32),
                                    Color32::WHITE,
                                );
                            }
                        }
                        if cresp.clicked() {
                            if snap.active_tool == Tool::Blade {
                                if let Some(pos) = cresp.interact_pointer_pos() {
                                    let ratio =
                                        ((pos.x - lane_left) / lane_w).clamp(0.0_f32, 1.0_f32);
                                    blade_frame = Some((
                                        (scroll_frames + ratio * total_frames).round() as i64,
                                        clip.id,
                                    ));
                                }
                            } else {
                                clicked_clip = Some(clip.id);
                            }
                        }
                        if (cresp.dragged() || cresp.drag_stopped())
                            && !track.locked
                            && active_drag.is_none()
                        {
                            let df = (cresp.drag_delta().x / lane_w) * total_frames;
                            let raw_start = (clip.start_frame + df.round() as i64).max(0);
                            let snapped = engine.snap_frame(raw_start, 4);
                            let ptr_pos = cresp
                                .interact_pointer_pos()
                                .or_else(|| ui.input(|i| i.pointer.latest_pos()));
                            let hovered_same_kind = ptr_pos.and_then(|pos| {
                                let rel_y = pos.y - row_top;
                                if rel_y < 0.0_f32 {
                                    return None;
                                }
                                let idx = (rel_y / row_h).floor() as usize;
                                tl.tracks
                                    .get(idx)
                                    .filter(|t| !t.locked && t.kind == track.kind)
                                    .map(|t| (idx, t.id, t.kind))
                            });
                            if cresp.drag_stopped() {
                                let tracks_bottom_y = row_top + (tl.tracks.len() as f32) * row_h;
                                if ptr_pos.is_some_and(|p| p.y < row_top - 2.0_f32) {
                                    move_new_track_op = Some((clip.id, snapped, true));
                                } else if ptr_pos.is_some_and(|p| p.y > tracks_bottom_y + 2.0_f32) {
                                    move_new_track_op = Some((clip.id, snapped, false));
                                } else if let Some((_, target_tid, _)) = hovered_same_kind
                                    && target_tid != track.id
                                {
                                    move_track_op = Some((clip.id, target_tid, snapped));
                                } else if snapped != clip.start_frame {
                                    move_op = Some((clip.id, snapped));
                                }
                            } else {
                                if let Some((target_idx, target_tid, target_kind)) =
                                    hovered_same_kind
                                    && target_tid != track.id
                                {
                                    let ghost_x = lane_left
                                        + ((snapped as f32 - scroll_frames) / total_frames)
                                            * lane_w;
                                    clip_drag_highlight =
                                        Some((target_idx, target_kind, ghost_x, cw));
                                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                                }
                                if snapped != clip.start_frame {
                                    move_op = Some((clip.id, snapped));
                                }
                            }
                        }
                    }
                    if !clip_hit_on_track
                        && let (Some(drag), Some(pos)) = (&active_drag, drag_ptr)
                        && !track.locked
                    {
                        let lane_rect = Rect::from_min_size(
                            Pos2::new(lane_left, ry + 1.0_f32),
                            Vec2::new(lane_w, (row_h - 2.0_f32).max(4.0_f32)),
                        );
                        if lane_rect.contains(pos) {
                            let ratio = ((pos.x - lane_left) / lane_w).clamp(0.0_f32, 1.0_f32);
                            let drop_frame = (scroll_frames + ratio * total_frames).round() as i64;
                            p.rect_filled(
                                lane_rect,
                                CornerRadius::same(2),
                                drag.color.gamma_multiply(0.09_f32),
                            );
                            p.rect_stroke(
                                lane_rect,
                                CornerRadius::same(2),
                                Stroke::new(1.5_f32, drag.color),
                                StrokeKind::Inside,
                            );
                            p.line_segment(
                                [
                                    Pos2::new(pos.x, lane_rect.top()),
                                    Pos2::new(pos.x, lane_rect.bottom()),
                                ],
                                Stroke::new(1.5_f32, drag.color),
                            );
                            drop_target = Some(EditDropTarget::Track {
                                track_id: track.id,
                                track_kind: track.kind,
                                drop_frame,
                            });
                        }
                    }
                }

                // Highlight destination track row during vertical cross-track clip drag.
                if let Some((target_idx, target_kind, ghost_x, ghost_w)) = clip_drag_highlight {
                    let target_ry = row_top + (target_idx as f32) * row_h;
                    let stripe = track_kind_color(target_kind);
                    let lane_rect = Rect::from_min_size(
                        Pos2::new(lane_left, target_ry + 1.0_f32),
                        Vec2::new(lane_w, (row_h - 2.0_f32).max(4.0_f32)),
                    );
                    p.rect_filled(
                        lane_rect,
                        CornerRadius::same(2),
                        stripe.gamma_multiply(0.14_f32),
                    );
                    p.rect_stroke(
                        lane_rect,
                        CornerRadius::same(2),
                        Stroke::new(1.5_f32, stripe),
                        StrokeKind::Inside,
                    );
                    let ghost_rect = Rect::from_min_size(
                        Pos2::new(ghost_x, target_ry + 3.0_f32),
                        Vec2::new(ghost_w, (row_h - 6.0_f32).max(4.0_f32)),
                    );
                    p.rect_filled(
                        ghost_rect,
                        CornerRadius::same(2),
                        stripe.gamma_multiply(0.24_f32),
                    );
                    p.rect_stroke(
                        ghost_rect,
                        CornerRadius::same(2),
                        Stroke::new(1.5_f32, stripe),
                        StrokeKind::Inside,
                    );
                }

                // Transition wedges drawn directly on timeline edit points.
                for tr in &tl.transitions {
                    let tx =
                        lane_left + ((tr.frame as f32 - scroll_frames) / total_frames) * lane_w;
                    let tw = ((tr.duration_frames as f32 / total_frames) * lane_w).max(6.0_f32);
                    if tx + tw < lane_left || tx - tw > lane_left + lane_w {
                        continue;
                    }
                    let trect = Rect::from_center_size(
                        Pos2::new(tx, row_top + 6.0_f32),
                        Vec2::new(tw, 10.0_f32),
                    );
                    p.rect_filled(trect, CornerRadius::same(1), theme::ACCENT_AMBER);
                }

                let ph_x = lane_left
                    + (((tl.playhead_frame as f32 - scroll_frames) / total_frames) * lane_w)
                        .clamp(0.0_f32, lane_w);
                p.line_segment(
                    [
                        Pos2::new(ph_x, rect.top() + ruler_h),
                        Pos2::new(ph_x, rect.bottom()),
                    ],
                    Stroke::new(1.5_f32, Color32::WHITE),
                );
                p.line_segment(
                    [
                        Pos2::new(ph_x, rect.top() + 4.0_f32),
                        Pos2::new(ph_x, rect.top() + ruler_h),
                    ],
                    Stroke::new(1.5_f32, theme::ACCENT_RED),
                );
                p.rect_filled(
                    Rect::from_center_size(
                        Pos2::new(ph_x, rect.top() + ruler_h - 1.0_f32),
                        Vec2::new(9.0_f32, 10.0_f32),
                    ),
                    CornerRadius::same(1),
                    theme::ACCENT_RED,
                );

                if let Some(frame) = scrub_frame {
                    engine.scrub_playhead(frame, 0.0);
                }
                if let Some((frame, cid)) = blade_frame {
                    engine.select_clip(Some(cid));
                    engine.set_playhead(frame);
                    engine.apply_action(Action::SplitAtPlayhead);
                }
                if let Some(cid) = clicked_clip {
                    engine.select_clip(Some(cid));
                }
                if let Some(tid) = toggle_mute {
                    engine.toggle_track_mute(tid);
                }
                if let Some(tid) = toggle_lock {
                    engine.toggle_track_lock(tid);
                }
                if let Some(tid) = toggle_solo {
                    engine.toggle_track_solo(tid);
                }
                if let Some((cid, new_start, above)) = move_new_track_op {
                    let _ = engine.move_clip_to_new_track(cid, new_start, above);
                } else if let Some((cid, target_tid, new_start)) = move_track_op {
                    let _ = engine.move_clip_to_track(cid, target_tid, new_start);
                } else if let Some((cid, new_start)) = move_op {
                    engine.move_clip(cid, new_start, None);
                }
                if let Some(drag) = active_drag {
                    let cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
                    let released = ui.input(|i| i.pointer.any_released());
                    if cancel {
                        state.dragging_item = None;
                    } else if released {
                        if let Some(target) = drop_target {
                            apply_edit_drop(engine, snap, &drag, target);
                        }
                        state.dragging_item = None;
                    } else if let Some(pos) = drag_ptr {
                        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                        let overlay = ui.ctx().layer_painter(egui::LayerId::new(
                            egui::Order::Tooltip,
                            egui::Id::new("edit_fx_drag_preview"),
                        ));
                        let tag_font = FontId::monospace(8.0_f32);
                        let lbl_font = FontId::proportional(10.0_f32);
                        let short: String = drag.label.chars().take(28).collect();
                        let lbl_w = overlay
                            .layout_no_wrap(short.clone(), lbl_font.clone(), Color32::WHITE)
                            .size()
                            .x;
                        let pill_w = (36.0_f32 + lbl_w).clamp(80.0_f32, 240.0_f32);
                        let pill_rect = Rect::from_min_size(
                            pos + Vec2::new(12.0_f32, -10.0_f32),
                            Vec2::new(pill_w, 22.0_f32),
                        );
                        overlay.rect_filled(
                            pill_rect,
                            CornerRadius::same(4),
                            Color32::from_rgba_unmultiplied(18, 20, 26, 235),
                        );
                        overlay.rect_stroke(
                            pill_rect,
                            CornerRadius::same(4),
                            Stroke::new(1.5_f32, drag.color),
                            StrokeKind::Inside,
                        );
                        let badge = Rect::from_min_size(
                            pill_rect.min + Vec2::new(3.0_f32, 3.0_f32),
                            Vec2::new(22.0_f32, 16.0_f32),
                        );
                        overlay.rect_filled(
                            badge,
                            CornerRadius::same(2),
                            drag.color.gamma_multiply(0.22_f32),
                        );
                        overlay.text(
                            badge.center(),
                            Align2::CENTER_CENTER,
                            drag.tag,
                            tag_font,
                            drag.color,
                        );
                        overlay.text(
                            Pos2::new(badge.right() + 6.0_f32, pill_rect.center().y),
                            Align2::LEFT_CENTER,
                            short,
                            lbl_font,
                            Color32::WHITE,
                        );
                    }
                }
            },
        );

        if state.show_mixer {
            ui.add_space(6.0_f32);
            ui.allocate_ui_with_layout(
                Vec2::new(mixer_w, lower_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::Frame::NONE
                        .fill(theme::BG_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(mixer_w - 12.0_f32, lower_h - 12.0_f32));
                            section_label(ui, "Mixer  ·  FX → DY → EQ");
                            ui.separator();
                            let any_solo = snap
                                .project
                                .timeline
                                .tracks
                                .iter()
                                .any(|t| t.kind == TrackKind::Audio && t.solo);
                            let mut mix_toggle_solo: Option<u64> = None;
                            let mut mix_toggle_mute: Option<u64> = None;
                            egui::ScrollArea::vertical()
                                .id_salt("edit_mixer_scroll")
                                .max_height((lower_h - 72.0_f32).max(60.0_f32))
                                .show(ui, |ui| {
                                    for track in snap
                                        .project
                                        .timeline
                                        .tracks
                                        .iter()
                                        .filter(|t| t.kind == TrackKind::Audio)
                                    {
                                        let tid = track.id;
                                        let tname = track.name.as_str();
                                        let muted = track.muted;
                                        let solo = track.solo;
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 5.0_f32;
                                            let (dot_rect, _) = ui.allocate_exact_size(
                                                Vec2::splat(8.0_f32),
                                                Sense::hover(),
                                            );
                                            ui.painter().circle_filled(
                                                dot_rect.center(),
                                                2.7_f32,
                                                theme::ACCENT_GREEN,
                                            );
                                            let name_w =
                                                (ui.available_width() - 46.0_f32).max(24.0_f32);
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(name_w, 16.0_f32),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(tname)
                                                                .size(FONT_BODY)
                                                                .color(if muted {
                                                                    theme::TEXT_MUTED
                                                                } else if any_solo && !solo {
                                                                    theme::TEXT_SECONDARY
                                                                } else {
                                                                    theme::TEXT_PRIMARY
                                                                }),
                                                        )
                                                        .truncate(),
                                                    )
                                                    .on_hover_text(tname);
                                                },
                                            );
                                            if mixer_dot_toggle(
                                                ui,
                                                ui.id().with(("edit_mix_solo", tid)),
                                                solo,
                                                theme::ACCENT_CYAN,
                                                if solo {
                                                    "Soloed — click to unsolo"
                                                } else {
                                                    "Solo track"
                                                },
                                            )
                                            .clicked()
                                            {
                                                mix_toggle_solo = Some(tid);
                                            }
                                            if mixer_dot_toggle(
                                                ui,
                                                ui.id().with(("edit_mix_mute", tid)),
                                                muted,
                                                theme::ACCENT_RED,
                                                if muted {
                                                    "Muted — click to unmute"
                                                } else {
                                                    "Mute track"
                                                },
                                            )
                                            .clicked()
                                            {
                                                mix_toggle_mute = Some(tid);
                                            }
                                        });
                                        ui.add_space(2.0_f32);
                                    }
                                });
                            if let Some(tid) = mix_toggle_solo {
                                engine.toggle_track_solo(tid);
                            }
                            if let Some(tid) = mix_toggle_mute {
                                engine.toggle_track_mute(tid);
                            }
                            ui.separator();
                            let (ml, mr) = (
                                snap.meter_levels.0.clamp(0.0_f32, 1.0_f32),
                                snap.meter_levels.1.clamp(0.0_f32, 1.0_f32),
                            );
                            let meter_w = (mixer_w - 54.0_f32).max(40.0_f32);
                            for (label, level) in [("L", ml), ("R", mr)] {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(label)
                                            .monospace()
                                            .size(FONT_META)
                                            .color(theme::TEXT_MUTED),
                                    );
                                    let (brect, _) = ui.allocate_exact_size(
                                        Vec2::new(meter_w, 8.0_f32),
                                        Sense::hover(),
                                    );
                                    let mp = ui.painter();
                                    mp.rect_filled(brect, CornerRadius::same(1), theme::BG_LANE);
                                    mp.rect_stroke(
                                        brect,
                                        CornerRadius::same(1),
                                        Stroke::new(1.0_f32, theme::BORDER),
                                        StrokeKind::Inside,
                                    );
                                    let filled = brect.width() * level;
                                    if filled > 0.5_f32 {
                                        let col = if level > 0.9_f32 {
                                            theme::ACCENT_RED
                                        } else if level > 0.7_f32 {
                                            theme::ACCENT_AMBER
                                        } else {
                                            theme::ACCENT_GREEN
                                        };
                                        mp.rect_filled(
                                            Rect::from_min_size(
                                                brect.min,
                                                Vec2::new(filled, brect.height()),
                                            ),
                                            CornerRadius::same(1),
                                            col,
                                        );
                                    }
                                });
                            }
                            let to_db = |v: f32| {
                                if v <= 0.0001_f32 {
                                    "-∞".to_owned()
                                } else {
                                    format!("{:.1}", 20.0_f32 * v.log10())
                                }
                            };
                            ui.label(
                                egui::RichText::new(format!(
                                    "L {} dB   R {} dB",
                                    to_db(ml),
                                    to_db(mr)
                                ))
                                .monospace()
                                .size(FONT_META)
                                .color(
                                    if ml > 0.01_f32 || mr > 0.01_f32 {
                                        theme::ACCENT_GREEN
                                    } else {
                                        theme::TEXT_MUTED
                                    },
                                ),
                            );
                        });
                },
            );
        }
    });

    // ── BOTTOM FULL-WIDTH PARAMETERS KEYFRAME DOPE-SHEET ─────────────────────
    if state.show_parameters {
        draw_h_splitter(ui, avail.x, |dy| {
            state.params_height = (state.params_height - dy).clamp(68.0_f32, 240.0_f32);
        });
        draw_bottom_parameters_dopesheet(ui, avail.x, params_h, snap, &total_tc);
    }
}

fn format_fx_id(id: &str) -> String {
    id.split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut word = String::with_capacity(part.len());
                    for ch in first.to_uppercase() {
                        word.push(ch);
                    }
                    word.push_str(chars.as_str());
                    word
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn draw_fx_param_row(
    ui: &mut egui::Ui,
    fx_id: &'static str,
    spec: &FxParamSpec,
    overrides: &mut HashMap<(&'static str, &'static str), f32>,
) {
    let key = (fx_id, spec.key);
    let mut value = overrides.get(&key).copied().unwrap_or(spec.default);
    let is_modified = (value - spec.default).abs() > 1e-5_f32;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0_f32;
        ui.label(
            egui::RichText::new(spec.label)
                .size(FONT_META - 0.5_f32)
                .color(if is_modified {
                    theme::ACCENT_ORANGE
                } else {
                    theme::TEXT_SECONDARY
                }),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if is_modified
                && ui
                    .small_button(egui::RichText::new("↺").size(FONT_META - 0.5_f32))
                    .on_hover_text(format!("Reset {} to {:.2}", spec.label, spec.default))
                    .clicked()
            {
                overrides.remove(&key);
                value = spec.default;
            }
            ui.label(
                egui::RichText::new(spec.unit)
                    .size(FONT_META - 1.0_f32)
                    .color(theme::TEXT_MUTED),
            );
        });
    });
    let slider = egui::Slider::new(&mut value, spec.min..=spec.max)
        .clamping(egui::SliderClamping::Always)
        .fixed_decimals(2);
    if ui.add(slider).changed() {
        if (value - spec.default).abs() <= 1e-5_f32 {
            overrides.remove(&key);
        } else {
            overrides.insert(key, value);
        }
    }
}

fn draw_fx_descriptor_card(
    ui: &mut egui::Ui,
    state: &mut EditPageState,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    clip: &Clip,
    has_clip: bool,
    desc: &'static FxDescriptor,
) {
    let display_name = format_fx_id(desc.id);
    let expanded = state.expanded_fx_id == Some(desc.id);
    let modified_count = desc
        .params
        .iter()
        .filter(|spec| {
            state
                .fx_param_overrides
                .get(&(desc.id, spec.key))
                .is_some_and(|v| (*v - spec.default).abs() > 1e-5_f32)
        })
        .count();
    let w = (ui.available_width() - 12.0_f32).max(110.0_f32);
    ui.horizontal(|ui| {
        ui.add_space(8.0_f32);
        let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 20.0_f32), Sense::click());
        let p = ui.painter_at(r);
        p.rect_filled(
            r,
            CornerRadius::same(2),
            if expanded {
                theme::BG_TAB_ACTIVE
            } else {
                theme::BG_CANVAS
            },
        );
        p.rect_stroke(
            r,
            CornerRadius::same(2),
            Stroke::new(
                0.7_f32,
                if expanded || resp.hovered() {
                    theme::ACCENT_BLUE
                } else {
                    theme::BORDER
                },
            ),
            StrokeKind::Inside,
        );
        p.text(
            Pos2::new(r.left() + 8.0_f32, r.center().y),
            Align2::LEFT_CENTER,
            &display_name,
            FontId::proportional(FONT_META - 0.3_f32),
            if modified_count > 0 {
                theme::ACCENT_ORANGE
            } else {
                theme::TEXT_PRIMARY
            },
        );
        let right_label = if modified_count > 0 {
            format!(
                "{modified_count}/{} {}",
                desc.params.len(),
                if expanded { "▾" } else { "▸" }
            )
        } else {
            format!("{} {}", desc.params.len(), if expanded { "▾" } else { "▸" })
        };
        p.text(
            Pos2::new(r.right() - 6.0_f32, r.center().y),
            Align2::RIGHT_CENTER,
            right_label,
            FontId::proportional(FONT_META - 1.0_f32),
            theme::TEXT_MUTED,
        );
        if resp
            .on_hover_text(format!(
                "{} ({}) — {} parameters",
                display_name,
                desc.family,
                desc.params.len()
            ))
            .clicked()
        {
            state.expanded_fx_id = if expanded { None } else { Some(desc.id) };
        }
    });
    if expanded {
        ui.horizontal(|ui| {
            ui.add_space(12.0_f32);
            egui::Frame::new()
                .fill(theme::BG_PANEL_RAISED)
                .stroke(Stroke::new(0.7_f32, theme::BORDER))
                .corner_radius(CornerRadius::same(3))
                .inner_margin(egui::Margin::symmetric(6, 5))
                .show(ui, |ui| {
                    ui.set_width((ui.available_width() - 6.0_f32).max(100.0_f32));
                    ui.horizontal(|ui| {
                        let stack_enabled = has_clip;
                        if ui
                            .add_enabled(
                                stack_enabled,
                                egui::Button::new(
                                    egui::RichText::new("+ Stack").size(FONT_META - 0.5_f32),
                                ),
                            )
                            .on_hover_text(if stack_enabled {
                                format!("Append {display_name} node to selected clip")
                            } else {
                                "Select a clip to stack this effect".to_owned()
                            })
                            .clicked()
                        {
                            let payload = EditDragPayload {
                                kind: EditDragKind::VideoFx,
                                label: display_name.clone(),
                                tag: "FX",
                                color: theme::ACCENT_ORANGE,
                            };
                            apply_fx_node_to_clip(engine, snap, clip.id, &payload);
                        }
                        if ui
                            .add_enabled(
                                modified_count > 0,
                                egui::Button::new(
                                    egui::RichText::new("Reset All").size(FONT_META - 0.5_f32),
                                ),
                            )
                            .on_hover_text("Reset all parameters for this effect to defaults")
                            .clicked()
                        {
                            for spec in desc.params {
                                state.fx_param_overrides.remove(&(desc.id, spec.key));
                            }
                        }
                    });
                    ui.add_space(3.0_f32);
                    for spec in desc.params {
                        draw_fx_param_row(ui, desc.id, spec, &mut state.fx_param_overrides);
                    }
                });
        });
    }
    ui.add_space(1.5_f32);
}

#[allow(clippy::too_many_arguments)]
fn draw_inspector_tab_body(
    ui: &mut egui::Ui,
    state: &mut EditPageState,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    clip: &Clip,
    has_clip: bool,
    playhead_frame: i64,
    fps: u32,
    tc: Timecode,
    drop_frame: bool,
) {
    let local_frame =
        (playhead_frame - clip.start_frame).clamp(0, clip.duration_frames.saturating_sub(1).max(0));
    match state.inspector_tab {
        // 0 = Video
        0 => {
            let mut tr = clip.eval_transform(local_frame);
            let mut tr_changed = false;
            egui::CollapsingHeader::new(
                egui::RichText::new("Composite")
                    .strong()
                    .size(FONT_SECTION)
                    .color(theme::TEXT_PRIMARY),
            )
            .default_open(true)
            .show(ui, |ui| {
                let modes = [
                    (nle_core::CompositeMode::Normal, "Normal"),
                    (nle_core::CompositeMode::Add, "Add"),
                    (nle_core::CompositeMode::Multiply, "Multiply"),
                    (nle_core::CompositeMode::Screen, "Screen"),
                    (nle_core::CompositeMode::Overlay, "Overlay"),
                    (nle_core::CompositeMode::Darken, "Darken"),
                    (nle_core::CompositeMode::Lighten, "Lighten"),
                    (nle_core::CompositeMode::SoftLight, "Soft Light"),
                ];
                let sel_mode = modes
                    .iter()
                    .find(|(m, _)| *m == tr.composite_mode)
                    .map_or("Normal", |(_, lbl)| *lbl);
                egui::ComboBox::from_id_salt("edit_comp_mode")
                    .selected_text(sel_mode)
                    .show_ui(ui, |ui| {
                        for (m, lbl) in modes {
                            if ui
                                .selectable_value(&mut tr.composite_mode, m, lbl)
                                .clicked()
                            {
                                tr_changed = true;
                            }
                        }
                    });
                tr_changed |= draw_kf_slider(
                    ui,
                    engine,
                    clip,
                    local_frame,
                    "Opacity",
                    "opacity",
                    &mut tr.opacity,
                    0.0_f32..=1.0_f32,
                );
            });
            egui::CollapsingHeader::new(
                egui::RichText::new("Transform")
                    .strong()
                    .size(FONT_SECTION)
                    .color(theme::TEXT_PRIMARY),
            )
            .default_open(true)
            .show(ui, |ui| {
                tr_changed |= draw_kf_slider(
                    ui,
                    engine,
                    clip,
                    local_frame,
                    "Zoom X",
                    "scale_x",
                    &mut tr.scale_x,
                    0.1_f32..=4.0_f32,
                );
                tr_changed |= draw_kf_slider(
                    ui,
                    engine,
                    clip,
                    local_frame,
                    "Zoom Y",
                    "scale_y",
                    &mut tr.scale_y,
                    0.1_f32..=4.0_f32,
                );
                tr_changed |= draw_kf_slider(
                    ui,
                    engine,
                    clip,
                    local_frame,
                    "Pos X",
                    "pos_x",
                    &mut tr.pos_x,
                    -1920.0_f32..=1920.0_f32,
                );
                tr_changed |= draw_kf_slider(
                    ui,
                    engine,
                    clip,
                    local_frame,
                    "Pos Y",
                    "pos_y",
                    &mut tr.pos_y,
                    -1080.0_f32..=1080.0_f32,
                );
                tr_changed |= draw_kf_slider(
                    ui,
                    engine,
                    clip,
                    local_frame,
                    "Rotate",
                    "rotation",
                    &mut tr.rotation_deg,
                    -180.0_f32..=180.0_f32,
                );
                tr_changed |= ui
                    .add(egui::Slider::new(&mut tr.pitch_deg, -180.0_f32..=180.0_f32).text("Pitch"))
                    .changed();
                tr_changed |= ui
                    .add(egui::Slider::new(&mut tr.yaw_deg, -180.0_f32..=180.0_f32).text("Yaw"))
                    .changed();
                ui.horizontal(|ui| {
                    tr_changed |= ui.checkbox(&mut tr.flip_x, "Flip X").changed();
                    tr_changed |= ui.checkbox(&mut tr.flip_y, "Flip Y").changed();
                });
            });
            egui::CollapsingHeader::new(
                egui::RichText::new("Cropping")
                    .strong()
                    .size(FONT_SECTION)
                    .color(theme::TEXT_PRIMARY),
            )
            .default_open(false)
            .show(ui, |ui| {
                tr_changed |= ui
                    .add(egui::Slider::new(&mut tr.crop_left, 0.0_f32..=50.0_f32).text("Left %"))
                    .changed();
                tr_changed |= ui
                    .add(egui::Slider::new(&mut tr.crop_right, 0.0_f32..=50.0_f32).text("Right %"))
                    .changed();
                tr_changed |= ui
                    .add(egui::Slider::new(&mut tr.crop_top, 0.0_f32..=50.0_f32).text("Top %"))
                    .changed();
                tr_changed |= ui
                    .add(
                        egui::Slider::new(&mut tr.crop_bottom, 0.0_f32..=50.0_f32).text("Bottom %"),
                    )
                    .changed();
                tr_changed |= ui
                    .add(
                        egui::Slider::new(&mut tr.crop_softness, 0.0_f32..=100.0_f32)
                            .text("Softness"),
                    )
                    .changed();
            });
            egui::CollapsingHeader::new(
                egui::RichText::new("Dynamic Zoom & Lens")
                    .strong()
                    .size(FONT_SECTION)
                    .color(theme::TEXT_PRIMARY),
            )
            .default_open(false)
            .show(ui, |ui| {
                tr_changed |= ui
                    .checkbox(&mut tr.dynamic_zoom_enabled, "Enable Dynamic Zoom")
                    .changed();
                tr_changed |= ui
                    .add(
                        egui::Slider::new(&mut tr.lens_distortion, -1.0_f32..=1.0_f32)
                            .text("Distortion"),
                    )
                    .changed();
            });
            egui::CollapsingHeader::new(
                egui::RichText::new("Speed & Retime")
                    .strong()
                    .size(FONT_SECTION)
                    .color(theme::TEXT_PRIMARY),
            )
            .default_open(false)
            .show(ui, |ui| {
                tr_changed |= ui
                    .add(egui::Slider::new(&mut tr.speed, 0.1_f32..=4.0_f32).text("Speed ×"))
                    .changed();
            });
            if tr_changed && has_clip {
                engine.update_selected_transform_at_playhead(tr);
            }
            egui::CollapsingHeader::new(
                egui::RichText::new("Color Grade")
                    .strong()
                    .size(FONT_SECTION)
                    .color(theme::TEXT_PRIMARY),
            )
            .default_open(true)
            .show(ui, |ui| {
                let mut g = clip.grade.clone();
                let mut changed = false;
                changed |= ui
                    .add(egui::Slider::new(&mut g.contrast, 0.0_f32..=2.0_f32).text("Contrast"))
                    .changed();
                changed |= ui
                    .add(egui::Slider::new(&mut g.saturation, 0.0_f32..=2.0_f32).text("Sat"))
                    .changed();
                changed |= ui
                    .add(egui::Slider::new(&mut g.gain, 0.0_f32..=2.0_f32).text("Gain"))
                    .changed();
                if changed && has_clip {
                    engine.update_selected_grade(g);
                }
            });
        }
        // 1 = Audio (with 6-band Equalizer graph & B1-B6 chips)
        1 => {
            let mut tr = clip.eval_transform(local_frame);
            let mut tr_changed = false;
            egui::CollapsingHeader::new(
                egui::RichText::new("Volume & Pan")
                    .strong()
                    .size(FONT_SECTION)
                    .color(theme::TEXT_PRIMARY),
            )
            .default_open(true)
            .show(ui, |ui| {
                tr_changed |= ui
                    .add(egui::Slider::new(&mut tr.volume_db, -48.0_f32..=12.0_f32).text("Vol dB"))
                    .changed();
                tr_changed |= ui
                    .add(egui::Slider::new(&mut tr.audio_pan, -1.0_f32..=1.0_f32).text("Pan"))
                    .changed();
            });
            egui::CollapsingHeader::new(
                egui::RichText::new("Pitch")
                    .strong()
                    .size(FONT_SECTION)
                    .color(theme::TEXT_PRIMARY),
            )
            .default_open(false)
            .show(ui, |ui| {
                tr_changed |= ui
                    .add(
                        egui::Slider::new(&mut tr.audio_pitch_semitones, -12.0_f32..=12.0_f32)
                            .text("Semitones"),
                    )
                    .changed();
                tr_changed |= ui
                    .add(
                        egui::Slider::new(&mut tr.audio_pitch_cents, -100.0_f32..=100.0_f32)
                            .text("Cents"),
                    )
                    .changed();
            });
            egui::CollapsingHeader::new(
                egui::RichText::new("Equalizer (6-Band)")
                    .strong()
                    .size(FONT_SECTION)
                    .color(theme::TEXT_PRIMARY),
            )
            .default_open(true)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0_f32;
                    for (i, band) in tr.eq_bands.iter_mut().enumerate() {
                        let on = band.enabled;
                        let lbl = format!("B{}", i + 1);
                        let resp = ui.selectable_label(
                            on,
                            egui::RichText::new(lbl)
                                .monospace()
                                .size(FONT_META)
                                .color(if on {
                                    theme::ACCENT_CYAN
                                } else {
                                    theme::TEXT_MUTED
                                }),
                        );
                        if resp.clicked() {
                            band.enabled = !on;
                            tr_changed = true;
                        }
                    }
                });
                let eq_w = (ui.available_width() - 4.0_f32).max(140.0_f32);
                let eq_h = 74.0_f32;
                let (eq_r, _) = ui.allocate_exact_size(Vec2::new(eq_w, eq_h), Sense::hover());
                let ep = ui.painter_at(eq_r);
                ep.rect_filled(eq_r, CornerRadius::same(3), Color32::from_rgb(16, 18, 22));
                ep.rect_stroke(
                    eq_r,
                    CornerRadius::same(3),
                    Stroke::new(0.8_f32, theme::BORDER),
                    StrokeKind::Inside,
                );
                // 0 dB center line and grid
                let mid_y = eq_r.center().y;
                ep.line_segment(
                    [
                        Pos2::new(eq_r.left(), mid_y),
                        Pos2::new(eq_r.right(), mid_y),
                    ],
                    Stroke::new(0.8_f32, theme::BORDER_STRONG),
                );
                for frac in [0.25_f32, 0.75_f32] {
                    let gy = eq_r.top() + eq_r.height() * frac;
                    ep.line_segment(
                        [Pos2::new(eq_r.left(), gy), Pos2::new(eq_r.right(), gy)],
                        Stroke::new(0.5_f32, Color32::from_rgba_unmultiplied(90, 96, 110, 80)),
                    );
                }
                let band_labels = ["60Hz", "200", "800", "2k", "6k", "16k"];
                let mut pts: Vec<Pos2> = Vec::with_capacity(6);
                for (i, band_lbl) in band_labels.iter().enumerate() {
                    let fx = (i as f32 + 0.5_f32) / 6.0_f32;
                    let bx = eq_r.left() + eq_r.width() * fx;
                    let g = if tr.eq_bands[i].enabled {
                        tr.eq_bands[i].gain_db
                    } else {
                        0.0_f32
                    };
                    let by = mid_y - (g / 18.0_f32) * (eq_r.height() * 0.42_f32);
                    pts.push(Pos2::new(bx, by));
                    ep.text(
                        Pos2::new(bx, eq_r.bottom() - 3.0_f32),
                        Align2::CENTER_BOTTOM,
                        *band_lbl,
                        FontId::monospace(7.5_f32),
                        theme::TEXT_MUTED,
                    );
                }
                ep.add(egui::Shape::line(
                    pts.clone(),
                    Stroke::new(1.5_f32, theme::ACCENT_CYAN),
                ));
                for (i, pt) in pts.iter().enumerate() {
                    ep.circle_filled(
                        *pt,
                        3.2_f32,
                        if tr.eq_bands[i].enabled {
                            theme::ACCENT_AMBER
                        } else {
                            theme::TEXT_MUTED
                        },
                    );
                }
                for (i, lbl) in ["B1", "B2", "B3", "B4", "B5", "B6"].iter().enumerate() {
                    tr_changed |= ui
                        .add(
                            egui::Slider::new(&mut tr.eq_bands[i].gain_db, -18.0_f32..=18.0_f32)
                                .text(format!("{lbl} dB")),
                        )
                        .changed();
                }
            });
            egui::CollapsingHeader::new(
                egui::RichText::new("Cleanup")
                    .strong()
                    .size(FONT_SECTION)
                    .color(theme::TEXT_PRIMARY),
            )
            .default_open(false)
            .show(ui, |ui| {
                tr_changed |= ui
                    .checkbox(&mut tr.voice_isolation, "Voice Isolation")
                    .changed();
                tr_changed |= ui
                    .checkbox(&mut tr.dialogue_leveler, "Dialogue Leveler")
                    .changed();
            });
            if tr_changed && has_clip {
                engine.update_selected_transform_at_playhead(tr);
            }
        }
        // 2 = FX
        2 => {
            section_label(ui, "Video & Audio FX");
            meta_label(
                ui,
                "Expand a family to inspect typed parameters or stack onto the clip.",
            );
            ui.add_space(4.0_f32);
            for fam in FX_CORE_FAMILIES {
                let descriptors = fx_descriptors_in_family(fam);
                let fam_expanded = state.expanded_fx_family == Some(fam);
                let w = (ui.available_width() - 4.0_f32).max(120.0_f32);
                let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 22.0_f32), Sense::click());
                let p = ui.painter_at(r);
                p.rect_filled(
                    r,
                    CornerRadius::same(3),
                    if fam_expanded {
                        theme::BG_TAB_ACTIVE
                    } else {
                        theme::BG_PANEL_RAISED
                    },
                );
                p.rect_stroke(
                    r,
                    CornerRadius::same(3),
                    Stroke::new(
                        0.8_f32,
                        if fam_expanded || resp.hovered() {
                            theme::ACCENT_ORANGE
                        } else {
                            theme::BORDER
                        },
                    ),
                    StrokeKind::Inside,
                );
                icons::draw_badge_fx(
                    &p,
                    Pos2::new(r.left() + 11.0_f32, r.center().y),
                    9.5_f32,
                    theme::ACCENT_ORANGE,
                );
                p.text(
                    Pos2::new(r.left() + 24.0_f32, r.center().y),
                    Align2::LEFT_CENTER,
                    fam,
                    FontId::proportional(FONT_META),
                    theme::TEXT_PRIMARY,
                );
                p.text(
                    Pos2::new(r.right() - 8.0_f32, r.center().y),
                    Align2::RIGHT_CENTER,
                    format!(
                        "{} {}",
                        descriptors.len(),
                        if fam_expanded { "▾" } else { "▸" }
                    ),
                    FontId::proportional(FONT_META - 0.5_f32),
                    theme::TEXT_MUTED,
                );
                if resp
                    .on_hover_text(format!(
                        "Toggle {fam} effects ({} available)",
                        descriptors.len()
                    ))
                    .clicked()
                {
                    if fam_expanded {
                        state.expanded_fx_family = None;
                        state.expanded_fx_id = None;
                    } else {
                        state.expanded_fx_family = Some(fam);
                        state.expanded_fx_id = descriptors.first().map(|d| d.id);
                    }
                }
                if fam_expanded {
                    ui.add_space(2.0_f32);
                    for desc in descriptors {
                        draw_fx_descriptor_card(ui, state, engine, snap, clip, has_clip, desc);
                    }
                }
                ui.add_space(2.0_f32);
            }
            ui.add_space(4.0_f32);
            section_label(ui, "Additional Families");
            for fam in nle_core::RESOLVE_FX_FAMILIES {
                if FX_CORE_FAMILIES.contains(&fam) {
                    continue;
                }
                let w = (ui.available_width() - 4.0_f32).max(120.0_f32);
                let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 19.0_f32), Sense::click());
                let p = ui.painter_at(r);
                p.rect_filled(r, CornerRadius::same(3), theme::BG_PANEL_RAISED);
                p.rect_stroke(
                    r,
                    CornerRadius::same(3),
                    Stroke::new(
                        0.7_f32,
                        if resp.hovered() {
                            theme::ACCENT_RED
                        } else {
                            theme::BORDER
                        },
                    ),
                    StrokeKind::Inside,
                );
                p.text(
                    Pos2::new(r.left() + 8.0_f32, r.center().y),
                    Align2::LEFT_CENTER,
                    fam,
                    FontId::proportional(FONT_META - 0.5_f32),
                    theme::TEXT_SECONDARY,
                );
                let _ = resp.on_hover_text(format!("{fam} (no parameter schema registered yet)"));
                ui.add_space(2.0_f32);
            }
        }
        // 3 = Trans (Transition — persisted via engine.set_selected_clip_transition)
        3 => {
            section_label(ui, "Transition Settings");
            let mut spec = clip.transition_spec.clone().unwrap_or_default();
            let mut t_changed = false;
            let types = [
                "Cross Dissolve",
                "Dip to Color",
                "Additive Dissolve",
                "Smooth Cut",
                "Edge Wipe",
                "Iris Round",
            ];
            let cur_type = spec.kind.clone();
            egui::ComboBox::from_id_salt("edit_trans_type")
                .selected_text(cur_type)
                .show_ui(ui, |ui| {
                    for t in types {
                        if ui
                            .selectable_value(&mut spec.kind, t.to_owned(), t)
                            .clicked()
                        {
                            t_changed = true;
                        }
                    }
                });
            let mut dur_f = spec.duration_frames as f32;
            if ui
                .add(egui::Slider::new(&mut dur_f, 1.0_f32..=120.0_f32).text("Duration (f)"))
                .changed()
            {
                spec.duration_frames = dur_f.round() as i64;
                t_changed = true;
            }
            section_label(ui, "Alignment");
            ui.horizontal(|ui| {
                for (a, lbl) in [
                    (nle_core::TransitionAlignment::Start, "Start"),
                    (nle_core::TransitionAlignment::Center, "Center"),
                    (nle_core::TransitionAlignment::End, "End"),
                ] {
                    if ui.selectable_value(&mut spec.alignment, a, lbl).clicked() {
                        t_changed = true;
                    }
                }
            });
            section_label(ui, "Ease Curve");
            let eases = [
                (nle_core::TransitionEase::Linear, "Linear"),
                (nle_core::TransitionEase::EaseIn, "Ease In"),
                (nle_core::TransitionEase::EaseOut, "Ease Out"),
                (nle_core::TransitionEase::EaseInOut, "Ease In/Out"),
            ];
            let cur_ease = eases
                .iter()
                .find(|(e, _)| *e == spec.ease)
                .map_or("Linear", |(_, l)| *l);
            egui::ComboBox::from_id_salt("edit_trans_ease")
                .selected_text(cur_ease)
                .show_ui(ui, |ui| {
                    for (e, lbl) in eases {
                        if ui.selectable_value(&mut spec.ease, e, lbl).clicked() {
                            t_changed = true;
                        }
                    }
                });
            if t_changed && has_clip {
                engine.set_selected_clip_transition(Some(spec));
            }
        }
        // 4 = Image (matching Source Color Space / Gamma Curve reference frame)
        4 => {
            section_label(ui, "Resolution & Scaling");
            param_row(ui, "Resolution", "1920 × 1080");
            param_row(ui, "Pixel Aspect", "1.0 × 1.0");
            let mut tr = clip.eval_transform(local_frame);
            let mut tr_changed = false;
            let scales = [
                (nle_core::ImageScaling::Project, "Project"),
                (nle_core::ImageScaling::Crop, "Crop"),
                (nle_core::ImageScaling::Fit, "Fit"),
                (nle_core::ImageScaling::Fill, "Fill"),
                (nle_core::ImageScaling::Stretch, "Stretch"),
            ];
            let cur_scale = scales
                .iter()
                .find(|(s, _)| *s == tr.image_scaling)
                .map_or("Project", |(_, l)| *l);
            egui::ComboBox::from_id_salt("edit_img_scale")
                .selected_text(cur_scale)
                .show_ui(ui, |ui| {
                    for (s, lbl) in scales {
                        if ui.selectable_value(&mut tr.image_scaling, s, lbl).clicked() {
                            tr_changed = true;
                        }
                    }
                });
            tr_changed |= ui
                .add(
                    egui::Slider::new(&mut tr.image_sharpness, 0.0_f32..=1.0_f32).text("Sharpness"),
                )
                .changed();
            if tr_changed && has_clip {
                engine.update_selected_transform_at_playhead(tr.clone());
            }
            ui.separator();
            section_label(ui, "Source Color & Gamma");
            param_row(ui, "Color Space", "Rec.709");
            param_row(ui, "Gamma Space", "Gamma 2.4");
            param_row(ui, "Alpha Mode", "Pre-Divide / Post-Multiply");
            // Gamma / transfer curve graph matching reference frame f_091
            let gw = (ui.available_width() - 4.0_f32).max(120.0_f32);
            let gh = 78.0_f32;
            let (gr, _) = ui.allocate_exact_size(Vec2::new(gw, gh), Sense::hover());
            let gp = ui.painter_at(gr);
            gp.rect_filled(gr, CornerRadius::same(3), Color32::from_rgb(16, 18, 22));
            gp.rect_stroke(
                gr,
                CornerRadius::same(3),
                Stroke::new(0.8_f32, theme::BORDER),
                StrokeKind::Inside,
            );
            for frac in [0.25_f32, 0.5_f32, 0.75_f32] {
                let gx = gr.left() + gr.width() * frac;
                let gy = gr.top() + gr.height() * frac;
                let grid_s = Stroke::new(0.5_f32, Color32::from_rgba_unmultiplied(90, 96, 110, 75));
                gp.line_segment(
                    [Pos2::new(gx, gr.top()), Pos2::new(gx, gr.bottom())],
                    grid_s,
                );
                gp.line_segment(
                    [Pos2::new(gr.left(), gy), Pos2::new(gr.right(), gy)],
                    grid_s,
                );
            }
            let curve_pts: Vec<Pos2> = (0..=20)
                .map(|i| {
                    let t = i as f32 / 20.0_f32;
                    let y = t.powf(0.82_f32 + tr.image_sharpness * 0.35_f32);
                    Pos2::new(gr.left() + t * gr.width(), gr.bottom() - y * gr.height())
                })
                .collect();
            gp.add(egui::Shape::line(
                curve_pts,
                Stroke::new(1.5_f32, theme::TEXT_PRIMARY),
            ));
        }
        // 5 = File (matching Settings / Layers / Comments / Metadata reference frame)
        _ => {
            section_label(ui, "File Settings");
            param_row(ui, "Clip Name", &clip.name);
            param_row(
                ui,
                "Start TC",
                &if has_clip {
                    timeline_tc(tc, drop_frame, clip.start_frame)
                } else {
                    "01:00:00:00".to_owned()
                },
            );
            param_row(ui, "Duration", &format!("{} f", clip.duration_frames));
            param_row(ui, "Timeline FPS", &format!("{fps}"));
            ui.separator();
            section_label(ui, "Layers & Metadata");
            param_row(ui, "Main Layer", "Default");
            param_row(ui, "Effect Mask", "Auto");
            if let Some(asset) = snap
                .project
                .media_pool
                .iter()
                .find(|a| Some(a.id) == clip.asset_id)
            {
                param_row(
                    ui,
                    "Resolution",
                    &format!("{}×{}", asset.width, asset.height),
                );
                param_row(ui, "Has Audio", if asset.has_audio { "Yes" } else { "No" });
                let path_str = asset
                    .path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "virtual / generated".to_owned());
                ui.add_space(4.0_f32);
                meta_label(ui, "Source Path:");
                ui.label(
                    egui::RichText::new(path_str)
                        .monospace()
                        .size(8.5_f32)
                        .color(theme::TEXT_SECONDARY),
                );
            } else {
                param_row(ui, "Pool Clips", &snap.project.media_pool.len().to_string());
                param_row(ui, "Project", &snap.project.name);
                meta_label(ui, "Select a timeline clip to view its linked source path.");
            }
        }
    }
}

fn draw_bottom_parameters_dopesheet(
    ui: &mut egui::Ui,
    panel_w: f32,
    params_h: f32,
    snap: &EditorSnapshot,
    total_tc: &str,
) {
    let tl = &snap.project.timeline;
    egui::Frame::NONE
        .fill(theme::BG_PANEL)
        .stroke(Stroke::new(1.0_f32, theme::BORDER))
        .inner_margin(egui::Margin::symmetric(0, 0))
        .show(ui, |ui| {
            let left_w = 148.0_f32;
            let lane_w = (panel_w - left_w).max(160.0_f32);
            let row_h = 16.0_f32;
            let hdr_h = 20.0_f32;

            let (hr, _) = ui.allocate_exact_size(Vec2::new(panel_w, hdr_h), Sense::hover());
            let hp = ui.painter_at(hr);
            hp.rect_filled(hr, CornerRadius::ZERO, theme::BG_BAR);
            hp.line_segment(
                [
                    Pos2::new(hr.left(), hr.bottom()),
                    Pos2::new(hr.right(), hr.bottom()),
                ],
                Stroke::new(1.0_f32, theme::BORDER),
            );
            let sel_clip = snap.selected_clip_id.and_then(|id| {
                tl.tracks
                    .iter()
                    .flat_map(|t| t.clips.iter())
                    .find(|c| c.id == id)
            });
            hp.text(
                Pos2::new(hr.left() + 10.0_f32, hr.center().y),
                Align2::LEFT_CENTER,
                "Parameters",
                FontId::proportional(10.5_f32),
                theme::TEXT_PRIMARY,
            );
            hp.text(
                Pos2::new(hr.left() + 86.0_f32, hr.center().y),
                Align2::LEFT_CENTER,
                sel_clip.map_or("No clip selected", |c| c.name.as_str()),
                FontId::proportional(9.5_f32),
                theme::TEXT_MUTED,
            );
            hp.text(
                Pos2::new(hr.right() - 10.0_f32, hr.center().y),
                Align2::RIGHT_CENTER,
                format!("Dur {total_tc}  ·  Playhead {}f", tl.playhead_frame),
                FontId::monospace(8.5_f32),
                theme::TEXT_MUTED,
            );

            let groups: [(&str, &[(&str, Color32)]); 7] = [
                (
                    "Transform",
                    &[
                        ("Zoom X", Color32::from_rgb(70, 152, 232)),
                        ("Zoom Y", Color32::from_rgb(220, 74, 68)),
                        ("Position X", Color32::from_rgb(228, 200, 62)),
                        ("Position Y", Color32::from_rgb(168, 96, 224)),
                        ("Rotation Angle", Color32::from_rgb(232, 128, 56)),
                        ("Anchor Point X", Color32::from_rgb(90, 186, 178)),
                        ("Anchor Point Y", Color32::from_rgb(90, 186, 178)),
                        ("Pitch", Color32::from_rgb(122, 170, 220)),
                        ("Yaw", Color32::from_rgb(122, 170, 220)),
                        ("Flip X", Color32::from_rgb(156, 160, 172)),
                        ("Flip Y", Color32::from_rgb(156, 160, 172)),
                    ],
                ),
                (
                    "Crop",
                    &[
                        ("Crop Left", Color32::from_rgb(232, 176, 62)),
                        ("Crop Right", Color32::from_rgb(232, 176, 62)),
                        ("Crop Top", Color32::from_rgb(232, 176, 62)),
                        ("Crop Bottom", Color32::from_rgb(232, 176, 62)),
                        ("Softness", Color32::from_rgb(214, 198, 96)),
                        ("Retain Image Pos", Color32::from_rgb(156, 160, 172)),
                    ],
                ),
                (
                    "Composite",
                    &[
                        ("Composite Mode", Color32::from_rgb(156, 160, 172)),
                        ("Opacity", Color32::from_rgb(228, 228, 236)),
                    ],
                ),
                (
                    "Lens Correction",
                    &[("Distortion", Color32::from_rgb(86, 174, 212))],
                ),
                (
                    "Dynamic Zoom",
                    &[
                        ("Ease", Color32::from_rgb(186, 122, 220)),
                        ("Start", Color32::from_rgb(76, 186, 122)),
                        ("End", Color32::from_rgb(220, 74, 68)),
                    ],
                ),
                (
                    "Speed & Retime",
                    &[
                        ("Speed %", Color32::from_rgb(86, 174, 212)),
                        ("Retime Frame", Color32::from_rgb(232, 146, 62)),
                        ("Retime Speed", Color32::from_rgb(232, 146, 62)),
                    ],
                ),
                (
                    "Audio",
                    &[
                        ("Volume", Color32::from_rgb(76, 196, 118)),
                        ("Pan", Color32::from_rgb(86, 174, 212)),
                        ("Pitch (Semitones)", Color32::from_rgb(232, 186, 62)),
                        ("Pitch (Cents)", Color32::from_rgb(232, 186, 62)),
                    ],
                ),
            ];

            let scroll_h = (params_h - hdr_h - 4.0_f32).max(row_h * 3.0_f32);
            let total_rows: usize = groups.iter().map(|(_, items)| 1 + items.len()).sum();
            let content_h = (total_rows as f32 * row_h).max(scroll_h);
            egui::ScrollArea::vertical()
                .id_salt("edit_params_dopesheet_scroll")
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let (body_r, _) =
                        ui.allocate_exact_size(Vec2::new(panel_w, content_h), Sense::hover());
                    let bp = ui.painter_at(body_r);
                    bp.rect_filled(body_r, CornerRadius::ZERO, theme::BG_LANE);
                    bp.line_segment(
                        [
                            Pos2::new(body_r.left() + left_w, body_r.top()),
                            Pos2::new(body_r.left() + left_w, body_r.bottom()),
                        ],
                        Stroke::new(1.0_f32, theme::BORDER_STRONG),
                    );
                    let mut row_idx = 0_usize;
                    for (grp_name, items) in groups {
                        let gy = body_r.top() + row_idx as f32 * row_h;
                        bp.rect_filled(
                            Rect::from_min_size(
                                Pos2::new(body_r.left(), gy),
                                Vec2::new(panel_w, row_h),
                            ),
                            CornerRadius::ZERO,
                            Color32::from_rgb(24, 25, 31),
                        );
                        bp.text(
                            Pos2::new(body_r.left() + 10.0_f32, gy + row_h * 0.5_f32),
                            Align2::LEFT_CENTER,
                            format!("v  {grp_name}"),
                            FontId::proportional(9.5_f32),
                            theme::TEXT_PRIMARY,
                        );
                        bp.text(
                            Pos2::new(body_r.left() + left_w - 10.0_f32, gy + row_h * 0.5_f32),
                            Align2::RIGHT_CENTER,
                            "< ◇ >",
                            FontId::monospace(8.0_f32),
                            theme::TEXT_MUTED,
                        );
                        row_idx += 1;
                        for (name, dot_col) in items {
                            let ry = body_r.top() + row_idx as f32 * row_h;
                            if row_idx % 2 == 1 {
                                bp.rect_filled(
                                    Rect::from_min_size(
                                        Pos2::new(body_r.left(), ry),
                                        Vec2::new(panel_w, row_h),
                                    ),
                                    CornerRadius::ZERO,
                                    Color32::from_rgba_unmultiplied(255, 255, 255, 4),
                                );
                            }
                            bp.line_segment(
                                [
                                    Pos2::new(body_r.left(), ry + row_h),
                                    Pos2::new(body_r.right(), ry + row_h),
                                ],
                                Stroke::new(
                                    0.5_f32,
                                    Color32::from_rgba_unmultiplied(70, 74, 86, 70),
                                ),
                            );
                            bp.circle_filled(
                                Pos2::new(body_r.left() + 24.0_f32, ry + row_h * 0.5_f32),
                                3.0_f32,
                                *dot_col,
                            );
                            bp.text(
                                Pos2::new(body_r.left() + 34.0_f32, ry + row_h * 0.5_f32),
                                Align2::LEFT_CENTER,
                                *name,
                                FontId::proportional(9.2_f32),
                                theme::TEXT_SECONDARY,
                            );
                            bp.text(
                                Pos2::new(body_r.left() + left_w - 10.0_f32, ry + row_h * 0.5_f32),
                                Align2::RIGHT_CENTER,
                                "< ◇ >",
                                FontId::monospace(7.8_f32),
                                theme::TEXT_MUTED,
                            );
                            row_idx += 1;
                        }
                    }
                    let total_f = tl.total_duration_frames().max(24) as f32;
                    let ph_ratio = (tl.playhead_frame as f32 / total_f).clamp(0.0_f32, 1.0_f32);
                    let ph_x = body_r.left() + left_w + ph_ratio * lane_w;
                    bp.line_segment(
                        [
                            Pos2::new(ph_x, body_r.top()),
                            Pos2::new(ph_x, body_r.bottom()),
                        ],
                        Stroke::new(1.5_f32, theme::ACCENT_RED),
                    );
                    bp.add(egui::Shape::convex_polygon(
                        vec![
                            Pos2::new(ph_x - 4.5_f32, body_r.top()),
                            Pos2::new(ph_x + 4.5_f32, body_r.top()),
                            Pos2::new(ph_x + 4.5_f32, body_r.top() + 5.0_f32),
                            Pos2::new(ph_x, body_r.top() + 9.0_f32),
                            Pos2::new(ph_x - 4.5_f32, body_r.top() + 5.0_f32),
                        ],
                        theme::ACCENT_RED,
                        Stroke::NONE,
                    ));
                });
        });
}

/// Diamond keyframe indicator colors: filled amber when a keyframe sits on the playhead
/// frame, outlined amber when the parameter is animated elsewhere, muted when static.
fn kf_marker(animated: bool, at_key: bool) -> (&'static str, Color32) {
    if at_key {
        ("◆", theme::ACCENT_AMBER)
    } else if animated {
        ("◇", theme::ACCENT_AMBER)
    } else {
        ("◇", theme::TEXT_MUTED)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_kf_slider(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    clip: &Clip,
    local_frame: i64,
    label: &str,
    param: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
) -> bool {
    let animated = clip.has_keyframes(param);
    let at_key = clip.keyframe_at(param, local_frame).is_some();
    let (glyph, color) = kf_marker(animated, at_key);
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().slider_width =
            (ui.available_width() - 96.0_f32).clamp(60.0_f32, 170.0_f32);
        let tip = if at_key {
            format!("Remove {label} keyframe at {local_frame}f")
        } else {
            format!("Add {label} keyframe at {local_frame}f")
        };
        if ui
            .small_button(egui::RichText::new(glyph).color(color))
            .on_hover_text(tip)
            .clicked()
        {
            engine.toggle_selected_keyframe(param, *value);
        }
        changed |= ui
            .add(egui::Slider::new(value, range).text(label))
            .changed();
    });
    changed
}

/// Left-panel "Keyframes" tab: per-parameter animation toggles at the playhead and the
/// selected clip's keyframe list with Go / Del / Clear All actions.
fn draw_keyframes_panel(ui: &mut egui::Ui, snap: &EditorSnapshot, engine: &mut EditorEngine) {
    let tl = &snap.project.timeline;
    let selected_clip = snap
        .selected_clip_id
        .and_then(|id| {
            tl.tracks
                .iter()
                .flat_map(|t| t.clips.iter())
                .find(|c| c.id == id)
        })
        .cloned();
    let has_clip = selected_clip.is_some();
    let clip = selected_clip.unwrap_or_else(|| Clip {
        id: 0,
        asset_id: None,
        linked_clip_id: None,
        title_text: None,
        name: "No clip selected".to_owned(),
        track_id: 0,
        start_frame: 0,
        duration_frames: 0,
        source_in_frame: 0,
        color_hex: "#4A6FA5".to_owned(),
        grade: nle_core::ColorGrade::default(),
        transform: nle_core::ClipTransform::default(),
        keyframes: Vec::new(),
        selected_lut: None,
        transition_spec: None,
        node_graph: None,
    });
    let local = (tl.playhead_frame - clip.start_frame)
        .clamp(0, clip.duration_frames.saturating_sub(1).max(0));
    let eval = clip.eval_transform(local);
    ui.label(
        egui::RichText::new(&clip.name)
            .size(10.0_f32)
            .color(if has_clip {
                theme::TEXT_PRIMARY
            } else {
                theme::TEXT_MUTED
            }),
    );
    ui.label(
        egui::RichText::new(format!(
            "Playhead {}f · Clip local {local}f / {}f",
            tl.playhead_frame, clip.duration_frames
        ))
        .monospace()
        .size(9.0_f32)
        .color(theme::TEXT_MUTED),
    );
    ui.add_space(2.0_f32);
    ui.label(
        egui::RichText::new("Animate at playhead (◆ on / ◇ off)")
            .strong()
            .size(9.5_f32)
            .color(theme::TEXT_SECONDARY),
    );
    for (key, label) in KEYFRAME_PARAMS {
        let animated = has_clip && clip.has_keyframes(key);
        let at_key = has_clip && clip.keyframe_at(key, local).is_some();
        let value = transform_param(&eval, key).unwrap_or(0.0_f32);
        let (glyph, color) = kf_marker(animated, at_key);
        ui.horizontal(|ui| {
            let tip = if !has_clip {
                format!("Select a clip to keyframe {label}")
            } else if at_key {
                format!("Remove {label} keyframe at {local}f")
            } else {
                format!("Add {label} keyframe at {local}f")
            };
            if ui
                .add_enabled(
                    has_clip,
                    egui::Button::new(egui::RichText::new(glyph).color(color)).small(),
                )
                .on_hover_text(tip)
                .clicked()
            {
                engine.toggle_selected_keyframe(key, value);
            }
            ui.label(egui::RichText::new(label).size(9.5_f32).color(if animated {
                theme::TEXT_PRIMARY
            } else {
                theme::TEXT_SECONDARY
            }));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!("{value:.2}"))
                        .monospace()
                        .size(9.0_f32)
                        .color(theme::TEXT_MUTED),
                );
            });
        });
    }
    ui.add_space(4.0_f32);
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!("Keyframes ({})", clip.keyframes.len()))
                .strong()
                .size(9.5_f32)
                .color(theme::TEXT_SECONDARY),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add_enabled(
                    !clip.keyframes.is_empty(),
                    egui::Button::new(egui::RichText::new("Clear All").size(9.0_f32)),
                )
                .on_hover_text("Delete every keyframe on the selected clip")
                .clicked()
            {
                engine.clear_clip_keyframes(clip.id, None);
            }
        });
    });
    if clip.keyframes.is_empty() {
        ui.label(
            egui::RichText::new("No keyframes — click ◇ next to a parameter to add one")
                .size(9.0_f32)
                .color(theme::TEXT_MUTED),
        );
        return;
    }
    let mut go_to: Option<i64> = None;
    let mut remove: Option<(String, i64)> = None;
    for (param, frame, value) in &clip.keyframes {
        let label = KEYFRAME_PARAMS
            .iter()
            .find(|(k, _)| *k == param.as_str())
            .map_or(param.as_str(), |(_, l)| *l);
        ui.horizontal(|ui| {
            let on_playhead = *frame == local;
            ui.label(
                egui::RichText::new(format!("{label} @ {frame}f = {value:.2}"))
                    .monospace()
                    .size(9.0_f32)
                    .color(if on_playhead {
                        theme::ACCENT_AMBER
                    } else {
                        theme::TEXT_PRIMARY
                    }),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("Del")
                    .on_hover_text("Delete keyframe")
                    .clicked()
                {
                    remove = Some((param.clone(), *frame));
                }
                if ui
                    .small_button("Go")
                    .on_hover_text("Move playhead to keyframe")
                    .clicked()
                {
                    go_to = Some(*frame);
                }
            });
        });
    }
    if let Some((param, frame)) = remove {
        engine.remove_clip_keyframe(clip.id, &param, frame);
    }
    if let Some(frame) = go_to {
        engine.set_playhead(clip.start_frame + frame);
    }
}

fn draw_v_splitter(ui: &mut egui::Ui, height: f32, mut on_drag: impl FnMut(f32)) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(5.0_f32, height), Sense::drag());
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, theme::BORDER_STRONG);
    }
    if resp.dragged() {
        on_drag(resp.drag_delta().x);
    }
}

fn draw_h_splitter(ui: &mut egui::Ui, width: f32, mut on_drag: impl FnMut(f32)) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 5.0_f32), Sense::drag());
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, theme::BORDER_STRONG);
    }
    if resp.dragged() {
        on_drag(resp.drag_delta().y);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewerTransport {
    JumpStart,
    StepBack,
    Stop,
    Play,
    Pause,
    StepForward,
    JumpEnd,
    Loop,
    MarkIn,
    MarkOut,
}

fn draw_viewer_transport_icon(
    painter: &egui::Painter,
    icon: ViewerTransport,
    center: Pos2,
    size: f32,
    color: Color32,
) {
    let r = size * 0.38_f32;
    let stroke = Stroke::new(1.2_f32, color);
    match icon {
        ViewerTransport::JumpStart => {
            icons::draw_transport_icon(painter, TransportIcon::JumpStart, center, size, color);
        }
        ViewerTransport::Stop => {
            icons::draw_transport_icon(painter, TransportIcon::Stop, center, size, color);
        }
        ViewerTransport::Play => {
            icons::draw_transport_icon(painter, TransportIcon::Play, center, size, color);
        }
        ViewerTransport::Pause => {
            icons::draw_transport_icon(painter, TransportIcon::Pause, center, size, color);
        }
        ViewerTransport::JumpEnd => {
            icons::draw_transport_icon(painter, TransportIcon::JumpEnd, center, size, color);
        }
        ViewerTransport::StepBack => {
            painter.rect_filled(
                Rect::from_center_size(
                    Pos2::new(center.x - r * 0.85_f32, center.y),
                    Vec2::new(1.8_f32, r * 1.9_f32),
                ),
                CornerRadius::ZERO,
                color,
            );
            painter.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(center.x + r * 0.75_f32, center.y - r * 0.85_f32),
                    Pos2::new(center.x - r * 0.45_f32, center.y),
                    Pos2::new(center.x + r * 0.75_f32, center.y + r * 0.85_f32),
                ],
                color,
                Stroke::NONE,
            ));
        }
        ViewerTransport::StepForward => {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(center.x - r * 0.75_f32, center.y - r * 0.85_f32),
                    Pos2::new(center.x + r * 0.45_f32, center.y),
                    Pos2::new(center.x - r * 0.75_f32, center.y + r * 0.85_f32),
                ],
                color,
                Stroke::NONE,
            ));
            painter.rect_filled(
                Rect::from_center_size(
                    Pos2::new(center.x + r * 0.85_f32, center.y),
                    Vec2::new(1.8_f32, r * 1.9_f32),
                ),
                CornerRadius::ZERO,
                color,
            );
        }
        ViewerTransport::Loop => {
            let rect = Rect::from_center_size(center, Vec2::new(r * 2.25_f32, r * 1.35_f32));
            painter.rect_stroke(rect, CornerRadius::same(3), stroke, StrokeKind::Inside);
            painter.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(center.x + r * 0.75_f32, rect.top() - r * 0.25_f32),
                    Pos2::new(center.x + r * 0.3_f32, rect.top() + r * 0.02_f32),
                    Pos2::new(center.x + r * 0.78_f32, rect.top() + r * 0.32_f32),
                ],
                color,
                Stroke::NONE,
            ));
        }
        ViewerTransport::MarkIn => {
            let top = center.y - r * 0.88_f32;
            let bottom = center.y + r * 0.88_f32;
            let x = center.x - r * 0.22_f32;
            painter.line_segment(
                [
                    Pos2::new(x - r * 0.18_f32, top),
                    Pos2::new(x + r * 0.55_f32, top),
                ],
                stroke,
            );
            painter.line_segment([Pos2::new(x, top), Pos2::new(x, bottom)], stroke);
            painter.line_segment(
                [
                    Pos2::new(x - r * 0.18_f32, bottom),
                    Pos2::new(x + r * 0.55_f32, bottom),
                ],
                stroke,
            );
            painter.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(center.x + r * 0.25_f32, center.y),
                    Pos2::new(center.x + r * 0.85_f32, center.y - r * 0.45_f32),
                    Pos2::new(center.x + r * 0.85_f32, center.y + r * 0.45_f32),
                ],
                color,
                Stroke::NONE,
            ));
        }
        ViewerTransport::MarkOut => {
            let top = center.y - r * 0.88_f32;
            let bottom = center.y + r * 0.88_f32;
            let x = center.x + r * 0.22_f32;
            painter.line_segment(
                [
                    Pos2::new(x - r * 0.55_f32, top),
                    Pos2::new(x + r * 0.18_f32, top),
                ],
                stroke,
            );
            painter.line_segment([Pos2::new(x, top), Pos2::new(x, bottom)], stroke);
            painter.line_segment(
                [
                    Pos2::new(x - r * 0.55_f32, bottom),
                    Pos2::new(x + r * 0.18_f32, bottom),
                ],
                stroke,
            );
            painter.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(center.x - r * 0.25_f32, center.y),
                    Pos2::new(center.x - r * 0.85_f32, center.y - r * 0.45_f32),
                    Pos2::new(center.x - r * 0.85_f32, center.y + r * 0.45_f32),
                ],
                color,
                Stroke::NONE,
            ));
        }
    }
}

fn viewer_transport_button(
    ui: &mut egui::Ui,
    icon: ViewerTransport,
    tooltip: &str,
    active: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(24.0_f32, 21.0_f32), Sense::click());
    let resp = resp.on_hover_text(tooltip);
    let hovered = resp.hovered();
    let active_col = match icon {
        ViewerTransport::Loop | ViewerTransport::MarkIn | ViewerTransport::MarkOut => {
            theme::ACCENT_AMBER
        }
        _ => theme::ACCENT_GREEN,
    };
    let fill = if active || hovered {
        theme::BG_PANEL_RAISED
    } else {
        theme::BG_BAR
    };
    let border = if active {
        theme::ACCENT_RED
    } else if hovered {
        theme::BORDER_STRONG
    } else {
        theme::BORDER
    };
    let color = if active {
        active_col
    } else if hovered {
        theme::TEXT_PRIMARY
    } else {
        theme::TEXT_SECONDARY
    };
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::same(2), fill);
    p.rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    draw_viewer_transport_icon(&p, icon, rect.center(), 12.0_f32, color);
    if active {
        p.line_segment(
            [
                Pos2::new(rect.left() + 2.0_f32, rect.bottom()),
                Pos2::new(rect.right() - 2.0_f32, rect.bottom()),
            ],
            Stroke::new(1.5_f32, active_col),
        );
    }
    resp
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditToolIcon {
    Select,
    Blade,
    Split,
    Lift,
    Ripple,
    Snap,
    Link,
    Marker,
    MarkIn,
    MarkOut,
    ClearMarks,
    AddVideo,
    AddAudio,
}

fn draw_edit_tool_icon(painter: &egui::Painter, icon: EditToolIcon, c: Pos2, color: Color32) {
    let s = Stroke::new(1.25_f32, color);
    match icon {
        EditToolIcon::Select => {
            // Crisp selection cursor arrow
            painter.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - 4.0_f32, c.y - 5.5_f32),
                    Pos2::new(c.x + 4.2_f32, c.y + 1.0_f32),
                    Pos2::new(c.x + 0.5_f32, c.y + 1.6_f32),
                    Pos2::new(c.x + 2.4_f32, c.y + 5.2_f32),
                    Pos2::new(c.x + 0.6_f32, c.y + 5.9_f32),
                    Pos2::new(c.x - 1.3_f32, c.y + 2.3_f32),
                    Pos2::new(c.x - 4.0_f32, c.y + 4.8_f32),
                ],
                color,
                Stroke::NONE,
            ));
        }
        EditToolIcon::Blade => {
            // Razor blade rectangle with angled cut slot
            let body = Rect::from_center_size(c, Vec2::new(12.0_f32, 6.5_f32));
            painter.rect_stroke(body, CornerRadius::same(1), s, StrokeKind::Inside);
            painter.line_segment(
                [Pos2::new(c.x - 3.5_f32, c.y), Pos2::new(c.x + 3.5_f32, c.y)],
                s,
            );
            painter.line_segment(
                [Pos2::new(c.x, c.y - 5.5_f32), Pos2::new(c.x, c.y + 5.5_f32)],
                Stroke::new(1.1_f32, theme::ACCENT_RED),
            );
        }
        EditToolIcon::Split => {
            painter.line_segment(
                [Pos2::new(c.x, c.y - 6.0_f32), Pos2::new(c.x, c.y + 6.0_f32)],
                Stroke::new(1.4_f32, theme::ACCENT_RED),
            );
            painter.line_segment(
                [
                    Pos2::new(c.x - 5.0_f32, c.y - 3.0_f32),
                    Pos2::new(c.x - 2.0_f32, c.y),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + 5.0_f32, c.y - 3.0_f32),
                    Pos2::new(c.x + 2.0_f32, c.y),
                ],
                s,
            );
        }
        EditToolIcon::Lift => {
            // Leave gap: two side clips + upward arrow
            painter.rect_filled(
                Rect::from_min_size(
                    Pos2::new(c.x - 6.5_f32, c.y + 0.5_f32),
                    Vec2::new(3.5_f32, 5.0_f32),
                ),
                CornerRadius::same(1),
                color.gamma_multiply(0.6_f32),
            );
            painter.rect_filled(
                Rect::from_min_size(
                    Pos2::new(c.x + 3.0_f32, c.y + 0.5_f32),
                    Vec2::new(3.5_f32, 5.0_f32),
                ),
                CornerRadius::same(1),
                color.gamma_multiply(0.6_f32),
            );
            painter.line_segment(
                [Pos2::new(c.x, c.y + 4.0_f32), Pos2::new(c.x, c.y - 4.5_f32)],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x - 2.5_f32, c.y - 2.0_f32),
                    Pos2::new(c.x, c.y - 4.5_f32),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + 2.5_f32, c.y - 2.0_f32),
                    Pos2::new(c.x, c.y - 4.5_f32),
                ],
                s,
            );
        }
        EditToolIcon::Ripple => {
            // Ripple close: inward arrows pinching gap
            painter.line_segment(
                [Pos2::new(c.x, c.y - 5.5_f32), Pos2::new(c.x, c.y + 5.5_f32)],
                Stroke::new(1.1_f32, theme::ACCENT_AMBER),
            );
            painter.line_segment(
                [Pos2::new(c.x - 6.0_f32, c.y), Pos2::new(c.x - 1.8_f32, c.y)],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x - 3.6_f32, c.y - 2.2_f32),
                    Pos2::new(c.x - 1.8_f32, c.y),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x - 3.6_f32, c.y + 2.2_f32),
                    Pos2::new(c.x - 1.8_f32, c.y),
                ],
                s,
            );
            painter.line_segment(
                [Pos2::new(c.x + 6.0_f32, c.y), Pos2::new(c.x + 1.8_f32, c.y)],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + 3.6_f32, c.y - 2.2_f32),
                    Pos2::new(c.x + 1.8_f32, c.y),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + 3.6_f32, c.y + 2.2_f32),
                    Pos2::new(c.x + 1.8_f32, c.y),
                ],
                s,
            );
        }
        EditToolIcon::Snap => {
            // Horseshoe magnet
            let top = c.y - 4.5_f32;
            let bot = c.y + 4.0_f32;
            painter.line_segment(
                [Pos2::new(c.x - 4.0_f32, top), Pos2::new(c.x - 4.0_f32, bot)],
                Stroke::new(1.8_f32, color),
            );
            painter.line_segment(
                [Pos2::new(c.x + 4.0_f32, top), Pos2::new(c.x + 4.0_f32, bot)],
                Stroke::new(1.8_f32, color),
            );
            painter.line_segment(
                [Pos2::new(c.x - 4.0_f32, bot), Pos2::new(c.x + 4.0_f32, bot)],
                Stroke::new(1.8_f32, color),
            );
            painter.line_segment(
                [
                    Pos2::new(c.x - 4.0_f32, top),
                    Pos2::new(c.x - 4.0_f32, top + 2.4_f32),
                ],
                Stroke::new(2.0_f32, theme::ACCENT_CYAN),
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + 4.0_f32, top),
                    Pos2::new(c.x + 4.0_f32, top + 2.4_f32),
                ],
                Stroke::new(2.0_f32, theme::ACCENT_CYAN),
            );
        }
        EditToolIcon::Link => {
            icons::draw_badge_link(painter, c, 12.5_f32, color);
        }
        EditToolIcon::Marker => {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - 3.8_f32, c.y - 5.0_f32),
                    Pos2::new(c.x + 3.8_f32, c.y - 5.0_f32),
                    Pos2::new(c.x + 3.8_f32, c.y + 1.0_f32),
                    Pos2::new(c.x, c.y + 5.8_f32),
                    Pos2::new(c.x - 3.8_f32, c.y + 1.0_f32),
                ],
                theme::ACCENT_CYAN,
                Stroke::NONE,
            ));
        }
        EditToolIcon::MarkIn => {
            draw_viewer_transport_icon(painter, ViewerTransport::MarkIn, c, 12.0_f32, color);
        }
        EditToolIcon::MarkOut => {
            draw_viewer_transport_icon(painter, ViewerTransport::MarkOut, c, 12.0_f32, color);
        }
        EditToolIcon::ClearMarks => {
            let box_r = Rect::from_center_size(c, Vec2::new(10.5_f32, 8.5_f32));
            painter.line_segment([box_r.left_top(), box_r.left_bottom()], s);
            painter.line_segment([box_r.right_top(), box_r.right_bottom()], s);
            painter.line_segment(
                [
                    Pos2::new(c.x - 2.6_f32, c.y - 2.6_f32),
                    Pos2::new(c.x + 2.6_f32, c.y + 2.6_f32),
                ],
                Stroke::new(1.2_f32, theme::ACCENT_RED),
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + 2.6_f32, c.y - 2.6_f32),
                    Pos2::new(c.x - 2.6_f32, c.y + 2.6_f32),
                ],
                Stroke::new(1.2_f32, theme::ACCENT_RED),
            );
        }
        EditToolIcon::AddVideo => {
            let box_r =
                Rect::from_center_size(Pos2::new(c.x - 1.5_f32, c.y), Vec2::new(9.5_f32, 7.5_f32));
            painter.rect_stroke(
                box_r,
                CornerRadius::same(1),
                Stroke::new(1.15_f32, theme::CLIP_VIDEO_BLUE),
                StrokeKind::Inside,
            );
            painter.text(
                box_r.center(),
                Align2::CENTER_CENTER,
                "V",
                FontId::monospace(6.8_f32),
                theme::CLIP_VIDEO_BLUE,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + 5.0_f32, c.y - 5.0_f32),
                    Pos2::new(c.x + 5.0_f32, c.y - 1.0_f32),
                ],
                Stroke::new(1.2_f32, color),
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + 3.0_f32, c.y - 3.0_f32),
                    Pos2::new(c.x + 7.0_f32, c.y - 3.0_f32),
                ],
                Stroke::new(1.2_f32, color),
            );
        }
        EditToolIcon::AddAudio => {
            let box_r =
                Rect::from_center_size(Pos2::new(c.x - 1.5_f32, c.y), Vec2::new(9.5_f32, 7.5_f32));
            painter.rect_stroke(
                box_r,
                CornerRadius::same(1),
                Stroke::new(1.15_f32, theme::ACCENT_GREEN),
                StrokeKind::Inside,
            );
            painter.text(
                box_r.center(),
                Align2::CENTER_CENTER,
                "A",
                FontId::monospace(6.8_f32),
                theme::ACCENT_GREEN,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + 5.0_f32, c.y - 5.0_f32),
                    Pos2::new(c.x + 5.0_f32, c.y - 1.0_f32),
                ],
                Stroke::new(1.2_f32, color),
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + 3.0_f32, c.y - 3.0_f32),
                    Pos2::new(c.x + 7.0_f32, c.y - 3.0_f32),
                ],
                Stroke::new(1.2_f32, color),
            );
        }
    }
}

fn edit_icon_button(
    ui: &mut egui::Ui,
    icon: EditToolIcon,
    active: bool,
    tooltip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(24.0_f32, 20.0_f32), Sense::click());
    let resp = resp.on_hover_text(tooltip);
    let hovered = resp.hovered();
    let fill = if active || hovered {
        theme::BG_PANEL_RAISED
    } else {
        Color32::TRANSPARENT
    };
    let border = if active {
        theme::ACCENT_RED
    } else if hovered {
        theme::BORDER_STRONG
    } else {
        Color32::TRANSPARENT
    };
    let color = if active {
        Color32::WHITE
    } else if hovered {
        theme::TEXT_PRIMARY
    } else {
        theme::TEXT_SECONDARY
    };
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::same(3), fill);
    if border != Color32::TRANSPARENT {
        p.rect_stroke(
            rect,
            CornerRadius::same(3),
            Stroke::new(0.9_f32, border),
            StrokeKind::Inside,
        );
    }
    draw_edit_tool_icon(&p, icon, rect.center(), color);
    if active {
        p.line_segment(
            [
                Pos2::new(rect.left() + 3.0_f32, rect.bottom() - 0.5_f32),
                Pos2::new(rect.right() - 3.0_f32, rect.bottom() - 0.5_f32),
            ],
            Stroke::new(1.6_f32, theme::ACCENT_RED),
        );
    }
    resp
}

fn compact_button(ui: &mut egui::Ui, label: &str, tooltip: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            egui::RichText::new(label)
                .monospace()
                .size(FONT_META)
                .color(theme::TEXT_SECONDARY),
        )
        .fill(theme::BG_PANEL)
        .stroke(Stroke::new(1.0_f32, theme::BORDER_STRONG))
        .corner_radius(CornerRadius::same(2)),
    )
    .on_hover_text(tooltip)
}

fn param_row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(label)
                .size(FONT_META)
                .color(theme::TEXT_MUTED),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(value)
                        .monospace()
                        .size(FONT_META)
                        .color(theme::TEXT_PRIMARY),
                )
                .truncate(),
            );
        });
    });
}

/// Interactive round dot control used by track headers and the mixer.
fn round_dot_control(
    ui: &mut egui::Ui,
    id: egui::Id,
    hit_rect: Rect,
    active: bool,
    color: Color32,
    radius: f32,
    tooltip: &str,
) -> egui::Response {
    let resp = ui
        .interact(hit_rect, id, Sense::click())
        .on_hover_text(tooltip);
    let p = ui.painter();
    let c = hit_rect.center();
    if active {
        p.circle_filled(c, radius, color);
        p.circle_stroke(
            c,
            radius,
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 70)),
        );
    } else {
        p.circle_filled(c, radius, theme::BG_PANEL_RAISED);
        p.circle_stroke(
            c,
            radius,
            Stroke::new(
                1.0_f32,
                if resp.hovered() {
                    theme::TEXT_SECONDARY
                } else {
                    theme::BORDER_STRONG
                },
            ),
        );
    }
    if resp.hovered() {
        p.circle_stroke(
            c,
            radius + 1.5_f32,
            Stroke::new(0.8_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 45)),
        );
    }
    resp
}

fn mixer_dot_toggle(
    ui: &mut egui::Ui,
    id: egui::Id,
    active: bool,
    color: Color32,
    tooltip: &str,
) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(16.0_f32, 16.0_f32), Sense::hover());
    round_dot_control(ui, id, rect, active, color, 4.2_f32, tooltip)
}
