//! Icon-first Pixel Lab page.
//!
//! Provides a compact branching strip, a left icon-only tools strip with tooltips,
//! a center viewer frame with transport and Frame view strip, a right collapsible
//! assistant panel, and clean dialogs for Main protection, conflicts, and provider setup.

use crate::theme::{
    ACCENT_AMBER, ACCENT_BLUE, ACCENT_CYAN, ACCENT_GREEN, ACCENT_ORANGE, ACCENT_RED, BG_BAR,
    BG_CANVAS, BG_HEADER, BG_PANEL, BG_PANEL_RAISED, BG_TAB_ACTIVE, BG_VIEWER, BORDER,
    BORDER_STRONG, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};
use nle_core::{Action, EditorEngine, EditorSnapshot, Timecode, Tool};

/// Choice presented when combining changes with overlapping edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictChoice {
    KeepMine,
    TakeTheirs,
    KeepBothAsCopies,
}

/// Prompt guarding `Main` from unintended direct edits.
#[derive(Debug, Clone, Default)]
pub struct MainProtectionPrompt {
    pub open: bool,
    pub requested_action: String,
    pub target_name: String,
}

/// Connection settings modal state for model providers.
#[derive(Debug, Clone)]
pub struct ConnectModalState {
    pub open: bool,
    pub provider: String,
    pub model_tier: String,
    pub endpoint: String,
    pub api_key_input: String,
    pub status: String,
}

impl Default for ConnectModalState {
    fn default() -> Self {
        Self {
            open: false,
            provider: "OpenRouter".to_owned(),
            model_tier: "Balanced".to_owned(),
            endpoint: String::new(),
            api_key_input: String::new(),
            status: "API keys are held in memory only and never written to run logs.".to_owned(),
        }
    }
}

/// Editing tools shown in the left icon-only strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelTool {
    Cut,
    Trim,
    Split,
    Ripple,
    Slip,
    Slide,
    Speed,
    Crop,
    Transform,
    Composite,
}

impl PixelTool {
    pub const ALL: [Self; 10] = [
        Self::Cut,
        Self::Trim,
        Self::Split,
        Self::Ripple,
        Self::Slip,
        Self::Slide,
        Self::Speed,
        Self::Crop,
        Self::Transform,
        Self::Composite,
    ];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Cut => "Cut",
            Self::Trim => "Trim",
            Self::Split => "Split",
            Self::Ripple => "Ripple",
            Self::Slip => "Slip",
            Self::Slide => "Slide",
            Self::Speed => "Speed",
            Self::Crop => "Crop",
            Self::Transform => "Transform",
            Self::Composite => "Composite",
        }
    }

    #[must_use]
    pub fn tooltip(self) -> &'static str {
        match self {
            Self::Cut => "Cut tool (B)",
            Self::Trim => "Trim clip edge",
            Self::Split => "Split clip at playhead",
            Self::Ripple => "Ripple edit",
            Self::Slip => "Slip clip source",
            Self::Slide => "Slide clip between neighbors",
            Self::Speed => "Adjust clip speed",
            Self::Crop => "Crop frame edges",
            Self::Transform => "Position, scale, and rotate",
            Self::Composite => "Layer blending and composite",
        }
    }
}

/// Runtime card displayed in the collapsible assistant panel.
#[derive(Debug, Clone)]
pub struct AgentCardState {
    pub id: String,
    pub name: String,
    pub branch_name: String,
    pub state_label: String,
    pub progress: f32,
    pub active: bool,
}

/// Chat transcript entry in the assistant panel.
#[derive(Debug, Clone)]
pub struct ChatEntry {
    pub sender: String,
    pub text: String,
}

/// Persistent UI state for the Pixel Lab page.
#[derive(Debug, Clone)]
pub struct PixelLabState {
    pub active_branch: String,
    pub saved_branches: Vec<String>,
    pub active_tool: PixelTool,
    pub frame_view_enabled: bool,
    pub assistant_open: bool,
    pub assistant_width: f32,
    pub chat_input: String,
    pub chat_history: Vec<ChatEntry>,
    pub agents: Vec<AgentCardState>,
    pub main_protection: MainProtectionPrompt,
    pub conflict_prompt_open: bool,
    pub last_conflict_choice: Option<ConflictChoice>,
    pub connect_modal: ConnectModalState,
    pub pending_open_branch_page: bool,
    pub status_message: String,
}

