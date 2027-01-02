//! Pixel Lab workspace: left AI chat panel, 16:9 viewer, transport/tools, and shared timeline drawer.

use crate::theme;
use crate::theme::{
    ACCENT_AMBER, ACCENT_BLUE, ACCENT_CYAN, ACCENT_GREEN, ACCENT_ORANGE, ACCENT_RED, BG_BAR,
    BG_CANVAS, BG_HEADER, BG_LANE, BG_PANEL, BG_PANEL_RAISED, BG_TAB_ACTIVE, BG_VIEWER, BORDER,
    BORDER_STRONG, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::versions::VersionBook;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, RichText, ScrollArea,
    Sense, Stroke, StrokeKind, Ui, Vec2,
};
use nle_agents::{
    HardwareProfile, ModelFit, ProviderId, VIDEO_MODEL_CATALOG, check_video_model_fit,
};
use nle_core::{Action, EditorEngine, EditorSnapshot, Page, Timecode, Tool, TrackKind};

/// Parsed Pixel Lab slash command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlashCommand {
    Connect,
    Model(Option<String>),
    Version(Option<String>),
    Help,
}

/// Parses `/connect`, `/model`, `/version` (alias `/branch`), and `/help`.
#[must_use]
pub fn parse_slash_command(input: &str) -> Option<SlashCommand> {
    let trimmed = input.trim();
    let body = trimmed.strip_prefix('/')?;
    let mut parts = body.splitn(2, char::is_whitespace);
    let command = parts.next()?.to_ascii_lowercase();
    let arg = parts
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    match command.as_str() {
        "connect" => Some(SlashCommand::Connect),
        "model" => Some(SlashCommand::Model(arg)),
        "version" | "branch" => Some(SlashCommand::Version(arg)),
        "help" => Some(SlashCommand::Help),
        _ => None,
    }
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

/// Runtime card displayed in the collapsible chat panel.
#[derive(Debug, Clone)]
pub struct AgentCardState {
    pub id: String,
    pub name: String,
    pub version_label: String,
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
    pub frame_view_enabled: bool,
    pub assistant_open: bool,
    pub assistant_width: f32,
    pub show_timeline: bool,
    pub timeline_zoom: f32,
    pub timeline_scroll_frames: f32,
    pub chat_input: String,
    pub chat_history: Vec<ChatEntry>,
    pub agents: Vec<AgentCardState>,
    pub connected_providers: Vec<String>,
    pub selected_model_id: String,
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
        let first_model = VIDEO_MODEL_CATALOG
            .first()
            .map_or("hf/lightricks/ltx-video", |m| m.id);
        Self {
            frame_view_enabled: false,
            assistant_open: true,
            assistant_width: 340.0_f32,
            show_timeline: false,
            timeline_zoom: 1.0_f32,
            timeline_scroll_frames: 0.0_f32,
            chat_input: String::new(),
            chat_history: vec![ChatEntry {
                sender: "Assistant".to_owned(),
                text: "Type /connect to add a provider, /model to list video models, /version to open versions, or /help."
                    .to_owned(),
            }],
            agents: vec![
                AgentCardState {
                    id: "agent-cuts".to_owned(),
                    name: "Cutter".to_owned(),
                    version_label: "Main".to_owned(),
                    state_label: "Done".to_owned(),
                    progress: 1.0_f32,
                    active: false,
                },
                AgentCardState {
                    id: "agent-audio".to_owned(),
                    name: "Audio".to_owned(),
                    version_label: "Main".to_owned(),
                    state_label: "Working".to_owned(),
                    progress: 0.62_f32,
                    active: true,
                },
            ],
            connected_providers: Vec::new(),
            selected_model_id: first_model.to_owned(),
            connect_modal: ConnectModalState::default(),
            preview: crate::preview::PreviewTexture::default(),
            status_message: "Ready".to_owned(),
        }
    }

    fn hardware(&self) -> HardwareProfile {
        HardwareProfile::detect(self.connect_modal.ram_gb, self.connect_modal.vram_gb)
    }

    fn selected_model(&self) -> Option<&'static nle_agents::VideoModelEntry> {
        VIDEO_MODEL_CATALOG
            .iter()
            .find(|m| m.id == self.selected_model_id)
            .or_else(|| VIDEO_MODEL_CATALOG.first())
    }

    fn submit_prompt(&mut self, prompt: String, engine: &mut EditorEngine, book: &mut VersionBook) {
        let trimmed = prompt.trim();
        if trimmed.is_empty() {
            return;
        }
        self.chat_history.push(ChatEntry {
            sender: "You".to_owned(),
            text: trimmed.to_owned(),
        });
        match parse_slash_command(trimmed) {
            Some(SlashCommand::Connect) => {
                self.connect_modal.open = true;
                self.chat_history.push(ChatEntry {
                    sender: "Assistant".to_owned(),
                    text:
                        "Opened provider connection (OpenRouter, local LM Studio/Ollama, Custom)."
                            .to_owned(),
                });
                self.status_message = "Opened /connect".to_owned();
            }
            Some(SlashCommand::Model(arg)) => {
                if let Some(query) = arg {
                    let q = query.to_ascii_lowercase();
                    if let Some(found) = VIDEO_MODEL_CATALOG.iter().find(|m| {
                        m.id.to_ascii_lowercase().contains(&q)
                            || m.name.to_ascii_lowercase().contains(&q)
                    }) {
                        self.selected_model_id = found.id.to_owned();
                        let hw = self.hardware();
                        let fit = check_video_model_fit(found, &hw);
                        self.chat_history.push(ChatEntry {
                            sender: "Assistant".to_owned(),
                            text: format!("Selected {} - {}", found.name, fit.label()),
                        });
                        self.status_message = format!("Selected model: {}", found.name);
                    } else {
                        self.chat_history.push(ChatEntry {
                            sender: "Assistant".to_owned(),
                            text: format!("No video model matched \"{}\".", query),
                        });
                    }
                } else {
                    let hw = self.hardware();
                    let mut lines = vec![format!(
                        "Video models (this PC: {}, {} cores, {} GB RAM / {} GB VRAM):",
                        hw.arch, hw.cpu_cores, hw.ram_gb, hw.vram_gb
                    )];
                    for m in VIDEO_MODEL_CATALOG {
                        let fit = check_video_model_fit(m, &hw);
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
                }
            }
            Some(SlashCommand::Version(arg)) => {
                if let Some(query) = arg {
                    let q = query.to_ascii_lowercase();
                    let target = book
                        .versions
                        .iter()
                        .find(|v| {
                            v.id.eq_ignore_ascii_case(&query)
                                || v.label.to_ascii_lowercase() == q
                                || v.label.to_ascii_lowercase().contains(&q)
                        })
                        .map(|v| v.id.clone());
                    if let Some(id) = target {
                        book.switch_to(engine, &id);
                        self.status_message = book.status.clone();
                        self.chat_history.push(ChatEntry {
                            sender: "Assistant".to_owned(),
                            text: book.status.clone(),
                        });
                    } else {
                        self.chat_history.push(ChatEntry {
                            sender: "Assistant".to_owned(),
                            text: format!("No version matched \"{}\".", query),
                        });
                    }
                } else {
                    let current = engine.snapshot().project.active_version_label.clone();
                    let mut lines = vec![format!("Active version: {current} (alias: /branch)")];
                    for v in &book.versions {
                        lines.push(format!(
                            "- {} [{}] - {}",
                            v.label,
                            v.id,
                            v.owner.as_deref().unwrap_or(v.host_id.as_str())
                        ));
                    }
                    self.chat_history.push(ChatEntry {
                        sender: "Assistant".to_owned(),
                        text: lines.join("\n"),
                    });
                    self.status_message = "Listed versions (/version)".to_owned();
                }
            }
            Some(SlashCommand::Help) => {
                self.chat_history.push(ChatEntry {
                    sender: "Assistant".to_owned(),
                    text: "Commands: /connect (provider/API key), /model [name] (video models & fit), /version [name] (alias /branch), /help. Gestures: two-finger pan, pinch/Ctrl+scroll zoom around playhead, Space play, Left/Right step, Ctrl+Z/Y undo/redo, Ctrl+X cut, Esc Select."
                        .to_owned(),
                });
            }
            None => {
                let version_id = book
                    .create_from(engine, None, None)
                    .unwrap_or_else(|| book.active_id.clone());
                let version_label = book
                    .entry(&version_id)
                    .map(|v| v.label.clone())
                    .unwrap_or_else(|| "New Version".to_owned());
                self.agents.push(AgentCardState {
                    id: format!("agent-{}", self.agents.len() + 1),
                    name: "Editor".to_owned(),
                    version_label: version_label.clone(),
                    state_label: "Working".to_owned(),
                    progress: 0.15_f32,
                    active: true,
                });
                self.chat_history.push(ChatEntry {
                    sender: "Assistant".to_owned(),
                    text: format!(
                        "Started on new version \"{version_label}\". Previous versions stay isolated."
                    ),
                });
                self.status_message = format!("Queued on {version_label}");
            }
        }
    }
}

