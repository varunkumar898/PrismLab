//! Sacred-timeline-style read-only Branch page.
//!
//! Displays `Main` as a smooth horizontal line with curved version branches splitting
//! and rejoining, commit dots, lazy thumbnail capsule slots (with waveform fallback for
//! audio-only branches), a filterable change table, and a thin bottom menu strip.

use crate::theme::{
    ACCENT_AMBER, ACCENT_BLUE, ACCENT_CYAN, ACCENT_GREEN, ACCENT_ORANGE, BG_BAR, BG_CANVAS,
    BG_HEADER, BG_PANEL, BG_PANEL_RAISED, BG_TAB_ACTIVE, BG_VIEWER, BORDER, BORDER_STRONG,
    TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, FontId, Pos2, Rect, RichText, ScrollArea,
    Sense, Shape, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2,
    epaint::{CubicBezierShape, PathShape},
};
use nle_core::{EditorEngine, EditorSnapshot};

/// Read-only action returned by `draw_branch_page`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchAction {
    OpenVersion(String),
    StartNewVersion(String),
    MergeInto {
        source_id: String,
        target_id: String,
    },
    CopySummary(String),
}

/// A single version dot on the branch timeline.
#[derive(Debug, Clone)]
pub struct BranchNode {
    pub id: String,
    pub lane_id: String,
    pub x_index: f32,
    pub title: String,
    pub date: String,
    pub time: String,
    pub location: String,
    pub summary: String,
    pub is_audio_only: bool,
    pub thumbnail_ready: bool,
    pub merged_to: Option<String>,
    pub merged_badge: bool,
}

/// A horizontal lane on the branch timeline (`Main` or a curved branch).
#[derive(Debug, Clone)]
pub struct BranchLane {
    pub id: String,
    pub label: String,
    pub is_main: bool,
    pub parent_lane_id: Option<String>,
    pub split_at_x: f32,
    pub rejoin_at_x: Option<f32>,
    pub row_offset: i32,
    pub is_audio_only: bool,
}

/// A row in the lower change history table.
#[derive(Debug, Clone)]
pub struct ChangeRow {
    pub number: usize,
    pub node_id: String,
    pub date: String,
    pub time: String,
    pub location: String,
    pub summary: String,
}

/// Persistent UI state for the read-only Branch page.
pub struct BranchPageState {
    pub lanes: Vec<BranchLane>,
    pub nodes: Vec<BranchNode>,
    pub changes: Vec<ChangeRow>,
    pub selected_node_id: Option<String>,
    pub selected_change_index: Option<usize>,
    pub filter_query: String,
    pub zoom: f32,
    pub scroll_x: f32,
    pub active_menu: Option<String>,
    pub status_message: String,
    book_revision: u64,
    pending_action: Option<BranchAction>,
    thumb_key: Option<(u64, i64)>,
    thumb_tex: Option<TextureHandle>,
}

impl std::fmt::Debug for BranchPageState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BranchPageState")
            .field("lanes", &self.lanes.len())
            .field("nodes", &self.nodes.len())
            .field("selected_node_id", &self.selected_node_id)
            .field("zoom", &self.zoom)
            .field("has_thumb", &self.thumb_tex.is_some())
            .finish()
    }
}

impl Default for BranchPageState {
    fn default() -> Self {
        Self::new()
    }
}