impl Default for PixelLabState {
    fn default() -> Self {
        Self::new()
    }
}

impl PixelLabState {
    #[must_use]
    pub fn new() -> Self {
        Self {
            active_branch: "Main".to_owned(),
            saved_branches: vec![
                "Main".to_owned(),
                "Tighten Cuts".to_owned(),
                "Audio Cleanup".to_owned(),
            ],
            active_tool: PixelTool::Cut,
            frame_view_enabled: true,
            assistant_open: true,
            assistant_width: 340.0_f32,
            chat_input: String::new(),
            chat_history: vec![ChatEntry {
                sender: "Assistant".to_owned(),
                text: "Type /connect to add a provider, /model to list video models, or /help."
                    .to_owned(),
            }],
            agents: vec![
                AgentCardState {
                    id: "agent-cuts".to_owned(),
                    name: "Cutter".to_owned(),
                    branch_name: "Tighten Cuts".to_owned(),
                    state_label: "Done".to_owned(),
                    progress: 1.0_f32,
                    active: false,
                },
                AgentCardState {
                    id: "agent-audio".to_owned(),
                    name: "Audio".to_owned(),
                    branch_name: "Audio Cleanup".to_owned(),
                    state_label: "Working".to_owned(),
                    progress: 0.62_f32,
                    active: true,
                },
            ],
            main_protection: MainProtectionPrompt::default(),
            conflict_prompt_open: false,
            last_conflict_choice: None,
            connect_modal: ConnectModalState::default(),
            pending_open_branch_page: false,
            status_message: "Ready".to_owned(),
        }
    }

    fn make_copy(&mut self, base_name: &str) {
        let next_num = self.saved_branches.len();
        let copy_name = format!("{base_name} Copy {next_num}");
        self.saved_branches.push(copy_name.clone());
        self.active_branch = copy_name.clone();
        self.status_message = format!("Working on copy: {copy_name}");
    }

    fn submit_prompt(&mut self, prompt: String) {
        let trimmed = prompt.trim();
        if trimmed.is_empty() {
            return;
        }
        self.chat_history.push(ChatEntry {
            sender: "You".to_owned(),
            text: trimmed.to_owned(),
        });
        if trimmed.eq_ignore_ascii_case("/connect") {
            self.connect_modal.open = true;
            self.chat_history.push(ChatEntry {
                sender: "Assistant".to_owned(),
                text: "Opened provider connection (OpenRouter, local LM Studio/Ollama, Custom)."
                    .to_owned(),
            });
            self.status_message = "Opened /connect".to_owned();
            return;
        }
        if trimmed.eq_ignore_ascii_case("/model") {
            let cores = std::thread::available_parallelism()
                .map(std::num::NonZeroUsize::get)
                .unwrap_or(1);
            let arch = std::env::consts::ARCH;
            self.chat_history.push(ChatEntry {
                sender: "Assistant".to_owned(),
                text: format!(
                    "Video generation models (this PC: {arch}, {cores} cores):\n\
                     - Wan 2.1 (1.3B) — 12 GB RAM / 6 GB VRAM (huggingface.co/Wan-AI/Wan2.1-T2V-1.3B)\n\
                     - LTX-Video (2B) — 16 GB RAM / 8 GB VRAM (huggingface.co/Lightricks/LTX-Video)\n\
                     - Wan 2.1 (14B) — 48 GB RAM / 24 GB VRAM (Studio/Server PC)\n\
                     - HunyuanVideo (13B) — 64 GB RAM / 24 GB VRAM (Studio/Server PC)\n\
                     - Mochi 1 Preview (10B) — 64 GB RAM / 40 GB VRAM (Server PC)"
                ),
            });
            self.status_message = "Listed video models (/model)".to_owned();
            return;
        }
        if trimmed.eq_ignore_ascii_case("/branch") {
            self.chat_history.push(ChatEntry {
                sender: "Assistant".to_owned(),
                text: format!("Active version: {}", self.active_branch),
            });
            return;
        }
        if trimmed.eq_ignore_ascii_case("/help") {
            self.chat_history.push(ChatEntry {
                sender: "Assistant".to_owned(),
                text: "Commands: /connect (provider/API key), /model (video models & fit), /branch (current version), /help."
                    .to_owned(),
            });
            return;
        }
        let branch_name = format!("Draft {}", self.saved_branches.len());
        self.saved_branches.push(branch_name.clone());
        self.agents.push(AgentCardState {
            id: format!("agent-{}", self.agents.len() + 1),
            name: "Editor".to_owned(),
            branch_name: branch_name.clone(),
            state_label: "Working".to_owned(),
            progress: 0.15_f32,
            active: true,
        });
        self.chat_history.push(ChatEntry {
            sender: "Assistant".to_owned(),
            text: format!("Started on copy \"{branch_name}\". Main is unchanged."),
        });
        self.status_message = format!("Queued on {branch_name}");
    }
}