/// Draws the restructured Pixel Lab page.
pub fn draw_pixel_lab_page(
    ui: &mut Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    state: &mut PixelLabState,
    book: &mut VersionBook,
) {
    draw_branching_strip(ui, snap, state);

    ui.add_space(2.0_f32);

    let total_w = ui.available_width().max(560.0_f32);
    let total_h = ui.available_height().max(300.0_f32);
    let timeline_h = if state.show_timeline {
        (total_h * 0.34_f32).clamp(150.0_f32, 250.0_f32)
    } else {
        0.0_f32
    };
    let main_h = (total_h
        - timeline_h
        - if state.show_timeline {
            6.0_f32
        } else {
            0.0_f32
        })
    .max(220.0_f32);
    let assistant_w = if state.assistant_open {
        state.assistant_width.clamp(300.0_f32, 380.0_f32)
    } else {
        26.0_f32
    };
    let handle_w = 5.0_f32;
    let center_w = (total_w - assistant_w - handle_w - 8.0_f32).max(300.0_f32);

    ui.horizontal_top(|ui| {
        // Left collapsible/resizable chat agent panel.
        egui::Frame::NONE
            .fill(BG_PANEL)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .inner_margin(egui::Margin::same(if state.assistant_open { 6 } else { 2 }))
            .show(ui, |ui| {
                ui.set_min_width(assistant_w);
                ui.set_max_width(assistant_w);
                ui.set_min_height(main_h);
                draw_assistant_panel(ui, state, engine, book, main_h - 12.0_f32);
            });

        // Drag handle to resize the left panel.
        if state.assistant_open {
            let (handle_rect, handle_resp) =
                ui.allocate_exact_size(Vec2::new(handle_w, main_h), Sense::click_and_drag());
            let hc = if handle_resp.hovered() || handle_resp.dragged() {
                ACCENT_CYAN
            } else {
                BORDER_STRONG
            };
            ui.painter().line_segment(
                [
                    Pos2::new(handle_rect.center().x, handle_rect.top() + 8.0_f32),
                    Pos2::new(handle_rect.center().x, handle_rect.bottom() - 8.0_f32),
                ],
                Stroke::new(1.0_f32, hc),
            );
            if handle_resp.hovered() || handle_resp.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            }
            if handle_resp.dragged() {
                state.assistant_width = (state.assistant_width + handle_resp.drag_delta().x)
                    .clamp(300.0_f32, 380.0_f32);
            }
        }

        // Center/right viewer + transport + tool capsules.
        egui::Frame::NONE
            .fill(BG_CANVAS)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| {
                ui.set_min_width(center_w);
                ui.set_max_width(center_w);
                ui.set_min_height(main_h);
                draw_center_viewer(ui, engine, snap, state, main_h - 12.0_f32);
            });
    });

    if state.show_timeline {
        ui.add_space(4.0_f32);
        draw_timeline_drawer(ui, engine, snap, state, timeline_h, total_w);
    }

    draw_connect_modal(ui.ctx(), state);
}