impl BranchPageState {
    /// Creates a Branch page state populated with a clean `Main` line and starter history.
    #[must_use]
    pub fn new() -> Self {
        let lanes = vec![
            BranchLane {
                id: "main".to_owned(),
                label: "Main".to_owned(),
                is_main: true,
                parent_lane_id: None,
                split_at_x: 0.0_f32,
                rejoin_at_x: None,
                row_offset: 0,
                is_audio_only: false,
            },
            BranchLane {
                id: "tighten-cuts".to_owned(),
                label: "Tighten Cuts".to_owned(),
                is_main: false,
                parent_lane_id: Some("main".to_owned()),
                split_at_x: 1.0_f32,
                rejoin_at_x: Some(3.0_f32),
                row_offset: -1,
                is_audio_only: false,
            },
            BranchLane {
                id: "audio-cleanup".to_owned(),
                label: "Audio Cleanup".to_owned(),
                is_main: false,
                parent_lane_id: Some("main".to_owned()),
                split_at_x: 2.0_f32,
                rejoin_at_x: None,
                row_offset: 1,
                is_audio_only: true,
            },
        ];

        let nodes = vec![
            BranchNode {
                id: "v-1".to_owned(),
                lane_id: "main".to_owned(),
                x_index: 0.0_f32,
                title: "Initial Assembly".to_owned(),
                date: "2027-01-01".to_owned(),
                time: "09:15".to_owned(),
                location: "Main".to_owned(),
                summary: "Saved initial timeline version".to_owned(),
                is_audio_only: false,
                thumbnail_ready: true,
                merged_to: None,
                merged_badge: false,
            },
            BranchNode {
                id: "v-2".to_owned(),
                lane_id: "main".to_owned(),
                x_index: 1.0_f32,
                title: "Rough Cut".to_owned(),
                date: "2027-01-01".to_owned(),
                time: "09:42".to_owned(),
                location: "Main".to_owned(),
                summary: "Trimmed opening slate and head handles".to_owned(),
                is_audio_only: false,
                thumbnail_ready: true,
                merged_to: None,
                merged_badge: false,
            },
            BranchNode {
                id: "v-3".to_owned(),
                lane_id: "tighten-cuts".to_owned(),
                x_index: 2.0_f32,
                title: "Pace Pass".to_owned(),
                date: "2027-01-01".to_owned(),
                time: "10:05".to_owned(),
                location: "Tighten Cuts".to_owned(),
                summary: "Removed long pauses between interview answers".to_owned(),
                is_audio_only: false,
                thumbnail_ready: false,
                merged_to: Some("main".to_owned()),
                merged_badge: false,
            },
            BranchNode {
                id: "v-4".to_owned(),
                lane_id: "main".to_owned(),
                x_index: 3.0_f32,
                title: "Combined Cut".to_owned(),
                date: "2027-01-01".to_owned(),
                time: "10:18".to_owned(),
                location: "Main".to_owned(),
                summary: "Combined Tighten Cuts into Main".to_owned(),
                is_audio_only: false,
                thumbnail_ready: true,
                merged_to: None,
                merged_badge: false,
            },
            BranchNode {
                id: "v-5".to_owned(),
                lane_id: "audio-cleanup".to_owned(),
                x_index: 3.2_f32,
                title: "Dialogue Level".to_owned(),
                date: "2027-01-01".to_owned(),
                time: "10:24".to_owned(),
                location: "Audio Cleanup".to_owned(),
                summary: "Reduced background hum on Track A1".to_owned(),
                is_audio_only: true,
                thumbnail_ready: false,
                merged_to: None,
                merged_badge: false,
            },
            BranchNode {
                id: "v-6".to_owned(),
                lane_id: "main".to_owned(),
                x_index: 4.0_f32,
                title: "Review Ready".to_owned(),
                date: "2027-01-01".to_owned(),
                time: "10:40".to_owned(),
                location: "Main".to_owned(),
                summary: "Saved clean review version".to_owned(),
                is_audio_only: false,
                thumbnail_ready: true,
                merged_to: None,
                merged_badge: false,
            },
        ];

        let changes = nodes
            .iter()
            .enumerate()
            .map(|(idx, node)| ChangeRow {
                number: idx + 1,
                node_id: node.id.clone(),
                date: node.date.clone(),
                time: node.time.clone(),
                location: node.location.clone(),
                summary: node.summary.clone(),
            })
            .collect();

        Self {
            lanes,
            nodes,
            changes,
            selected_node_id: Some("v-6".to_owned()),
            selected_change_index: Some(5),
            filter_query: String::new(),
            zoom: 1.0_f32,
            scroll_x: 0.0_f32,
            active_menu: None,
            status_message:
                "Versions are host-isolated. Select a version to open, start a new version, or merge.".to_owned(),
            book_revision: 0,
            pending_action: None,
            thumb_key: None,
            thumb_tex: None,
        }
    }