/// Draws the icon-first Pixel Lab page.
pub fn draw_pixel_lab_page(
    ui: &mut Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    state: &mut PixelLabState,
) {
    // 1. Compact branching strip (~1 track header tall) above the workspace
    draw_branching_strip(ui, state);

    ui.add_space(2.0_f32);

    // 2. Main 3-column workspace
    let total_w = ui.available_width().max(520.0_f32);
    let total_h = ui.available_height().max(280.0_f32);
    let tool_strip_w = 38.0_f32;
    let assistant_w = if state.assistant_open {
        state.assistant_width.clamp(220.0_f32, 360.0_f32)
    } else {
        26.0_f32
    };
    let center_w = (total_w - tool_strip_w - assistant_w - 10.0_f32).max(240.0_f32);

    ui.horizontal_top(|ui| {
        // Left icon-only tools strip with tooltips
        egui::Frame::NONE
            .fill(BG_BAR)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .inner_margin(egui::Margin::symmetric(3, 4))
            .show(ui, |ui| {
                ui.set_min_width(tool_strip_w);
                ui.set_max_width(tool_strip_w);
                ui.set_min_height(total_h);
                draw_tool_strip(ui, engine, state);
            });

        // Center viewer frame + transport + Frame view strip
        egui::Frame::NONE
            .fill(BG_CANVAS)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| {
                ui.set_min_width(center_w);
                ui.set_max_width(center_w);
                ui.set_min_height(total_h);
                draw_center_viewer(ui, engine, snap, state, total_h - 12.0_f32);
            });

        // Right collapsible assistant panel
        egui::Frame::NONE
            .fill(BG_PANEL)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .inner_margin(egui::Margin::same(if state.assistant_open { 6 } else { 2 }))
            .show(ui, |ui| {
                ui.set_min_width(assistant_w);
                ui.set_max_width(assistant_w);
                ui.set_min_height(total_h);
                draw_assistant_panel(ui, state, total_h - 12.0_f32);
            });
    });

    // Modals
    draw_main_protection_modal(ui.ctx(), state);
    draw_conflict_modal(ui.ctx(), state);
    draw_connect_modal(ui.ctx(), state);
}

fn draw_branching_strip(ui: &mut Ui, state: &mut PixelLabState) {
    let is_main = state.active_branch == "Main";
    egui::Frame::NONE
        .fill(BG_HEADER)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.set_min_height(26.0_f32);
            ui.horizontal(|ui| {
                // Active version badge
                let badge_col = if is_main { ACCENT_CYAN } else { ACCENT_AMBER };
                let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(10.0_f32), Sense::hover());
                ui.painter()
                    .circle_filled(dot_rect.center(), 4.0_f32, badge_col);

                ui.label(
                    RichText::new(&state.active_branch)
                        .strong()
                        .size(11.0_f32)
                        .color(TEXT_PRIMARY),
                );

                ui.separator();

                if ui
                    .small_button("Save Version")
                    .on_hover_text("Save current state as a version")
                    .clicked()
                {
                    if is_main {
                        state.status_message = "Saved version on Main".to_owned();
                    } else {
                        state.status_message = format!("Saved version on {}", state.active_branch);
                    }
                }
                if ui
                    .small_button("Make Copy")
                    .on_hover_text("Create an editable copy")
                    .clicked()
                {
                    let base = state.active_branch.clone();
                    state.make_copy(&base);
                }
                if ui
                    .small_button("Combine")
                    .on_hover_text("Combine changes back")
                    .clicked()
                {
                    if is_main {
                        state.status_message = "Switch to a copy before combining".to_owned();
                    } else {
                        state.conflict_prompt_open = true;
                    }
                }
                if ui
                    .small_button("Go Back")
                    .on_hover_text("Return to Main")
                    .clicked()
                {
                    state.active_branch = "Main".to_owned();
                    state.status_message = "Returned to Main".to_owned();
                }
                if ui
                    .small_button("Versions")
                    .on_hover_text("Open read-only Versions map")
                    .clicked()
                {
                    state.pending_open_branch_page = true;
                    state.status_message = "Opening Versions view".to_owned();
                }
                if ui
                    .small_button("Connect")
                    .on_hover_text("Configure provider connection")
                    .clicked()
                {
                    state.connect_modal.open = true;
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(&state.status_message)
                            .size(10.0_f32)
                            .color(TEXT_MUTED),
                    );
                });
            });
        });
}