fn draw_branching_strip(ui: &mut Ui, snap: &EditorSnapshot, state: &mut PixelLabState) {
    let is_main = snap.project.active_version_id == "main";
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
                    RichText::new(&snap.project.active_version_label)
                        .strong()
                        .size(11.0_f32)
                        .color(TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new(format!(
                        "owner: {} | host: {}",
                        snap.project
                            .owner_label
                            .as_deref()
                            .unwrap_or(snap.project.host_id.as_str()),
                        snap.project.host_id
                    ))
                    .monospace()
                    .size(9.5_f32)
                    .color(TEXT_MUTED),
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
    let frame_strip_h = if state.frame_view_enabled {
        62.0_f32
    } else {
        0.0_f32
    };
    let transport_h = 30.0_f32;
    let tools_h = 30.0_f32;
    let viewer_h = (height - frame_strip_h - transport_h - tools_h - 18.0_f32).max(150.0_f32);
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

    // 16:9 letterboxed live viewer.
    let target_aspect = 16.0_f32 / 9.0_f32;
    let mut frame_w = viewer_rect.width() - 20.0_f32;
    let mut frame_h = frame_w / target_aspect;
    if frame_h > viewer_rect.height() - 16.0_f32 {
        frame_h = (viewer_rect.height() - 16.0_f32).max(84.0_f32);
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
    let overlay = ui.painter_at(frame_rect);
    overlay.rect_stroke(
        frame_rect,
        CornerRadius::ZERO,
        Stroke::new(1.0_f32, BORDER_STRONG),
        StrokeKind::Inside,
    );
    overlay.text(
        Pos2::new(frame_rect.left() + 8.0_f32, frame_rect.top() + 7.0_f32),
        Align2::LEFT_TOP,
        format!(
            "{} | {}",
            snap.project.name, snap.project.active_version_label
        ),
        FontId::proportional(10.5_f32),
        Color32::WHITE,
    );
    overlay.text(
        Pos2::new(frame_rect.left() + 8.0_f32, frame_rect.top() + 21.0_f32),
        Align2::LEFT_TOP,
        format!("host: {}", snap.project.host_id),
        FontId::monospace(9.0_f32),
        Color32::from_rgb(210, 215, 225),
    );
    overlay.text(
        Pos2::new(frame_rect.right() - 8.0_f32, frame_rect.bottom() - 7.0_f32),
        Align2::RIGHT_BOTTOM,
        format!(
            "{} \u{00b7} {} fps",
            snap.timecode, snap.project.timeline.fps
        ),
        FontId::monospace(10.0_f32),
        Color32::WHITE,
    );

    ui.add_space(3.0_f32);

    let icon_btn =
        |ui: &mut Ui, tip: &str, active: bool, draw: &dyn Fn(&egui::Painter, Rect, Color32)| {
            let (r, resp) = ui.allocate_exact_size(Vec2::new(24.0_f32, 22.0_f32), Sense::click());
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

    // Transport icons + Timeline toggle.
    egui::Frame::NONE
        .fill(BG_BAR)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(egui::Margin::symmetric(6, 3))
        .show(ui, |ui| {
            ui.set_min_height(transport_h - 6.0_f32);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0_f32;
                if icon_btn(ui, "Jump to start", false, &|p, r, c| {
                    crate::icons::draw_transport_icon(
                        p,
                        crate::icons::TransportIcon::JumpStart,
                        r.center(),
                        13.0_f32,
                        c,
                    );
                }) {
                    engine.set_playhead(0);
                }
                if icon_btn(ui, "Step back 1 frame (Left)", false, &|p, r, c| {
                    p.text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        "-1f",
                        FontId::monospace(8.5_f32),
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
                            13.0_f32,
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
                        12.0_f32,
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
                        "+1f",
                        FontId::monospace(8.5_f32),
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
                        13.0_f32,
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
                if icon_btn(ui, "Frame View", state.frame_view_enabled, &|p, r, c| {
                    p.rect_stroke(
                        Rect::from_center_size(r.center(), Vec2::new(13.0_f32, 9.0_f32)),
                        CornerRadius::same(1),
                        Stroke::new(1.2_f32, c),
                        StrokeKind::Inside,
                    );
                    p.line_segment(
                        [
                            Pos2::new(r.center().x - 4.0_f32, r.center().y),
                            Pos2::new(r.center().x + 4.0_f32, r.center().y),
                        ],
                        Stroke::new(1.0_f32, c),
                    );
                }) {
                    state.frame_view_enabled = !state.frame_view_enabled;
                }
                ui.separator();
                ui.label(
                    RichText::new(format!("{} / {}", snap.timecode, snap.total_timecode))
                        .monospace()
                        .size(10.0_f32)
                        .color(TEXT_SECONDARY),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let arrow = if state.show_timeline {
                        "\u{25b4}"
                    } else {
                        "\u{25be}"
                    };
                    if ui
                        .selectable_label(state.show_timeline, format!("Timeline {arrow}"))
                        .on_hover_text("Show or hide the audio + video timeline drawer")
                        .clicked()
                    {
                        state.show_timeline = !state.show_timeline;
                    }
                });
            });
        });

    ui.add_space(2.0_f32);

    // Tool capsules.
    egui::Frame::NONE
        .fill(BG_BAR)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(egui::Margin::symmetric(6, 3))
        .show(ui, |ui| {
            ui.set_min_height(tools_h - 6.0_f32);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0_f32;
                let active_tool = snap.active_tool;
                for (label, tool) in [
                    ("Select", Some(Tool::Select)),
                    ("Blade", Some(Tool::Blade)),
                    ("Trim", None),
                    ("Split", None),
                    ("Speed", None),
                    ("Crop/Transform", None),
                    ("FX/Color", None),
                ] {
                    let selected = match tool {
                        Some(Tool::Select) => active_tool == Tool::Select && label == "Select",
                        Some(Tool::Blade) => active_tool == Tool::Blade,
                        _ => false,
                    };
                    let btn = egui::Button::new(
                        RichText::new(label)
                            .size(9.5_f32)
                            .color(if selected { Color32::WHITE } else { TEXT_SECONDARY }),
                    )
                    .corner_radius(CornerRadius::same(10))
                    .fill(if selected { BG_TAB_ACTIVE } else { BG_PANEL });
                    if ui.add(btn).clicked() {
                        match label {
                            "Select" => engine.apply_action(Action::SelectTool {
                                tool: Tool::Select,
                            }),
                            "Blade" => engine.apply_action(Action::SelectTool {
                                tool: Tool::Blade,
                            }),
                            "Trim" => {
                                engine.apply_action(Action::SelectTool {
                                    tool: Tool::Select,
                                });
                                state.status_message =
                                    "Trim: drag a clip in the timeline to move it; use selection handles to adjust edges".to_owned();
                            }
                            "Split" => engine.apply_action(Action::SplitAtPlayhead),
                            "Speed" => {
                                if let Some(clip) = snap.project.timeline.tracks.iter()
                                    .flat_map(|t| t.clips.iter())
                                    .find(|c| Some(c.id) == snap.selected_clip_id)
                                {
                                    let mut tr = clip.transform.clone();
                                    tr.speed = if tr.speed < 1.0_f32 {
                                        1.0_f32
                                    } else if tr.speed < 1.5_f32 {
                                        1.5_f32
                                    } else if tr.speed < 2.0_f32 {
                                        2.0_f32
                                    } else {
                                        0.5_f32
                                    };
                                    let sp = tr.speed;
                                    engine.update_selected_transform(tr);
                                    state.status_message = format!("Speed set to {sp:.1}x");
                                } else {
                                    state.status_message = "Select a clip to change speed".to_owned();
                                }
                            }
                            "Crop/Transform" => {
                                engine.apply_action(Action::SelectTool {
                                    tool: Tool::Select,
                                });
                                state.status_message =
                                    "Crop/Transform: select a clip and adjust in Edit inspector for frame-accurate control".to_owned();
                            }
                            "FX/Color" => {
                                engine.apply_action(Action::SwitchPage { page: Page::Color });
                            }
                            _ => {}
                        }
                    }
                }
            });
        });

    if state.frame_view_enabled {
        ui.add_space(2.0_f32);
        draw_frame_view_strip(ui, engine, snap, frame_strip_h - 4.0_f32);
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
        .inner_margin(egui::Margin::symmetric(5, 3))
        .show(ui, |ui| {
            ui.set_min_height(height);
            ScrollArea::horizontal()
                .id_salt("pixel_lab_frame_strip")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for idx in 0..count {
                            let frame = (total_frames * idx) / (count - 1).max(1);
                            let near = (tl.playhead_frame - frame).abs()
                                <= (total_frames / count / 2).max(1);
                            let (card_rect, resp) = ui.allocate_exact_size(
                                Vec2::new(84.0_f32, (height - 6.0_f32).max(28.0_f32)),
                                Sense::click(),
                            );
                            let p = ui.painter_at(card_rect);
                            p.rect_filled(card_rect, CornerRadius::same(2), BG_CANVAS);
                            p.rect_stroke(
                                card_rect,
                                CornerRadius::same(2),
                                Stroke::new(
                                    if near { 1.4_f32 } else { 1.0_f32 },
                                    if near { ACCENT_ORANGE } else { BORDER_STRONG },
                                ),
                                StrokeKind::Inside,
                            );
                            p.text(
                                Pos2::new(card_rect.left() + 5.0_f32, card_rect.top() + 4.0_f32),
                                Align2::LEFT_TOP,
                                format!("F{frame:04}"),
                                FontId::monospace(8.0_f32),
                                if near { TEXT_PRIMARY } else { TEXT_MUTED },
                            );
                            p.text(
                                Pos2::new(
                                    card_rect.right() - 5.0_f32,
                                    card_rect.bottom() - 4.0_f32,
                                ),
                                Align2::RIGHT_BOTTOM,
                                tc.format_frames(frame),
                                FontId::monospace(8.0_f32),
                                TEXT_SECONDARY,
                            );
                            if resp.clicked() {
                                engine.set_playhead(frame);
                            }
                            ui.add_space(3.0_f32);
                        }
                    });
                });
        });
}