    /// Rebuilds the visible version graph from the live host-isolated version book.
    pub fn sync_from_book(&mut self, book: &crate::versions::VersionBook) {
        if self.book_revision == book.revision && !self.nodes.is_empty() {
            return;
        }
        let mut lanes: Vec<BranchLane> = Vec::with_capacity(book.versions.len());
        let mut node_positions: std::collections::BTreeMap<String, f32> =
            std::collections::BTreeMap::new();
        let mut non_main_ord = 0_i32;
        for (idx, version) in book.versions.iter().enumerate() {
            let x_index = (idx as f32) + 1.0_f32;
            node_positions.insert(version.id.clone(), x_index);
        }
        for (idx, version) in book.versions.iter().enumerate() {
            let x_index = (idx as f32) + 1.0_f32;
            let is_audio_only = !version.timeline.tracks.is_empty()
                && version
                    .timeline
                    .tracks
                    .iter()
                    .all(|t| t.kind == nle_core::TrackKind::Audio);
            let parent_lane_id = version.parent_commit.as_deref().and_then(|pid| {
                book.versions
                    .iter()
                    .find(|v| v.commit_id == pid)
                    .map(|v| v.id.clone())
            });
            let split_at_x = parent_lane_id
                .as_deref()
                .and_then(|pid| node_positions.get(pid).copied())
                .unwrap_or(0.0_f32);
            let rejoin_at_x = version
                .merged_into
                .as_deref()
                .and_then(|tid| node_positions.get(tid).copied());
            let row_offset = if version.is_main {
                0
            } else {
                non_main_ord += 1;
                if non_main_ord % 2 == 1 {
                    -((non_main_ord + 1) / 2)
                } else {
                    non_main_ord / 2
                }
            };
            lanes.push(BranchLane {
                id: version.id.clone(),
                label: version.label.clone(),
                is_main: version.is_main,
                parent_lane_id,
                split_at_x,
                rejoin_at_x,
                row_offset,
                is_audio_only,
            });
            let _ = x_index;
        }
        let mut nodes = Vec::with_capacity(book.versions.len());
        let mut changes = Vec::with_capacity(book.versions.len());
        for (idx, version) in book.versions.iter().enumerate() {
            let (date, time) = crate::versions::format_unix_utc(version.created_at);
            let owner = version.owner.as_deref().unwrap_or(version.host_id.as_str());
            let summary = format!(
                "{} @ {} - {} track / {} clip edit(s) - commit {}",
                owner,
                version.host_id,
                version.modified_tracks,
                version.modified_clips,
                crate::versions::short_commit(&version.commit_id)
            );
            let is_audio_only = !version.timeline.tracks.is_empty()
                && version
                    .timeline
                    .tracks
                    .iter()
                    .all(|t| t.kind == nle_core::TrackKind::Audio);
            nodes.push(BranchNode {
                id: version.id.clone(),
                lane_id: version.id.clone(),
                x_index: (idx as f32) + 1.0_f32,
                title: version.label.clone(),
                date: date.clone(),
                time: time.clone(),
                location: version.label.clone(),
                summary: summary.clone(),
                is_audio_only,
                thumbnail_ready: !is_audio_only,
                merged_to: version.merged_into.clone(),
                merged_badge: version.merged || version.merged_into.is_some(),
            });
            changes.push(ChangeRow {
                number: idx + 1,
                node_id: version.id.clone(),
                date,
                time,
                location: version.label.clone(),
                summary,
            });
        }
        self.lanes = lanes;
        self.nodes = nodes;
        self.changes = changes;
        if !self
            .selected_node_id
            .as_deref()
            .is_some_and(|id| self.nodes.iter().any(|n| n.id == id))
        {
            self.selected_node_id = Some(book.active_id.clone());
            self.selected_change_index = self
                .changes
                .iter()
                .position(|c| c.node_id == book.active_id);
        }
        self.book_revision = book.revision;
    }

    fn selected_node(&self) -> Option<&BranchNode> {
        let id = self.selected_node_id.as_deref()?;
        self.nodes.iter().find(|n| n.id == id)
    }

    fn lane_by_id(&self, id: &str) -> Option<&BranchLane> {
        self.lanes.iter().find(|l| l.id == id)
    }
}

fn lane_color(lane: &BranchLane) -> Color32 {
    if lane.is_main {
        ACCENT_CYAN
    } else if lane.is_audio_only {
        ACCENT_GREEN
    } else if lane.row_offset < 0 {
        ACCENT_AMBER
    } else {
        ACCENT_BLUE
    }
}