fn draw_tool_strip(ui: &mut Ui, engine: &mut EditorEngine, state: &mut PixelLabState) {
    ui.vertical_centered(|ui| {
        for tool in PixelTool::ALL {
            let selected = state.active_tool == tool;
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0_f32), Sense::click());
            let fill = if selected {
                BG_TAB_ACTIVE
            } else if resp.hovered() {
                BG_PANEL_RAISED
            } else {
                Color32::TRANSPARENT
            };
            let stroke_col = if selected {
                ACCENT_ORANGE
            } else {
                Color32::TRANSPARENT
            };
            let icon_col = if selected {
                TEXT_PRIMARY
            } else {
                TEXT_SECONDARY
            };
            ui.painter().rect_filled(rect, CornerRadius::same(3), fill);
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(3),
                Stroke::new(1.0_f32, stroke_col),
                StrokeKind::Inside,
            );
            draw_pixel_tool_icon(ui.painter(), tool, rect.center(), icon_col);

            if resp.on_hover_text(tool.tooltip()).clicked() {
                state.active_tool = tool;
                state.status_message = format!("Tool: {}", tool.label());
                match tool {
                    PixelTool::Cut => {
                        engine.apply_action(Action::SelectTool { tool: Tool::Blade });
                    }
                    PixelTool::Split => {
                        if state.active_branch == "Main" {
                            state.main_protection = MainProtectionPrompt {
                                open: true,
                                requested_action: "Split at playhead".to_owned(),
                                target_name: "Main".to_owned(),
                            };
                        } else {
                            engine.apply_action(Action::SplitAtPlayhead);
                        }
                    }
                    _ => {
                        engine.apply_action(Action::SelectTool { tool: Tool::Select });
                    }
                }
            }
            ui.add_space(3.0_f32);
        }
    });
}