fn draw_assistant_panel(
    ui: &mut Ui,
    state: &mut PixelLabState,
    engine: &mut EditorEngine,
    book: &mut VersionBook,
    height: f32,
) {
    if !state.assistant_open {
        ui.vertical_centered(|ui| {
            if ui
                .small_button(">")
                .on_hover_text("Open chat panel")
                .clicked()
            {
                state.assistant_open = true;
            }
        });
        return;
    }

    // Header with corner close button.
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Assistant")
                .strong()
                .size(11.5_f32)
                .color(TEXT_PRIMARY),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .small_button("×")
                .on_hover_text("Close chat panel")
                .clicked()
            {
                state.assistant_open = false;
            }
        });
    });

    // Inline video model selector + hardware fit badge + connected providers.
    let hw = state.hardware();
    let selected_name = state.selected_model().map_or("No video model", |m| m.name);
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("pixel_lab_model_selector")
            .selected_text(RichText::new(selected_name).size(10.0_f32))
            .width(150.0_f32)
            .show_ui(ui, |ui| {
                for m in VIDEO_MODEL_CATALOG {
                    let fit = check_video_model_fit(m, &hw);
                    ui.selectable_value(
                        &mut state.selected_model_id,
                        m.id.to_owned(),
                        format!("{} - {}", m.name, fit.label()),
                    );
                }
            });
        if let Some(m) = state.selected_model() {
            let fit = check_video_model_fit(m, &hw);
            let col = match fit {
                ModelFit::CanRun => ACCENT_GREEN,
                ModelFit::TightFit => ACCENT_AMBER,
                ModelFit::NeedsStudioHardware => TEXT_MUTED,
            };
            ui.label(RichText::new(fit.label()).size(9.0_f32).color(col));
        }
    });
    let provider_line = if state.connected_providers.is_empty() {
        "Providers: not connected (use /connect)".to_owned()
    } else {
        format!("Connected: {}", state.connected_providers.join(", "))
    };
    ui.label(RichText::new(provider_line).size(9.0_f32).color(TEXT_MUTED));
    ui.separator();

    // Agent cards.
    let mut stop_id: Option<String> = None;
    let mut open_version: Option<String> = None;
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
            .inner_margin(egui::Margin::same(5))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&agent.name)
                            .strong()
                            .size(10.0_f32)
                            .color(TEXT_PRIMARY),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(&agent.state_label)
                                .size(9.0_f32)
                                .color(state_col),
                        );
                    });
                });
                let (bar_rect, _) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width().max(40.0_f32), 3.0_f32),
                    Sense::hover(),
                );
                ui.painter()
                    .rect_filled(bar_rect, CornerRadius::same(2), BG_VIEWER);
                let fill_w = bar_rect.width() * agent.progress.clamp(0.0_f32, 1.0_f32);
                ui.painter().rect_filled(
                    Rect::from_min_size(bar_rect.left_top(), Vec2::new(fill_w, bar_rect.height())),
                    CornerRadius::same(2),
                    state_col,
                );
                ui.horizontal(|ui| {
                    if agent.active && ui.small_button("Stop").clicked() {
                        stop_id = Some(agent.id.clone());
                    }
                    if ui.small_button("Open Version").clicked() {
                        open_version = Some(agent.version_label.clone());
                    }
                });
            });
        ui.add_space(3.0_f32);
    }
    if let Some(id) = stop_id
        && let Some(agent) = state.agents.iter_mut().find(|a| a.id == id)
    {
        agent.active = false;
        agent.state_label = "Stopped".to_owned();
        state.status_message = format!("Stopped {}", agent.name);
    }
    if let Some(label) = open_version {
        let target = book
            .versions
            .iter()
            .find(|v| v.label == label)
            .map(|v| v.id.clone());
        if let Some(id) = target {
            book.switch_to(engine, &id);
            state.status_message = book.status.clone();
        }
    }

    ui.separator();

    // Chat history.
    let chat_h = (height - 300.0_f32).max(70.0_f32);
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
                ui.label(RichText::new(&entry.sender).size(9.0_f32).color(col));
                ui.label(
                    RichText::new(&entry.text)
                        .size(10.0_f32)
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(3.0_f32);
            }
        });

    ui.separator();

    // Composer: model context chip + suggestions + text + mic + send.
    ui.horizontal_wrapped(|ui| {
        for chip in ["Clean up audio", "Add captions", "Tighten cuts"] {
            let btn = egui::Button::new(RichText::new(chip).size(9.5_f32))
                .corner_radius(CornerRadius::same(12))
                .fill(BG_BAR);
            if ui.add(btn).clicked() {
                state.submit_prompt(chip.to_owned(), engine, book);
            }
        }
    });
    ui.add_space(3.0_f32);

    let send_enter =
        ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift && !i.modifiers.ctrl);
    let text_resp = ui.add(
        egui::TextEdit::multiline(&mut state.chat_input)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .hint_text("Type /connect, /model, /version, /help, or describe an edit..."),
    );
    ui.horizontal(|ui| {
        if ui
            .small_button("Mic")
            .on_hover_text("Voice input placeholder")
            .clicked()
        {
            state.status_message = "Voice input placeholder - not connected yet".to_owned();
        }
        ui.label(RichText::new(selected_name).size(8.5_f32).color(TEXT_MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let send_clicked = ui.small_button("Send").clicked();
            if send_clicked || (text_resp.has_focus() && send_enter) {
                let prompt = std::mem::take(&mut state.chat_input);
                state.submit_prompt(prompt, engine, book);
            }
        });
    });
}