/// Draws the Versions page with host-isolated version lanes and change summaries.
///
/// `Open Version`, `Start New Version`, `Merge Into...`, and `Copy Summary` trigger returned actions.
pub fn draw_branch_page(
    ui: &mut Ui,
    engine: &mut EditorEngine,
    state: &mut BranchPageState,
    snap: &EditorSnapshot,
    book: &crate::versions::VersionBook,
) -> Option<BranchAction> {
    state.sync_from_book(book);
    state.pending_action = None;
    let mut action: Option<BranchAction> = None;

    // Lazily refresh the shared 160x90 video thumbnail texture only when revision or playhead changes.
    let key = (snap.revision, snap.project.timeline.playhead_frame);
    if state.thumb_key != Some(key) || state.thumb_tex.is_none() {
        let img = engine.preview_frame(160, 90);
        let expected = (img.width as usize)
            .saturating_mul(img.height as usize)
            .saturating_mul(4);
        if img.width > 0 && img.height > 0 && img.data.len() >= expected {
            let color = ColorImage::from_rgba_unmultiplied(
                [img.width as usize, img.height as usize],
                &img.data[..expected],
            );
            match &mut state.thumb_tex {
                Some(tex) => tex.set(color, TextureOptions::LINEAR),
                None => {
                    state.thumb_tex = Some(ui.ctx().load_texture(
                        "branch_node_thumb",
                        color,
                        TextureOptions::LINEAR,
                    ));
                }
            }
            state.thumb_key = Some(key);
        }
    }

    // Top read-only header bar
    egui::Frame::NONE
        .fill(BG_HEADER)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Versions")
                        .strong()
                        .size(13.0_f32)
                        .color(TEXT_PRIMARY),
                );
                ui.separator();
                ui.label(
                    RichText::new(&snap.project.name)
                        .size(11.0_f32)
                        .color(TEXT_SECONDARY),
                );

                ui.separator();
                if ui.small_button("-").on_hover_text("Zoom out").clicked() {
                    state.zoom = (state.zoom - 0.15_f32).clamp(0.55_f32, 2.4_f32);
                }
                ui.label(
                    RichText::new(format!("{:.0}%", state.zoom * 100.0_f32))
                        .monospace()
                        .size(10.5_f32)
                        .color(TEXT_SECONDARY),
                );
                if ui.small_button("+").on_hover_text("Zoom in").clicked() {
                    state.zoom = (state.zoom + 0.15_f32).clamp(0.55_f32, 2.4_f32);
                }
                if ui.small_button("Fit").on_hover_text("Reset zoom").clicked() {
                    state.zoom = 1.0_f32;
                    state.scroll_x = 0.0_f32;
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let selected_id = state.selected_node_id.clone();
                    let selected_location = state
                        .selected_node()
                        .map(|n| n.location.clone())
                        .unwrap_or_else(|| "Main".to_owned());

                    let start_enabled = selected_id.is_some();
                    if ui
                        .add_enabled(start_enabled, egui::Button::new("Start New Version"))
                        .on_hover_text("Start a new isolated version from the selected version")
                        .clicked()
                        && let Some(id) = selected_id.clone()
                    {
                        state.status_message = format!("Starting a new version from {id}");
                        action = Some(BranchAction::StartNewVersion(id));
                    }

                    if ui
                        .add_enabled(start_enabled, egui::Button::new("Open Version"))
                        .on_hover_text("Open the selected version in Pixel Lab")
                        .clicked()
                        && let Some(id) = selected_id.clone()
                    {
                        state.status_message = format!("Opening {selected_location}");
                        action = Some(BranchAction::OpenVersion(id));
                    }
                });
            });
        });

    let avail_h = ui.available_height().max(320.0_f32);
    let menu_h = 24.0_f32;
    let body_h = (avail_h - menu_h).max(260.0_f32);
    let graph_h = (body_h * 0.54_f32).clamp(210.0_f32, 390.0_f32);
    let table_h = (body_h - graph_h - 6.0_f32).max(120.0_f32);

    // Top band: horizontal Main line + curved branch lanes + lazy thumbnail capsules
    egui::Frame::NONE
        .fill(BG_VIEWER)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .show(ui, |ui| {
            ui.set_min_height(graph_h);
            ui.set_max_height(graph_h);
            draw_branch_graph(ui, state, graph_h);
        });
    if let Some(pending) = state.pending_action.take() {
        action = Some(pending);
    }

    ui.add_space(3.0_f32);

    // Lower band: clean change table
    egui::Frame::NONE
        .fill(BG_PANEL)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_min_height(table_h);
            ui.set_max_height(table_h);
            if let Some(copy_act) = draw_change_table(ui, state) {
                action = Some(copy_act);
            }
        });

    // Bottom thin menu strip + empty logo slot
    draw_bottom_menu_strip(ui, state, menu_h);

    action
}