fn draw_pixel_tool_icon(painter: &egui::Painter, tool: PixelTool, center: Pos2, color: Color32) {
    let s = Stroke::new(1.3_f32, color);
    let r = 6.5_f32;
    match tool {
        PixelTool::Cut => {
            painter.line_segment(
                [
                    Pos2::new(center.x - r, center.y - r * 0.7_f32),
                    Pos2::new(center.x + r, center.y + r * 0.7_f32),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - r, center.y + r * 0.7_f32),
                    Pos2::new(center.x + r, center.y - r * 0.7_f32),
                ],
                s,
            );
        }
        PixelTool::Trim => {
            let b = Rect::from_center_size(center, Vec2::new(r * 1.4_f32, r * 1.2_f32));
            painter.line_segment([b.left_top(), b.left_bottom()], s);
            painter.line_segment([b.right_top(), b.right_bottom()], s);
            painter.line_segment(
                [
                    Pos2::new(b.left() + 3.0_f32, center.y),
                    Pos2::new(b.right() - 3.0_f32, center.y),
                ],
                s,
            );
        }
        PixelTool::Split => {
            let b = Rect::from_center_size(center, Vec2::new(r * 1.9_f32, r * 1.1_f32));
            painter.rect_stroke(b, CornerRadius::same(1), s, StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(center.x, b.top() - 2.0_f32),
                    Pos2::new(center.x, b.bottom() + 2.0_f32),
                ],
                s,
            );
        }
        PixelTool::Ripple => {
            painter.line_segment(
                [
                    Pos2::new(center.x - r, center.y - 3.0_f32),
                    Pos2::new(center.x + r * 0.3_f32, center.y - 3.0_f32),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.3_f32, center.y + 3.0_f32),
                    Pos2::new(center.x + r, center.y + 3.0_f32),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x + r * 0.4_f32, center.y - 6.0_f32),
                    Pos2::new(center.x + r, center.y - 3.0_f32),
                ],
                s,
            );
        }
        PixelTool::Slip => {
            painter.line_segment(
                [
                    Pos2::new(center.x - r, center.y),
                    Pos2::new(center.x + r, center.y),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - r, center.y),
                    Pos2::new(center.x - r + 3.0_f32, center.y - 3.0_f32),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x + r, center.y),
                    Pos2::new(center.x + r - 3.0_f32, center.y + 3.0_f32),
                ],
                s,
            );
        }
        PixelTool::Slide => {
            let mid = Rect::from_center_size(center, Vec2::new(r * 1.1_f32, r * 1.1_f32));
            painter.rect_stroke(mid, CornerRadius::same(1), s, StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(center.x - r, center.y),
                    Pos2::new(mid.left() - 1.5_f32, center.y),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(mid.right() + 1.5_f32, center.y),
                    Pos2::new(center.x + r, center.y),
                ],
                s,
            );
        }
        PixelTool::Speed => {
            painter.circle_stroke(center, r * 0.9_f32, s);
            painter.line_segment(
                [
                    center,
                    Pos2::new(center.x + r * 0.55_f32, center.y - r * 0.35_f32),
                ],
                s,
            );
        }
        PixelTool::Crop => {
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.6_f32, center.y - r),
                    Pos2::new(center.x - r * 0.6_f32, center.y + r * 0.6_f32),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.6_f32, center.y + r * 0.6_f32),
                    Pos2::new(center.x + r, center.y + r * 0.6_f32),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - r, center.y - r * 0.6_f32),
                    Pos2::new(center.x + r * 0.6_f32, center.y - r * 0.6_f32),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x + r * 0.6_f32, center.y - r * 0.6_f32),
                    Pos2::new(center.x + r * 0.6_f32, center.y + r),
                ],
                s,
            );
        }
        PixelTool::Transform => {
            let b = Rect::from_center_size(center, Vec2::splat(r * 1.35_f32));
            painter.rect_stroke(b, CornerRadius::ZERO, s, StrokeKind::Inside);
            for pt in [
                b.left_top(),
                b.right_top(),
                b.left_bottom(),
                b.right_bottom(),
            ] {
                painter.circle_filled(pt, 1.8_f32, color);
            }
        }
        PixelTool::Composite => {
            let back = Rect::from_center_size(
                Pos2::new(center.x - 2.0_f32, center.y - 2.0_f32),
                Vec2::splat(r * 1.2_f32),
            );
            let front = Rect::from_center_size(
                Pos2::new(center.x + 2.0_f32, center.y + 2.0_f32),
                Vec2::splat(r * 1.2_f32),
            );
            painter.rect_stroke(back, CornerRadius::same(1), s, StrokeKind::Inside);
            painter.rect_stroke(front, CornerRadius::same(1), s, StrokeKind::Inside);
        }
    }
}

