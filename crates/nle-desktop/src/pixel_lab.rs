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
use nle_core::{Action, EditorEngine, EditorSnapshot, Timecode};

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
    pub ram_gb: u32,
    pub vram_gb: u32,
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
            ram_gb: 16,
            vram_gb: 8,
            status: "API keys are held in memory only and never written to run logs.".to_owned(),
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
#[derive(Debug)]
pub struct PixelLabState {
    pub active_branch: String,
    pub saved_branches: Vec<String>,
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
    pub preview: crate::preview::PreviewTexture,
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
            preview: crate::preview::PreviewTexture::default(),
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
            let hw = nle_agents::HardwareProfile::detect(
                self.connect_modal.ram_gb,
                self.connect_modal.vram_gb,
            );
            let mut lines = vec![format!(
                "Video models (this PC: {}, {} cores, {} GB RAM / {} GB VRAM):",
                hw.arch, hw.cpu_cores, hw.ram_gb, hw.vram_gb
            )];
            for m in nle_agents::VIDEO_MODEL_CATALOG {
                let fit = nle_agents::check_video_model_fit(m, &hw);
                lines.push(format!(
                    "- {} ({}) - {} - {} GB RAM / {} GB VRAM",
                    m.name,
                    m.params_label,
                    fit.label(),
                    m.min_ram_gb,
                    m.min_vram_gb
                ));
            }
            self.chat_history.push(ChatEntry {
                sender: "Assistant".to_owned(),
                text: lines.join("\n"),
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
    // 1. Minimal version indicator strip (no cluttered buttons - use /connect, /model, /branch in chat)
    draw_branching_strip(ui, state);

    ui.add_space(2.0_f32);

    // 2. Clean 2-column workspace: focused video viewer + right AI agent chat panel
    let total_w = ui.available_width().max(520.0_f32);
    let total_h = ui.available_height().max(280.0_f32);
    let assistant_w = if state.assistant_open {
        state.assistant_width.clamp(280.0_f32, 420.0_f32)
    } else {
        28.0_f32
    };
    let center_w = (total_w - assistant_w - 8.0_f32).max(260.0_f32);

    ui.horizontal_top(|ui| {
        // Center viewer frame + separate vector transport icons + Frame view strip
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

        // Right collapsible AI agent chat panel (closeable via corner Ã—)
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
            ui.set_min_height(24.0_f32);
            ui.horizontal(|ui| {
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
    let (pw, ph) = engine.preview_dimensions(960, 540);
    let preview_img = engine.preview_frame(pw, ph);
    state.preview.paint_with_source(
        ui,
        frame_rect,
        &preview_img,
        (
            snap.revision,
            snap.project.timeline.playhead_frame,
            0,
            "pixel_lab_preview",
        ),
    );
    let overlay_painter = ui.painter_at(frame_rect);
    overlay_painter.rect_stroke(
        frame_rect,
        CornerRadius::ZERO,
        Stroke::new(1.0_f32, BORDER_STRONG),
        StrokeKind::Inside,
    );
    overlay_painter.text(
        Pos2::new(frame_rect.left() + 8.0_f32, frame_rect.top() + 8.0_f32),
        Align2::LEFT_TOP,
        format!("{} | {}", snap.project.name, state.active_branch),
        FontId::proportional(10.5_f32),
        Color32::WHITE,
    );
    overlay_painter.text(
        Pos2::new(frame_rect.right() - 8.0_f32, frame_rect.bottom() - 8.0_f32),
        Align2::RIGHT_BOTTOM,
        format!("{} · {} fps", snap.timecode, snap.project.timeline.fps),
        FontId::monospace(10.0_f32),
        Color32::WHITE,
    );

    ui.add_space(4.0_f32);

    // Transport strip with separate vector icons (Start, -1f, Play/Pause, Stop, +1f, End, Loop)
    let icon_btn =
        |ui: &mut Ui, tip: &str, active: bool, draw: &dyn Fn(&egui::Painter, Rect, Color32)| {
            let (r, resp) = ui.allocate_exact_size(Vec2::new(26.0_f32, 22.0_f32), Sense::click());
            let fill = if active {
                BG_TAB_ACTIVE
            } else if resp.hovered() {
                BG_PANEL_RAISED
            } else {
                Color32::TRANSPARENT
            };
            let stroke_col = if active {
                ACCENT_CYAN
            } else if resp.hovered() {
                BORDER_STRONG
            } else {
                Color32::TRANSPARENT
            };
            let fg = if active || resp.hovered() {
                TEXT_PRIMARY
            } else {
                TEXT_SECONDARY
            };
            let p = ui.painter_at(r);
            p.rect_filled(r, CornerRadius::same(3), fill);
            p.rect_stroke(
                r,
                CornerRadius::same(3),
                Stroke::new(1.0_f32, stroke_col),
                StrokeKind::Inside,
            );
            draw(&p, r, fg);
            resp.on_hover_text(tip).clicked()
        };

    egui::Frame::NONE
        .fill(BG_BAR)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.set_min_height(transport_h - 8.0_f32);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0_f32;
                if icon_btn(ui, "Jump to start", false, &|p, r, c| {
                    crate::icons::draw_transport_icon(
                        p,
                        crate::icons::TransportIcon::JumpStart,
                        r.center(),
                        14.0_f32,
                        c,
                    );
                }) {
                    engine.set_playhead(0);
                }
                if icon_btn(ui, "Step back 1 frame (Left)", false, &|p, r, c| {
                    p.text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        "<|",
                        FontId::monospace(10.0_f32),
                        c,
                    );
                }) {
                    engine.apply_action(Action::StepFrame { delta: -1 });
                }
                let is_playing = snap.playing;
                if icon_btn(
                    ui,
                    if is_playing {
                        "Pause (Space)"
                    } else {
                        "Play (Space)"
                    },
                    is_playing,
                    &|p, r, c| {
                        crate::icons::draw_transport_icon(
                            p,
                            if is_playing {
                                crate::icons::TransportIcon::Pause
                            } else {
                                crate::icons::TransportIcon::Play
                            },
                            r.center(),
                            14.0_f32,
                            c,
                        );
                    },
                ) {
                    engine.apply_action(Action::TogglePlayPause);
                }
                if icon_btn(ui, "Stop playback", false, &|p, r, c| {
                    crate::icons::draw_transport_icon(
                        p,
                        crate::icons::TransportIcon::Stop,
                        r.center(),
                        13.0_f32,
                        c,
                    );
                }) {
                    engine.apply_action(Action::ShuttleStop);
                    engine.set_playhead(0);
                }
                if icon_btn(ui, "Step forward 1 frame (Right)", false, &|p, r, c| {
                    p.text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        "|>",
                        FontId::monospace(10.0_f32),
                        c,
                    );
                }) {
                    engine.apply_action(Action::StepFrame { delta: 1 });
                }
                if icon_btn(ui, "Jump to end", false, &|p, r, c| {
                    crate::icons::draw_transport_icon(
                        p,
                        crate::icons::TransportIcon::JumpEnd,
                        r.center(),
                        14.0_f32,
                        c,
                    );
                }) {
                    let end = snap.project.timeline.total_duration_frames().max(0);
                    engine.set_playhead(end);
                }
                let loop_on = engine.is_looping();
                if icon_btn(ui, "Toggle loop playback", loop_on, &|p, r, c| {
                    p.circle_stroke(r.center(), 5.0_f32, Stroke::new(1.3_f32, c));
                }) {
                    engine.set_loop(!loop_on);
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
                .small_button("Ã—")
                .on_hover_text("Close assistant panel")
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
            ui.separator();
            ui.label(
                RichText::new("Video Generation Models (Local / Hugging Face)")
                    .strong()
                    .size(11.0_f32)
                    .color(TEXT_PRIMARY),
            );
            ui.horizontal(|ui| {
                ui.add(
                    egui::Slider::new(&mut state.connect_modal.ram_gb, 4..=128).text("RAM (GB)"),
                );
                ui.add(
                    egui::Slider::new(&mut state.connect_modal.vram_gb, 0..=80).text("VRAM (GB)"),
                );
            });
            let hw = nle_agents::HardwareProfile::detect(
                state.connect_modal.ram_gb,
                state.connect_modal.vram_gb,
            );
            let mut open_hf_url: Option<&'static str> = None;
            egui::ScrollArea::vertical()
                .id_salt("pixel_lab_video_models")
                .max_height(130.0_f32)
                .show(ui, |ui| {
                    for m in nle_agents::VIDEO_MODEL_CATALOG {
                        let fit = nle_agents::check_video_model_fit(m, &hw);
                        let fit_col = match fit {
                            nle_agents::ModelFit::CanRun => ACCENT_GREEN,
                            nle_agents::ModelFit::TightFit => ACCENT_AMBER,
                            nle_agents::ModelFit::NeedsStudioHardware => TEXT_MUTED,
                        };
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{} ({})", m.name, m.params_label))
                                    .size(10.5_f32)
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(RichText::new(fit.label()).size(9.5_f32).color(fit_col));
                            ui.label(
                                RichText::new(format!("{}G / {}G", m.min_ram_gb, m.min_vram_gb))
                                    .monospace()
                                    .size(9.0_f32)
                                    .color(TEXT_MUTED),
                            );
                            if ui.small_button("HF").on_hover_text(m.hf_url).clicked() {
                                open_hf_url = Some(m.hf_url);
                            }
                        });
                    }
                });
            if let Some(url) = open_hf_url {
                ctx.open_url(egui::OpenUrl::new_tab(url));
            }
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