fn draw_branch_graph(ui: &mut Ui, state: &mut BranchPageState, height: f32) {
    let spacing_x = 175.0_f32 * state.zoom;
    let lane_step_y = 92.0_f32;
    let max_x_index = state
        .nodes
        .iter()
        .map(|n| n.x_index)
        .fold(4.0_f32, f32::max);
    let pad_left = 108.0_f32;
    let pad_right = 140.0_f32;
    let canvas_w = (pad_left + max_x_index * spacing_x + pad_right).max(ui.available_width());
    let canvas_h = (height - 14.0_f32).max(240.0_f32);

    let scroll_out = ScrollArea::horizontal()
        .id_salt("branch_graph_scroll")
        .horizontal_scroll_offset(state.scroll_x)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let (rect, response) =
                ui.allocate_exact_size(Vec2::new(canvas_w, canvas_h), Sense::hover());
            let painter = ui.painter_at(rect);

            // Subtle vertical grid lines for time order
            let grid_count = max_x_index.ceil() as i32 + 1;
            for i in 0..grid_count {
                let x = rect.left() + pad_left + i as f32 * spacing_x;
                painter.line_segment(
                    [
                        Pos2::new(x, rect.top() + 8.0_f32),
                        Pos2::new(x, rect.bottom() - 8.0_f32),
                    ],
                    Stroke::new(1.0_f32, BG_CANVAS),
                );
            }

            let main_y = rect.center().y;
            let node_x = |x_idx: f32| rect.left() + pad_left + x_idx * spacing_x;
            let lane_y = |row_offset: i32| main_y + row_offset as f32 * lane_step_y;

            // Draw Main horizontal line first
            let main_end_x = rect.right() - 48.0_f32;
            painter.line_segment(
                [
                    Pos2::new(rect.left() + 62.0_f32, main_y),
                    Pos2::new(main_end_x, main_y),
                ],
                Stroke::new(3.0_f32, ACCENT_CYAN),
            );
            painter.text(
                Pos2::new(rect.left() + 14.0_f32, main_y),
                Align2::LEFT_CENTER,
                "Main",
                FontId::proportional(11.5_f32),
                TEXT_PRIMARY,
            );

            // Draw curved branch lanes splitting/rejoining
            for lane in &state.lanes {
                if lane.is_main {
                    continue;
                }
                let col = lane_color(lane);
                let y = lane_y(lane.row_offset);
                let parent_y = lane
                    .parent_lane_id
                    .as_deref()
                    .and_then(|pid| state.lane_by_id(pid))
                    .map_or(main_y, |p| lane_y(p.row_offset));

                let split_x = node_x(lane.split_at_x);
                let curve_len = (spacing_x * 0.52_f32).clamp(36.0_f32, 92.0_f32);
                let branch_start_x = split_x + curve_len;

                // Split bezier curve
                let split_curve = CubicBezierShape::from_points_stroke(
                    [
                        Pos2::new(split_x, parent_y),
                        Pos2::new(split_x + curve_len * 0.55_f32, parent_y),
                        Pos2::new(split_x + curve_len * 0.45_f32, y),
                        Pos2::new(branch_start_x, y),
                    ],
                    false,
                    Color32::TRANSPARENT,
                    Stroke::new(2.0_f32, col),
                );
                painter.add(Shape::CubicBezier(split_curve));

                let branch_end_x = if let Some(rejoin_idx) = lane.rejoin_at_x {
                    let rejoin_x = node_x(rejoin_idx);
                    let line_end = (rejoin_x - curve_len).max(branch_start_x + 12.0_f32);
                    let rejoin_curve = CubicBezierShape::from_points_stroke(
                        [
                            Pos2::new(line_end, y),
                            Pos2::new(line_end + curve_len * 0.55_f32, y),
                            Pos2::new(rejoin_x - curve_len * 0.45_f32, parent_y),
                            Pos2::new(rejoin_x, parent_y),
                        ],
                        false,
                        Color32::TRANSPARENT,
                        Stroke::new(2.0_f32, col),
                    );
                    painter.add(Shape::CubicBezier(rejoin_curve));
                    line_end
                } else {
                    let max_lane_node = state
                        .nodes
                        .iter()
                        .filter(|n| n.lane_id == lane.id)
                        .map(|n| n.x_index)
                        .fold(lane.split_at_x + 1.0_f32, f32::max);
                    node_x(max_lane_node) + 64.0_f32
                };

                painter.line_segment(
                    [Pos2::new(branch_start_x, y), Pos2::new(branch_end_x, y)],
                    Stroke::new(2.0_f32, col),
                );
                painter.text(
                    Pos2::new(branch_start_x + 2.0_f32, y - 14.0_f32),
                    Align2::LEFT_CENTER,
                    &lane.label,
                    FontId::proportional(10.0_f32),
                    TEXT_SECONDARY,
                );
            }

            // Draw commit dots and lazy thumbnail capsule slots
            let mut clicked_node: Option<String> = None;
            for node in &state.nodes {
                let lane = state.lane_by_id(&node.lane_id);
                let row_offset = lane.map_or(0, |l| l.row_offset);
                let col = lane.map_or(ACCENT_CYAN, lane_color);
                let center = Pos2::new(node_x(node.x_index), lane_y(row_offset));
                let is_selected = state.selected_node_id.as_deref() == Some(node.id.as_str());

                // Thumbnail capsule slot above Main/upper lanes, below lower lanes
                let cap_y = if row_offset > 0 {
                    center.y + 34.0_f32
                } else {
                    center.y - 34.0_f32
                };
                let cap_rect = Rect::from_center_size(
                    Pos2::new(center.x, cap_y),
                    Vec2::new(78.0_f32, 42.0_f32),
                );
                painter.rect_filled(
                    cap_rect,
                    CornerRadius::same(7),
                    if is_selected { BG_PANEL_RAISED } else { BG_BAR },
                );

                if node.is_audio_only {
                    // Waveform fallback for audio-only branches
                    draw_mini_waveform(
                        &painter,
                        cap_rect.shrink2(Vec2::new(8.0_f32, 6.0_f32)),
                        col,
                    );
                    painter.text(
                        Pos2::new(cap_rect.left() + 6.0_f32, cap_rect.top() + 5.0_f32),
                        Align2::LEFT_TOP,
                        "AUDIO",
                        FontId::monospace(7.5_f32),
                        col,
                    );
                } else {
                    let inner = cap_rect.shrink(3.0_f32);
                    if let Some(tex) = &state.thumb_tex {
                        let tint = if is_selected {
                            Color32::WHITE
                        } else {
                            Color32::from_rgba_unmultiplied(230, 234, 240, 225)
                        };
                        painter.image(
                            tex.id(),
                            inner,
                            Rect::from_min_max(
                                Pos2::new(0.0_f32, 0.0_f32),
                                Pos2::new(1.0_f32, 1.0_f32),
                            ),
                            tint,
                        );
                    } else {
                        painter.rect_filled(inner, CornerRadius::same(4), BG_CANVAS);
                    }
                    // Subtle dark scrim at bottom for readable edit badge
                    let scrim = Rect::from_min_max(
                        Pos2::new(inner.left(), inner.bottom() - 12.0_f32),
                        inner.max,
                    );
                    painter.rect_filled(
                        scrim,
                        CornerRadius::ZERO,
                        Color32::from_rgba_unmultiplied(10, 12, 16, 185),
                    );
                    let badge = if node.merged_badge || node.merged_to.is_some() {
                        "MERGED"
                    } else if node.title.contains("Cut") || node.title.contains("Pass") {
                        "CUT"
                    } else if node.title.contains("Review") {
                        "REV"
                    } else {
                        "VID"
                    };
                    painter.text(
                        Pos2::new(inner.left() + 4.0_f32, inner.bottom() - 6.0_f32),
                        Align2::LEFT_CENTER,
                        badge,
                        FontId::monospace(7.5_f32),
                        col,
                    );
                    painter.text(
                        Pos2::new(inner.right() - 4.0_f32, inner.bottom() - 6.0_f32),
                        Align2::RIGHT_CENTER,
                        &node.time,
                        FontId::monospace(7.0_f32),
                        TEXT_PRIMARY,
                    );
                    // Mini color-dot indicating pending vs cached frame
                    painter.circle_filled(
                        Pos2::new(inner.right() - 5.0_f32, inner.top() + 5.0_f32),
                        2.5_f32,
                        if node.thumbnail_ready {
                            ACCENT_GREEN
                        } else {
                            ACCENT_AMBER
                        },
                    );
                }

                painter.rect_stroke(
                    cap_rect,
                    CornerRadius::same(7),
                    Stroke::new(
                        if is_selected { 1.6_f32 } else { 1.0_f32 },
                        if is_selected {
                            ACCENT_ORANGE
                        } else {
                            BORDER_STRONG
                        },
                    ),
                    StrokeKind::Inside,
                );

                // Commit dot
                let dot_r = if is_selected { 7.5_f32 } else { 5.5_f32 };
                painter.circle_filled(center, dot_r, col);
                if is_selected {
                    painter.circle_stroke(
                        center,
                        dot_r + 3.0_f32,
                        Stroke::new(1.5_f32, ACCENT_ORANGE),
                    );
                } else {
                    painter.circle_stroke(center, dot_r, Stroke::new(1.2_f32, BG_VIEWER));
                }

                let label_y = if row_offset > 0 {
                    cap_rect.bottom() + 9.0_f32
                } else {
                    cap_rect.top() - 9.0_f32
                };
                painter.text(
                    Pos2::new(center.x, label_y),
                    Align2::CENTER_CENTER,
                    &node.title,
                    FontId::proportional(9.5_f32),
                    if is_selected {
                        TEXT_PRIMARY
                    } else {
                        TEXT_SECONDARY
                    },
                );

                // Click target spanning dot and capsule
                let hit = Rect::from_center_size(
                    Pos2::new(center.x, (center.y + cap_y) * 0.5_f32),
                    Vec2::new(84.0_f32, 76.0_f32),
                );
                let resp = ui
                    .interact(hit, ui.id().with(("branch_node", &node.id)), Sense::click())
                    .on_hover_text(format!(
                        "{} ({} {})\n{}\n{}{}",
                        node.title,
                        node.date,
                        node.time,
                        node.location,
                        node.summary,
                        node.merged_to
                            .as_deref()
                            .map(|t| format!("\nCombined into: {t}"))
                            .unwrap_or_default()
                    ));
                if resp.clicked() {
                    clicked_node = Some(node.id.clone());
                }
                let node_id_ctx = node.id.clone();
                let node_title_ctx = node.title.clone();
                let summary_ctx = format!(
                    "{} | {} {} | {} | {}",
                    node.title, node.date, node.time, node.location, node.summary
                );
                let other_versions: Vec<(String, String)> = state
                    .lanes
                    .iter()
                    .filter(|l| l.id != node.lane_id)
                    .map(|l| (l.id.clone(), l.label.clone()))
                    .collect();
                resp.context_menu(|ui| {
                    if ui.button("Open Version").clicked() {
                        clicked_node = Some(node_id_ctx.clone());
                        state.pending_action = Some(BranchAction::OpenVersion(node_id_ctx.clone()));
                        state.status_message = format!("Opened {node_title_ctx}");
                        ui.close_menu();
                    }
                    if ui.button("Start New Version From Here").clicked() {
                        state.pending_action =
                            Some(BranchAction::StartNewVersion(node_id_ctx.clone()));
                        state.status_message =
                            format!("Starting new version from {node_title_ctx}");
                        ui.close_menu();
                    }
                    ui.menu_button("Merge Into...", |ui| {
                        for (target_id, target_label) in &other_versions {
                            if ui.button(target_label).clicked() {
                                state.pending_action = Some(BranchAction::MergeInto {
                                    source_id: node_id_ctx.clone(),
                                    target_id: target_id.clone(),
                                });
                                state.status_message =
                                    format!("Merging \"{node_title_ctx}\" into \"{target_label}\"");
                                ui.close_menu();
                            }
                        }
                    });
                    if ui.button("Copy Summary").clicked() {
                        state.pending_action = Some(BranchAction::CopySummary(summary_ctx.clone()));
                        state.status_message = "Copied version summary".to_owned();
                        ui.close_menu();
                    }
                });
            }

            if let Some(id) = clicked_node {
                state.selected_node_id = Some(id.clone());
                state.selected_change_index = state.changes.iter().position(|c| c.node_id == id);
                if let Some(node) = state.selected_node() {
                    state.status_message = format!("Selected {} ({})", node.title, node.location);
                }
            }

            // Mouse wheel horizontal zoom when holding Ctrl
            if response.hovered() && ui.input(|i| i.modifiers.ctrl) {
                let scroll_y = ui.input(|i| i.raw_scroll_delta.y);
                if scroll_y.abs() > 0.1_f32 {
                    let delta = (scroll_y * 0.002_f32).clamp(-0.2_f32, 0.2_f32);
                    state.zoom = (state.zoom + delta).clamp(0.55_f32, 2.4_f32);
                }
            }
        });

    state.scroll_x = scroll_out.state.offset.x;
}