fn draw_center_viewer(
    ui: &mut Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    state: &mut PixelLabState,
    height: f32,
) {
    let strip_h = if state.frame_view_enabled {
        76.0_f32
    } else {
        0.0_f32
    };
    let transport_h = 34.0_f32;
    let viewer_h = (height - strip_h - transport_h - 14.0_f32).max(160.0_f32);

    // Viewer frame
    let viewer_w = ui.available_width();
    let (viewer_rect, _) = ui.allocate_exact_size(Vec2::new(viewer_w, viewer_h), Sense::hover());
    let painter = ui.painter_at(viewer_rect);
    painter.rect_filled(viewer_rect, CornerRadius::same(2), BG_VIEWER);
    painter.rect_stroke(
        viewer_rect,
        CornerRadius::same(2),
        Stroke::new(1.0_f32, BORDER_STRONG),
        StrokeKind::Inside,
    );

    // 16:9 safe frame guide inside viewer
    let target_aspect = 16.0_f32 / 9.0_f32;
    let mut frame_w = viewer_rect.width() - 24.0_f32;
    let mut frame_h = frame_w / target_aspect;
    if frame_h > viewer_rect.height() - 24.0_f32 {
        frame_h = (viewer_rect.height() - 24.0_f32).max(80.0_f32);
        frame_w = frame_h * target_aspect;
    }
    let frame_rect = Rect::from_center_size(viewer_rect.center(), Vec2::new(frame_w, frame_h));
    painter.rect_filled(frame_rect, CornerRadius::ZERO, BG_CANVAS);
    painter.rect_stroke(
        frame_rect,
        CornerRadius::ZERO,
        Stroke::new(1.0_f32, BORDER_STRONG),
        StrokeKind::Inside,
    );

    painter.text(
        Pos2::new(frame_rect.left() + 10.0_f32, frame_rect.top() + 10.0_f32),
        Align2::LEFT_TOP,
        format!("{} | {}", snap.project.name, state.active_branch),
        FontId::proportional(11.0_f32),
        TEXT_SECONDARY,
    );
    painter.text(
        frame_rect.center(),
        Align2::CENTER_CENTER,
        &snap.timecode,
        FontId::monospace(18.0_f32),
        TEXT_PRIMARY,
    );
    painter.text(
        Pos2::new(
            frame_rect.right() - 10.0_f32,
            frame_rect.bottom() - 10.0_f32,
        ),
        Align2::RIGHT_BOTTOM,
        format!("{} fps", snap.project.timeline.fps),
        FontId::monospace(10.0_f32),
        TEXT_MUTED,
    );

    ui.add_space(4.0_f32);

    // Transport strip + Frame View toggle
    egui::Frame::NONE
        .fill(BG_BAR)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.set_min_height(transport_h - 8.0_f32);
            ui.horizontal(|ui| {
                if ui
                    .small_button("<|")
                    .on_hover_text("Previous frame")
                    .clicked()
                {
                    engine.apply_action(Action::StepFrame { delta: -1 });
                }
                let play_label = if snap.playing { "Pause" } else { "Play" };
                if ui
                    .small_button(play_label)
                    .on_hover_text("Play or pause (Space)")
                    .clicked()
                {
                    engine.apply_action(Action::TogglePlayPause);
                }
                if ui.small_button("|>").on_hover_text("Next frame").clicked() {
                    engine.apply_action(Action::StepFrame { delta: 1 });
                }
                ui.separator();
                ui.label(
                    RichText::new(format!("{} / {}", snap.timecode, snap.total_timecode))
                        .monospace()
                        .size(10.5_f32)
                        .color(TEXT_SECONDARY),
                );

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.toggle_value(&mut state.frame_view_enabled, "Frame View")
                        .on_hover_text(
                            "Show cached thumbnail strip with frame numbers and timecode",
                        );
                });
            });
        });

    if state.frame_view_enabled {
        ui.add_space(4.0_f32);
        draw_frame_view_strip(ui, engine, snap, strip_h - 4.0_f32);
    }
}

fn draw_frame_view_strip(
    ui: &mut Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    height: f32,
) {
    let tl = &snap.project.timeline;
    let total_frames = tl.total_duration_frames().max(24);
    let tc = Timecode { fps: tl.fps };
    let count = 8_i64;

    egui::Frame::NONE
        .fill(BG_VIEWER)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(egui::Margin::symmetric(6, 5))
        .show(ui, |ui| {
            ui.set_min_height(height);
            ScrollArea::horizontal()
                .id_salt("pixel_lab_frame_strip")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for idx in 0..count {
                            let frame = (total_frames * idx) / (count - 1).max(1);
                            let is_near_playhead = (tl.playhead_frame - frame).abs()
                                <= (total_frames / count / 2).max(1);
                            let (card_rect, resp) = ui.allocate_exact_size(
                                Vec2::new(92.0_f32, height - 10.0_f32),
                                Sense::click(),
                            );
                            let p = ui.painter_at(card_rect);
                            p.rect_filled(card_rect, CornerRadius::same(2), BG_CANVAS);
                            p.rect_stroke(
                                card_rect,
                                CornerRadius::same(2),
                                Stroke::new(
                                    if is_near_playhead { 1.5_f32 } else { 1.0_f32 },
                                    if is_near_playhead {
                                        ACCENT_ORANGE
                                    } else {
                                        BORDER_STRONG
                                    },
                                ),
                                StrokeKind::Inside,
                            );
                            p.text(
                                Pos2::new(card_rect.left() + 6.0_f32, card_rect.top() + 5.0_f32),
                                Align2::LEFT_TOP,
                                format!("F{frame:04}"),
                                FontId::monospace(9.0_f32),
                                if is_near_playhead {
                                    TEXT_PRIMARY
                                } else {
                                    TEXT_MUTED
                                },
                            );
                            p.text(
                                Pos2::new(card_rect.center().x, card_rect.bottom() - 7.0_f32),
                                Align2::CENTER_BOTTOM,
                                tc.format_frames(frame),
                                FontId::monospace(9.0_f32),
                                TEXT_SECONDARY,
                            );
                            if resp.clicked() {
                                engine.set_playhead(frame);
                            }
                            ui.add_space(4.0_f32);
                        }
                    });
                });
        });
}