/// Collapsible audio + video timeline drawer backed by the shared `EditorEngine` timeline.
fn draw_timeline_drawer(
    ui: &mut Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    state: &mut PixelLabState,
    height: f32,
    width: f32,
) {
    egui::Frame::NONE
        .fill(BG_LANE)
        .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
        .inner_margin(egui::Margin::same(0))
        .show(ui, |ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
            let p = ui.painter_at(rect);
            p.rect_filled(rect, CornerRadius::same(2), BG_LANE);
            p.rect_stroke(
                rect,
                CornerRadius::same(2),
                Stroke::new(1.0_f32, BORDER_STRONG),
                StrokeKind::Inside,
            );
            let tl = &snap.project.timeline;
            let fps = tl.fps.max(1);
            let tc = Timecode { fps };
            let hdr_w = 136.0_f32;
            let ruler_h = 22.0_f32;
            let lane_left = rect.left() + hdr_w;
            let lane_w = (rect.width() - hdr_w).max(80.0_f32);

            // Header corner + timeline zoom readout.
            p.rect_filled(
                Rect::from_min_size(rect.min, Vec2::new(hdr_w, ruler_h)),
                CornerRadius::ZERO,
                BG_HEADER,
            );
            p.text(
                Pos2::new(rect.left() + 8.0_f32, rect.top() + 11.0_f32),
                Align2::LEFT_CENTER,
                format!("{} | {:.1}x", snap.timecode, state.timeline_zoom),
                FontId::monospace(9.0_f32),
                TEXT_PRIMARY,
            );
            p.line_segment(
                [
                    Pos2::new(lane_left, rect.top()),
                    Pos2::new(lane_left, rect.bottom()),
                ],
                Stroke::new(1.0_f32, BORDER_STRONG),
            );

            let base_frames = (tl.total_duration_frames().max(24)) as f32;
            let hover_in_tl = ui
                .input(|i| i.pointer.hover_pos())
                .is_some_and(|pos| rect.contains(pos));
            let ph = tl.playhead_frame as f32;
            if hover_in_tl {
                let zoom_d = ui.input(|i| i.zoom_delta());
                let ctrl_scroll = ui.input(|i| {
                    if i.modifiers.ctrl {
                        i.raw_scroll_delta.y
                    } else {
                        0.0_f32
                    }
                });
                let factor = if (zoom_d - 1.0_f32).abs() > 1e-3_f32 {
                    zoom_d
                } else if ctrl_scroll.abs() > 0.1_f32 {
                    (1.0_f32 + ctrl_scroll * 0.004_f32).clamp(0.7_f32, 1.4_f32)
                } else {
                    1.0_f32
                };
                if (factor - 1.0_f32).abs() > 1e-3_f32 {
                    // Pin the playhead's screen position while zooming.
                    let old_vis = (base_frames / state.timeline_zoom.max(0.25_f32)).max(12.0_f32);
                    let ratio =
                        ((ph - state.timeline_scroll_frames) / old_vis).clamp(0.0_f32, 1.0_f32);
                    state.timeline_zoom = (state.timeline_zoom * factor).clamp(0.5_f32, 12.0_f32);
                    let new_vis = (base_frames / state.timeline_zoom.max(0.25_f32)).max(12.0_f32);
                    state.timeline_scroll_frames = ph - ratio * new_vis;
                }
                // Two-finger horizontal pan (smooth scroll delta X).
                let pan_x = ui.input(|i| i.smooth_scroll_delta.x);
                if pan_x.abs() > 0.01_f32 {
                    let vis = (base_frames / state.timeline_zoom.max(0.25_f32)).max(12.0_f32);
                    state.timeline_scroll_frames += -(pan_x / lane_w) * vis;
                }
            }
            let total_frames = (base_frames / state.timeline_zoom.max(0.25_f32)).max(12.0_f32);
            let max_scroll = (base_frames - total_frames).max(0.0_f32);
            state.timeline_scroll_frames = state.timeline_scroll_frames.clamp(0.0_f32, max_scroll);
            let scroll_frames = state.timeline_scroll_frames;

            // Ruler.
            let ruler_rect =
                Rect::from_min_size(Pos2::new(lane_left, rect.top()), Vec2::new(lane_w, ruler_h));
            p.rect_filled(ruler_rect, CornerRadius::ZERO, BG_HEADER);
            p.line_segment(
                [
                    Pos2::new(rect.left(), rect.top() + ruler_h),
                    Pos2::new(rect.right(), rect.top() + ruler_h),
                ],
                Stroke::new(1.0_f32, BORDER_STRONG),
            );
            let ruler_resp = ui.interact(
                ruler_rect,
                ui.id().with("pixel_lab_tl_ruler"),
                Sense::click_and_drag(),
            );
            let mut scrub_frame: Option<i64> = None;
            if (ruler_resp.clicked() || ruler_resp.dragged())
                && let Some(pos) = ruler_resp.interact_pointer_pos()
            {
                let ratio = ((pos.x - lane_left) / lane_w).clamp(0.0_f32, 1.0_f32);
                scrub_frame = Some((scroll_frames + ratio * total_frames).round() as i64);
            }

            let step_secs = (total_frames / fps as f32 / 8.0_f32).ceil().max(1.0_f32) as i64;
            let major_step = step_secs * i64::from(fps);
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
                            Pos2::new(tx, ruler_rect.bottom() - 7.0_f32),
                            Pos2::new(tx, ruler_rect.bottom()),
                        ],
                        Stroke::new(1.0_f32, TEXT_MUTED),
                    );
                    if tx + 58.0_f32 <= lane_left + lane_w {
                        p.text(
                            Pos2::new(tx + 3.0_f32, ruler_rect.top() + 5.0_f32),
                            Align2::LEFT_TOP,
                            tc.format_frames(tf),
                            FontId::monospace(8.0_f32),
                            TEXT_MUTED,
                        );
                    }
                }
                tf += major_step;
            }

            let tracks_len = tl.tracks.len().max(1);
            let row_top = rect.top() + ruler_h + 1.0_f32;
            let row_h =
                ((height - ruler_h - 2.0_f32) / tracks_len as f32).clamp(22.0_f32, 42.0_f32);
            let tracks_bottom = row_top + row_h * tl.tracks.len() as f32;
            let mut clicked_clip: Option<u64> = None;
            let mut blade_op: Option<(i64, u64)> = None;
            let mut move_op: Option<(u64, i64)> = None;
            let mut move_track_op: Option<(u64, u64, i64)> = None;
            let mut move_new_track_op: Option<(u64, i64, bool)> = None;
            let mut toggle_mute: Option<u64> = None;
            let mut toggle_solo: Option<u64> = None;
            let mut toggle_lock: Option<u64> = None;
            let pointer_pos = ui.input(|i| i.pointer.hover_pos());
            let blade_mode = snap.active_tool == Tool::Blade;
            let lane_clip_rect = Rect::from_min_max(
                Pos2::new(lane_left, rect.top()),
                Pos2::new(lane_left + lane_w, rect.bottom()),
            );
            let lp = ui.painter_at(lane_clip_rect);

            for (ti, track) in tl.tracks.iter().enumerate() {
                let ry = row_top + ti as f32 * row_h;
                let row_rect = Rect::from_min_size(
                    Pos2::new(rect.left(), ry),
                    Vec2::new(rect.width(), row_h - 1.0_f32),
                );
                p.rect_filled(
                    row_rect,
                    CornerRadius::ZERO,
                    if ti % 2 == 0 { BG_LANE } else { BG_CANVAS },
                );
                let stripe = match track.kind {
                    TrackKind::Video => ACCENT_BLUE,
                    TrackKind::Audio => ACCENT_GREEN,
                };
                p.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(rect.left(), ry),
                        Vec2::new(3.0_f32, row_h - 1.0_f32),
                    ),
                    CornerRadius::ZERO,
                    stripe,
                );
                p.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(rect.left(), ry),
                        Vec2::new(hdr_w, row_h - 1.0_f32),
                    ),
                    CornerRadius::ZERO,
                    BG_PANEL,
                );
                p.text(
                    Pos2::new(rect.left() + 8.0_f32, ry + row_h * 0.5_f32),
                    Align2::LEFT_CENTER,
                    &track.name,
                    FontId::proportional(9.0_f32),
                    if track.locked {
                        TEXT_MUTED
                    } else {
                        TEXT_PRIMARY
                    },
                );

                // Mute / Solo / Lock mini controls.
                let btn_y = ry + row_h * 0.5_f32;
                let buttons = [
                    (
                        "M",
                        rect.left() + hdr_w - 58.0_f32,
                        track.muted,
                        ACCENT_AMBER,
                    ),
                    ("S", rect.left() + hdr_w - 39.0_f32, track.solo, ACCENT_CYAN),
                    (
                        "L",
                        rect.left() + hdr_w - 20.0_f32,
                        track.locked,
                        ACCENT_RED,
                    ),
                ];
                for (label, bx, on, col) in buttons {
                    let brect =
                        Rect::from_center_size(Pos2::new(bx, btn_y), Vec2::new(16.0_f32, 14.0_f32));
                    let enabled = label != "S" || track.kind == TrackKind::Audio;
                    let bid = ui.id().with(("pixel_lab_track_btn", track.id, label));
                    let bresp = ui.interact(
                        brect,
                        bid,
                        if enabled {
                            Sense::click()
                        } else {
                            Sense::hover()
                        },
                    );
                    p.rect_filled(
                        brect,
                        CornerRadius::same(2),
                        if on {
                            col.gamma_multiply(0.35_f32)
                        } else {
                            BG_VIEWER
                        },
                    );
                    p.rect_stroke(
                        brect,
                        CornerRadius::same(2),
                        Stroke::new(1.0_f32, if on { col } else { BORDER_STRONG }),
                        StrokeKind::Inside,
                    );
                    p.text(
                        brect.center(),
                        Align2::CENTER_CENTER,
                        label,
                        FontId::monospace(8.0_f32),
                        if on { col } else { TEXT_MUTED },
                    );
                    if bresp.clicked() {
                        match label {
                            "M" => toggle_mute = Some(track.id),
                            "S" if enabled => toggle_solo = Some(track.id),
                            "L" => toggle_lock = Some(track.id),
                            _ => {}
                        }
                    }
                }

                // Clips on this track.
                for clip in &track.clips {
                    let x0 = lane_left
                        + ((clip.start_frame as f32 - scroll_frames) / total_frames) * lane_w;
                    let cw = ((clip.duration_frames as f32 / total_frames) * lane_w).max(6.0_f32);
                    let crect = Rect::from_min_size(
                        Pos2::new(x0, ry + 2.0_f32),
                        Vec2::new(cw, (row_h - 5.0_f32).max(8.0_f32)),
                    );
                    if crect.right() < lane_left || crect.left() > lane_left + lane_w {
                        continue;
                    }
                    // Clamp hit-testing and painting to the lane area so clips never cover track controls.
                    let hit_rect = Rect::from_min_max(
                        Pos2::new(crect.left().max(lane_left), crect.top()),
                        Pos2::new(crect.right().min(lane_left + lane_w), crect.bottom()),
                    );
                    if hit_rect.width() < 2.0_f32 {
                        continue;
                    }
                    let base_col = theme::parse_hex_color(&clip.color_hex, stripe);
                    lp.rect_filled(
                        crect,
                        CornerRadius::same(2),
                        base_col.gamma_multiply(0.82_f32),
                    );
                    // Audio waveform preview inside audio clips.
                    if track.kind == TrackKind::Audio {
                        let samples = 16_usize;
                        let wave_rect = crect.shrink2(Vec2::new(2.0_f32, 5.0_f32));
                        let mid = wave_rect.center().y;
                        let step = wave_rect.width() / samples as f32;
                        for s in 0..samples {
                            let seed = (clip.id.wrapping_mul(31) + s as u64 * 17) % 100;
                            let amp = ((seed as f32) / 100.0_f32 * 0.45_f32 + 0.1_f32)
                                * wave_rect.height();
                            let sx = wave_rect.left() + s as f32 * step;
                            lp.line_segment(
                                [Pos2::new(sx, mid - amp), Pos2::new(sx, mid + amp)],
                                Stroke::new(
                                    1.0_f32,
                                    Color32::from_rgba_unmultiplied(255, 255, 255, 90),
                                ),
                            );
                        }
                    }
                    let dur_label = format!("{}f", clip.duration_frames);
                    let label = if cw > 76.0_f32 {
                        format!("{}  {dur_label}", clip.name)
                    } else {
                        dur_label
                    };
                    lp.text(
                        Pos2::new(crect.left() + 4.0_f32, crect.center().y),
                        Align2::LEFT_CENTER,
                        label,
                        FontId::proportional(8.5_f32),
                        Color32::WHITE,
                    );
                    if snap.selected_clip_id == Some(clip.id) {
                        lp.rect_stroke(
                            crect,
                            CornerRadius::same(2),
                            Stroke::new(1.5_f32, ACCENT_ORANGE),
                            StrokeKind::Inside,
                        );
                    }
                    let cresp = ui.interact(
                        hit_rect,
                        ui.id().with(("pixel_lab_clip", clip.id)),
                        Sense::click_and_drag(),
                    );
                    if (cresp.hovered() || cresp.dragged()) && blade_mode {
                        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                        if let Some(hpos) = pointer_pos
                            && hit_rect.contains(hpos)
                        {
                            lp.line_segment(
                                [Pos2::new(hpos.x, ry), Pos2::new(hpos.x, ry + row_h)],
                                Stroke::new(1.5_f32, ACCENT_RED),
                            );
                            let badge = Rect::from_min_size(
                                Pos2::new(hpos.x + 4.0_f32, hpos.y - 15.0_f32),
                                Vec2::new(32.0_f32, 12.0_f32),
                            );
                            lp.rect_filled(badge, CornerRadius::same(2), ACCENT_RED);
                            lp.text(
                                badge.center(),
                                Align2::CENTER_CENTER,
                                "CUT",
                                FontId::monospace(7.5_f32),
                                Color32::WHITE,
                            );
                        }
                    }
                    if cresp.clicked() {
                        if blade_mode {
                            if let Some(pos) = cresp.interact_pointer_pos() {
                                let ratio = ((pos.x - lane_left) / lane_w).clamp(0.0_f32, 1.0_f32);
                                blade_op = Some((
                                    (scroll_frames + ratio * total_frames).round() as i64,
                                    clip.id,
                                ));
                            }
                        } else {
                            clicked_clip = Some(clip.id);
                        }
                    }
                    if cresp.drag_stopped() && !track.locked {
                        let df = (cresp.drag_delta().x / lane_w) * total_frames;
                        let snapped =
                            engine.snap_frame((clip.start_frame + df.round() as i64).max(0), 4);
                        let ptr = cresp
                            .interact_pointer_pos()
                            .or_else(|| ui.input(|i| i.pointer.latest_pos()));
                        if ptr.is_some_and(|pos| pos.y < row_top - 2.0_f32) {
                            move_new_track_op = Some((clip.id, snapped, true));
                        } else if ptr.is_some_and(|pos| pos.y > tracks_bottom + 2.0_f32) {
                            move_new_track_op = Some((clip.id, snapped, false));
                        } else if let Some(pos) = ptr {
                            let rel_y = pos.y - row_top;
                            let target_idx = (rel_y / row_h).floor() as isize;
                            if target_idx >= 0
                                && let Some(target) = tl.tracks.get(target_idx as usize)
                                && target.id != track.id
                                && !target.locked
                                && target.kind == track.kind
                            {
                                move_track_op = Some((clip.id, target.id, snapped));
                            } else if snapped != clip.start_frame {
                                move_op = Some((clip.id, snapped));
                            }
                        } else if snapped != clip.start_frame {
                            move_op = Some((clip.id, snapped));
                        }
                    }
                }
            }

            // Playhead line and handle.
            let ph_x =
                lane_left + (((ph - scroll_frames) / total_frames) * lane_w).clamp(0.0_f32, lane_w);
            p.line_segment(
                [
                    Pos2::new(ph_x, rect.top() + ruler_h),
                    Pos2::new(ph_x, rect.bottom()),
                ],
                Stroke::new(1.5_f32, Color32::WHITE),
            );
            p.line_segment(
                [
                    Pos2::new(ph_x, rect.top() + 3.0_f32),
                    Pos2::new(ph_x, rect.top() + ruler_h),
                ],
                Stroke::new(1.5_f32, ACCENT_RED),
            );
            p.rect_filled(
                Rect::from_center_size(
                    Pos2::new(ph_x, rect.top() + ruler_h - 1.0_f32),
                    Vec2::new(9.0_f32, 9.0_f32),
                ),
                CornerRadius::same(1),
                ACCENT_RED,
            );

            if let Some(frame) = scrub_frame {
                engine.scrub_playhead(frame, 0.0);
            }
            if let Some((frame, cid)) = blade_op {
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
            if let Some(tid) = toggle_solo {
                engine.toggle_track_solo(tid);
            }
            if let Some(tid) = toggle_lock {
                engine.toggle_track_lock(tid);
            }
            if let Some((cid, new_start, above)) = move_new_track_op {
                let _ = engine.move_clip_to_new_track(cid, new_start, above);
            } else if let Some((cid, tid, new_start)) = move_track_op {
                let _ = engine.move_clip_to_track(cid, tid, new_start);
            } else if let Some((cid, new_start)) = move_op {
                engine.move_clip(cid, new_start, None);
            }
        });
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
                    egui::ComboBox::from_id_salt("pixel_lab_connect_provider")
                        .selected_text(state.connect_modal.provider.as_str())
                        .show_ui(ui, |ui| {
                            for p in ProviderId::ALL {
                                let name = p.display_name().to_owned();
                                ui.selectable_value(
                                    &mut state.connect_modal.provider,
                                    name.clone(),
                                    name,
                                );
                            }
                        });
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
            let hw =
                HardwareProfile::detect(state.connect_modal.ram_gb, state.connect_modal.vram_gb);
            let mut selected_model: Option<String> = None;
            let mut open_hf_url: Option<&'static str> = None;
            egui::ScrollArea::vertical()
                .id_salt("pixel_lab_video_models")
                .max_height(130.0_f32)
                .show(ui, |ui| {
                    for m in VIDEO_MODEL_CATALOG {
                        let fit = check_video_model_fit(m, &hw);
                        let fit_col = match fit {
                            ModelFit::CanRun => ACCENT_GREEN,
                            ModelFit::TightFit => ACCENT_AMBER,
                            ModelFit::NeedsStudioHardware => TEXT_MUTED,
                        };
                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(
                                    state.selected_model_id == m.id,
                                    RichText::new(format!("{} ({})", m.name, m.params_label))
                                        .size(10.5_f32)
                                        .color(TEXT_PRIMARY),
                                )
                                .clicked()
                            {
                                selected_model = Some(m.id.to_owned());
                            }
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
            if let Some(id) = selected_model {
                state.selected_model_id = id;
            }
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
                    let provider = state.connect_modal.provider.clone();
                    if !state
                        .connected_providers
                        .iter()
                        .any(|p| p.eq_ignore_ascii_case(&provider))
                    {
                        state.connected_providers.push(provider.clone());
                    }
                    state.connect_modal.api_key_input.clear();
                    state.connect_modal.status = format!(
                        "Connected {} ({})",
                        provider, state.connect_modal.model_tier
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

#[cfg(test)]
mod tests {
    use super::{SlashCommand, parse_slash_command};

    #[test]
    fn slash_commands_parse_connect_model_version_branch_and_help() {
        assert_eq!(parse_slash_command("/connect"), Some(SlashCommand::Connect));
        assert_eq!(
            parse_slash_command("  /model  "),
            Some(SlashCommand::Model(None))
        );
        assert_eq!(
            parse_slash_command("/model LTX-Video"),
            Some(SlashCommand::Model(Some("LTX-Video".to_owned())))
        );
        assert_eq!(
            parse_slash_command("/version"),
            Some(SlashCommand::Version(None))
        );
        assert_eq!(
            parse_slash_command("/version Main"),
            Some(SlashCommand::Version(Some("Main".to_owned())))
        );
        // `/branch` remains permanently supported as an alias for `/version`.
        assert_eq!(
            parse_slash_command("/branch"),
            Some(SlashCommand::Version(None))
        );
        assert_eq!(
            parse_slash_command("/BRANCH Tighten Cuts"),
            Some(SlashCommand::Version(Some("Tighten Cuts".to_owned())))
        );
        assert_eq!(parse_slash_command("/help"), Some(SlashCommand::Help));
    }

    #[test]
    fn slash_commands_reject_plain_text_and_unknown_commands() {
        assert_eq!(parse_slash_command("clean up audio"), None);
        assert_eq!(parse_slash_command("/unknown"), None);
        assert_eq!(parse_slash_command(""), None);
    }
}