fn draw_mini_waveform(painter: &egui::Painter, rect: Rect, color: Color32) {
    let samples = [
        0.25_f32, 0.7_f32, 0.45_f32, 0.92_f32, 0.6_f32, 0.35_f32, 0.8_f32, 0.5_f32, 0.3_f32,
    ];
    let step = rect.width() / (samples.len().saturating_sub(1).max(1) as f32);
    let mid_y = rect.center().y;
    let mut pts = Vec::with_capacity(samples.len());
    for (i, amp) in samples.iter().enumerate() {
        let sign = if i % 2 == 0 { -1.0_f32 } else { 1.0_f32 };
        let x = rect.left() + i as f32 * step;
        let y = mid_y + sign * amp * (rect.height() * 0.45_f32);
        pts.push(Pos2::new(x, y));
    }
    painter.add(Shape::Path(PathShape::line(
        pts,
        Stroke::new(1.3_f32, color),
    )));
}

fn draw_change_table(ui: &mut Ui, state: &mut BranchPageState) -> Option<BranchAction> {
    let mut action: Option<BranchAction> = None;

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Changes")
                .strong()
                .size(11.5_f32)
                .color(TEXT_PRIMARY),
        );
        ui.separator();
        ui.label(RichText::new("Filter:").size(10.5_f32).color(TEXT_MUTED));
        ui.add(
            egui::TextEdit::singleline(&mut state.filter_query)
                .desired_width(220.0_f32)
                .hint_text("Search date, location, or summary"),
        );
        if !state.filter_query.is_empty() && ui.small_button("Clear").clicked() {
            state.filter_query.clear();
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let selected_row = state
                .selected_change_index
                .and_then(|idx| state.changes.get(idx))
                .cloned();
            if ui
                .add_enabled(selected_row.is_some(), egui::Button::new("Copy Summary"))
                .on_hover_text("Copy selected version summary")
                .clicked()
                && let Some(row) = selected_row
            {
                let copied = format!(
                    "#{} | {} {} | {} | {}",
                    row.number, row.date, row.time, row.location, row.summary
                );
                ui.ctx().copy_text(copied.clone());
                state.status_message = format!("Copied version summary #{}", row.number);
                action = Some(BranchAction::CopySummary(copied));
            }
        });
    });

    ui.add_space(4.0_f32);

    let query = state.filter_query.trim().to_ascii_lowercase();
    let visible_indices: Vec<usize> = state
        .changes
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            if query.is_empty() {
                return true;
            }
            row.date.to_ascii_lowercase().contains(&query)
                || row.time.to_ascii_lowercase().contains(&query)
                || row.location.to_ascii_lowercase().contains(&query)
                || row.summary.to_ascii_lowercase().contains(&query)
                || row.number.to_string().contains(&query)
        })
        .map(|(idx, _)| idx)
        .collect();

    // Table header
    egui::Frame::NONE
        .fill(BG_HEADER)
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            ui.columns(5, |cols| {
                cols[0].label(
                    RichText::new("#")
                        .monospace()
                        .size(10.5_f32)
                        .color(TEXT_MUTED),
                );
                cols[1].label(RichText::new("Date").size(10.5_f32).color(TEXT_MUTED));
                cols[2].label(RichText::new("Time").size(10.5_f32).color(TEXT_MUTED));
                cols[3].label(RichText::new("Location").size(10.5_f32).color(TEXT_MUTED));
                cols[4].label(RichText::new("Summary").size(10.5_f32).color(TEXT_MUTED));
            });
        });

    ScrollArea::vertical()
        .id_salt("branch_changes_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for idx in visible_indices {
                let Some(row) = state.changes.get(idx).cloned() else {
                    continue;
                };
                let selected = state.selected_change_index == Some(idx);
                let fill = if selected {
                    BG_TAB_ACTIVE
                } else if idx % 2 == 0 {
                    BG_CANVAS
                } else {
                    BG_BAR
                };
                let resp = egui::Frame::NONE
                    .fill(fill)
                    .stroke(Stroke::new(
                        1.0_f32,
                        if selected { ACCENT_ORANGE } else { BORDER },
                    ))
                    .inner_margin(egui::Margin::symmetric(6, 4))
                    .show(ui, |ui| {
                        ui.columns(5, |cols| {
                            cols[0].label(
                                RichText::new(row.number.to_string())
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(TEXT_SECONDARY),
                            );
                            cols[1].label(
                                RichText::new(&row.date)
                                    .size(10.5_f32)
                                    .color(TEXT_SECONDARY),
                            );
                            cols[2].label(
                                RichText::new(&row.time)
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(TEXT_SECONDARY),
                            );
                            cols[3].label(
                                RichText::new(&row.location)
                                    .size(10.5_f32)
                                    .color(TEXT_PRIMARY),
                            );
                            cols[4].label(
                                RichText::new(&row.summary)
                                    .size(10.5_f32)
                                    .color(TEXT_PRIMARY),
                            );
                        });
                    })
                    .response;

                if resp.interact(Sense::click()).clicked() {
                    state.selected_change_index = Some(idx);
                    state.selected_node_id = Some(row.node_id.clone());
                    state.status_message =
                        format!("Selected change #{} ({})", row.number, row.location);
                }
            }
        });

    action
}

fn draw_bottom_menu_strip(ui: &mut Ui, state: &mut BranchPageState, height: f32) {
    let menus = ["File", "Edit", "View", "Mode", "Help"];
    egui::Frame::NONE
        .fill(BG_BAR)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.set_min_height(height);
            ui.horizontal(|ui| {
                for label in menus {
                    let is_active = state.active_menu.as_deref() == Some(label);
                    if ui
                        .selectable_label(is_active, RichText::new(label).size(10.5_f32))
                        .clicked()
                    {
                        state.active_menu = if is_active {
                            None
                        } else {
                            Some(label.to_owned())
                        };
                    }
                }

                ui.separator();
                ui.label(
                    RichText::new(&state.status_message)
                        .size(10.0_f32)
                        .color(TEXT_MUTED),
                );

                // Empty logo slot on the far right
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (slot_rect, _) =
                        ui.allocate_exact_size(Vec2::new(68.0_f32, 16.0_f32), Sense::hover());
                    ui.painter().rect_stroke(
                        slot_rect,
                        CornerRadius::same(2),
                        Stroke::new(1.0_f32, BORDER_STRONG),
                        StrokeKind::Inside,
                    );
                });
            });
        });
}