fn draw_assistant_panel(ui: &mut Ui, state: &mut PixelLabState, height: f32) {
    if !state.assistant_open {
        ui.vertical_centered(|ui| {
            if ui
                .small_button("<")
                .on_hover_text("Open assistant panel")
                .clicked()
            {
                state.assistant_open = true;
            }
        });
        return;
    }

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Assistant")
                .strong()
                .size(11.5_f32)
                .color(TEXT_PRIMARY),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .small_button(">")
                .on_hover_text("Collapse assistant panel")
                .clicked()
            {
                state.assistant_open = false;
            }
        });
    });

    ui.separator();

    // Agent cards
    let mut stop_id: Option<String> = None;
    let mut open_branch: Option<String> = None;
    for agent in &state.agents {
        let state_col = match agent.state_label.as_str() {
            "Working" => ACCENT_CYAN,
            "Done" => ACCENT_GREEN,
            "Stopped" => ACCENT_RED,
            _ => ACCENT_AMBER,
        };
        egui::Frame::NONE
            .fill(BG_PANEL_RAISED)
            .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&agent.name)
                            .strong()
                            .size(10.5_f32)
                            .color(TEXT_PRIMARY),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(&agent.state_label)
                                .size(9.5_f32)
                                .color(state_col),
                        );
                    });
                });

                // Progress bar
                let (bar_rect, _) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width().max(40.0_f32), 4.0_f32),
                    Sense::hover(),
                );
                ui.painter()
                    .rect_filled(bar_rect, CornerRadius::same(2), BG_VIEWER);
                let fill_w = bar_rect.width() * agent.progress.clamp(0.0_f32, 1.0_f32);
                let fill_rect =
                    Rect::from_min_size(bar_rect.left_top(), Vec2::new(fill_w, bar_rect.height()));
                ui.painter()
                    .rect_filled(fill_rect, CornerRadius::same(2), state_col);

                ui.add_space(3.0_f32);
                ui.horizontal(|ui| {
                    if agent.active && ui.small_button("Stop").clicked() {
                        stop_id = Some(agent.id.clone());
                    }
                    if ui.small_button("Open Branch").clicked() {
                        open_branch = Some(agent.branch_name.clone());
                    }
                });
            });
        ui.add_space(4.0_f32);
    }

    if let Some(id) = stop_id
        && let Some(agent) = state.agents.iter_mut().find(|a| a.id == id)
    {
        agent.active = false;
        agent.state_label = "Stopped".to_owned();
        state.status_message = format!("Stopped {}", agent.name);
    }
    if let Some(branch) = open_branch {
        state.active_branch = branch.clone();
        state.status_message = format!("Switched to {branch}");
    }

    ui.separator();

    // Chat history
    let chat_h = (height - 240.0_f32).max(80.0_f32);
    ScrollArea::vertical()
        .id_salt("pixel_lab_chat_scroll")
        .max_height(chat_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for entry in &state.chat_history {
                let col = if entry.sender == "You" {
                    ACCENT_BLUE
                } else {
                    TEXT_SECONDARY
                };
                ui.label(RichText::new(&entry.sender).size(9.5_f32).color(col));
                ui.label(
                    RichText::new(&entry.text)
                        .size(10.5_f32)
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(4.0_f32);
            }
        });

    ui.separator();

    // Capsule suggestion chips
    ui.horizontal_wrapped(|ui| {
        for chip in ["Clean up audio", "Add captions", "Tighten cuts"] {
            let btn = egui::Button::new(RichText::new(chip).size(10.0_f32))
                .corner_radius(CornerRadius::same(12))
                .fill(BG_BAR);
            if ui.add(btn).clicked() {
                state.submit_prompt(chip.to_owned());
            }
        }
    });

    ui.add_space(4.0_f32);

    // Growing chat box + mic placeholder + Send
    ui.add(
        egui::TextEdit::multiline(&mut state.chat_input)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .hint_text("Type /connect, /model, or describe an edit..."),
    );
    ui.horizontal(|ui| {
        if ui
            .small_button("Mic")
            .on_hover_text("Voice input placeholder")
            .clicked()
        {
            state.status_message = "Voice input is not connected yet".to_owned();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("Send").clicked() {
                let prompt = std::mem::take(&mut state.chat_input);
                state.submit_prompt(prompt);
            }
        });
    });
}

fn draw_main_protection_modal(ctx: &egui::Context, state: &mut PixelLabState) {
    if !state.main_protection.open {
        return;
    }
    let mut open = state.main_protection.open;
    egui::Window::new("Main Version Protected")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            ui.label(format!(
                "\"{}\" cannot run directly on \"{}\".",
                state.main_protection.requested_action, state.main_protection.target_name
            ));
            ui.label(
                RichText::new("Make a copy first so Main stays safe.")
                    .size(11.0_f32)
                    .color(TEXT_SECONDARY),
            );
            ui.add_space(8.0_f32);
            ui.horizontal(|ui| {
                if ui.button("Make Copy").clicked() {
                    state.make_copy("Main");
                    state.main_protection.open = false;
                }
                if ui.button("Cancel").clicked() {
                    state.main_protection.open = false;
                }
            });
        });
    if !open {
        state.main_protection.open = false;
    }
}

fn draw_conflict_modal(ctx: &egui::Context, state: &mut PixelLabState) {
    if !state.conflict_prompt_open {
        return;
    }
    let mut open = state.conflict_prompt_open;
    egui::Window::new("Combine Changes")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            ui.label("Choose how to handle overlapping edits:");
            ui.add_space(8.0_f32);
            ui.horizontal(|ui| {
                if ui.button("Keep Mine").clicked() {
                    state.last_conflict_choice = Some(ConflictChoice::KeepMine);
                    state.status_message = "Combined using Keep Mine".to_owned();
                    state.conflict_prompt_open = false;
                }
                if ui.button("Take Theirs").clicked() {
                    state.last_conflict_choice = Some(ConflictChoice::TakeTheirs);
                    state.status_message = "Combined using Take Theirs".to_owned();
                    state.conflict_prompt_open = false;
                }
                if ui.button("Keep Both As Copies").clicked() {
                    state.last_conflict_choice = Some(ConflictChoice::KeepBothAsCopies);
                    state.status_message = "Kept both versions as separate copies".to_owned();
                    state.conflict_prompt_open = false;
                }
            });
        });
    if !open {
        state.conflict_prompt_open = false;
    }
}

fn draw_connect_modal(ctx: &egui::Context, state: &mut PixelLabState) {
    if !state.connect_modal.open {
        return;
    }
    let mut open = state.connect_modal.open;
    egui::Window::new("Connect Provider")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            egui::Grid::new("connect_provider_grid")
                .num_columns(2)
                .spacing([10.0_f32, 6.0_f32])
                .show(ui, |ui| {
                    ui.label("Provider:");
                    ui.text_edit_singleline(&mut state.connect_modal.provider);
                    ui.end_row();

                    ui.label("Speed Tier:");
                    ui.horizontal(|ui| {
                        for tier in ["Fast", "Balanced", "Best Quality"] {
                            ui.selectable_value(
                                &mut state.connect_modal.model_tier,
                                tier.to_owned(),
                                tier,
                            );
                        }
                    });
                    ui.end_row();

                    ui.label("Endpoint:");
                    ui.add(
                        egui::TextEdit::singleline(&mut state.connect_modal.endpoint)
                            .hint_text("Optional custom or local URL"),
                    );
                    ui.end_row();

                    ui.label("API Key:");
                    ui.add(
                        egui::TextEdit::singleline(&mut state.connect_modal.api_key_input)
                            .password(true)
                            .hint_text("Not stored in run logs"),
                    );
                    ui.end_row();
                });

            ui.add_space(6.0_f32);
            ui.label(
                RichText::new(&state.connect_modal.status)
                    .size(10.0_f32)
                    .color(TEXT_MUTED),
            );
            ui.add_space(8.0_f32);
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    state.connect_modal.api_key_input.clear();
                    state.connect_modal.status = format!(
                        "Connected {} ({})",
                        state.connect_modal.provider, state.connect_modal.model_tier
                    );
                    state.status_message = state.connect_modal.status.clone();
                    state.connect_modal.open = false;
                }
                if ui.button("Close").clicked() {
                    state.connect_modal.api_key_input.clear();
                    state.connect_modal.open = false;
                }
            });
        });
    if !open {
        state.connect_modal.api_key_input.clear();
        state.connect_modal.open = false;
    }
}
