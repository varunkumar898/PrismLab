use crate::preview::PreviewTexture;
use crate::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2,
};
use nle_core::{Action, EditorEngine, EditorSnapshot, Timecode, Tool, TrackKind};

#[derive(Debug)]
pub struct CutPageState {
    pub active_left_tab: usize, // 0=Media Pool, 1=Sync Bin, 2=Transitions, 3=Titles, 4=Effects, 5=Keyframes
    pub viewer_mode: usize,     // 0=Source Clip, 1=Source Tape, 2=Timeline
    pub show_mixer: bool,
    pub show_inspector: bool,
    pub loop_playback: bool,
    pub search_query: String,
    pub show_parameters: bool,
    pub pool_ratio: f32,
    pub upper_ratio: f32,
    pub preview: PreviewTexture,
}

impl Default for CutPageState {
    fn default() -> Self {
        Self::new()
    }
}

impl CutPageState {
    pub fn new() -> Self {
        Self {
            active_left_tab: 0,
            viewer_mode: 2,
            show_mixer: false,
            show_inspector: false,
            loop_playback: false,
            search_query: String::new(),
            show_parameters: true,
            pool_ratio: 0.36_f32,
            upper_ratio: 0.48_f32,
            preview: PreviewTexture::default(),
        }
    }
}

pub fn draw_cut_toolbar(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    state: &mut CutPageState,
    snap: &EditorSnapshot,
) {
    ui.horizontal_centered(|ui| {
        let tabs = [
            "Media Pool",
            "Sync Bin",
            "Transitions",
            "Titles",
            "Effects",
            "Keyframes",
        ];
        for (i, label) in tabs.iter().enumerate() {
            let active = state.active_left_tab == i;
            let resp = ui
                .selectable_label(
                    active,
                    egui::RichText::new(*label).size(11.0_f32).color(if active {
                        Color32::WHITE
                    } else {
                        theme::TEXT_SECONDARY
                    }),
                )
                .on_hover_text(format!("Open {label} browser"));
            if resp.clicked() {
                state.active_left_tab = i;
            }
            if active {
                ui.painter().line_segment(
                    [
                        Pos2::new(resp.rect.left(), resp.rect.bottom() + 1.0_f32),
                        Pos2::new(resp.rect.right(), resp.rect.bottom() + 1.0_f32),
                    ],
                    Stroke::new(2.0_f32, theme::ACCENT_RED),
                );
            }
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .selectable_label(state.show_inspector, "Inspector")
                .clicked()
            {
                state.show_inspector = !state.show_inspector;
            }
            if ui.selectable_label(state.show_mixer, "Mixer").clicked() {
                state.show_mixer = !state.show_mixer;
            }
            if ui
                .selectable_label(false, "Full Screen")
                .on_hover_text("Toggle fullscreen monitor view")
                .clicked()
            {
                let is_fs = ui.ctx().input(|i| i.viewport().fullscreen.unwrap_or(false));
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Fullscreen(!is_fs));
            }
            if ui
                .small_button("Quick Export")
                .on_hover_text("Open Deliver page to export")
                .clicked()
            {
                engine.apply_action(Action::SwitchPage {
                    page: nle_core::Page::Deliver,
                });
            }
            ui.separator();
            let title_text = if snap.dirty {
                format!("{}  |  Edited", snap.project.name)
            } else {
                snap.project.name.clone()
            };
            ui.label(
                egui::RichText::new(title_text)
                    .size(11.0_f32)
                    .color(theme::TEXT_SECONDARY),
            );
        });
    });
}

pub fn draw_cut_page(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    state: &mut CutPageState,
) {
    let tl = &snap.project.timeline;
    let tc = Timecode { fps: tl.fps };
    let avail = ui.available_size();
    let params_h = if state.show_parameters {
        26.0_f32
    } else {
        0.0_f32
    };
    let strip_h = 30.0_f32;
    let upper_h = ((avail.y - params_h) * state.upper_ratio)
        .clamp(150.0_f32, (avail.y - 200.0_f32).max(160.0_f32));
    let dual_h = (avail.y - upper_h - strip_h - params_h - 20.0_f32).max(140.0_f32);

    let pool_w = (avail.x * state.pool_ratio).clamp(180.0_f32, (avail.x * 0.55_f32).max(200.0_f32));
    let meter_w = 34.0_f32;
    let insp_w = if state.show_inspector {
        220.0_f32
    } else {
        0.0_f32
    };
    let viewer_w = (avail.x - pool_w - meter_w - insp_w - 22.0_f32).max(200.0_f32);

    // ── UPPER ROW: Media Pool / Left Tab | Single Fast Viewer | dB Meter ─────
    ui.horizontal(|ui| {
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
                        let hdr = match state.active_left_tab {
                            0 => "Master",
                            1 => "Sync Bin",
                            2 => "Transitions",
                            3 => "Titles",
                            4 => "Effects",
                            _ => "Keyframes",
                        };
                        // Compact Media Pool mini-toolbar
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(hdr)
                                    .strong()
                                    .size(11.0_f32)
                                    .color(theme::TEXT_PRIMARY),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut state.search_query)
                                            .desired_width(82.0_f32)
                                            .hint_text("Search"),
                                    );
                                    if ui.small_button("Import").clicked() {
                                        // Drag-and-drop files/folders from Media Storage
                                        // or use the Media page for importing
                                    }
                                },
                            );
                        });
                        ui.separator();
                        egui::ScrollArea::vertical()
                            .id_salt("cut_left_scroll")
                            .show(ui, |ui| {
                                let q = state.search_query.to_ascii_lowercase();
                                if state.active_left_tab == 0 {
                                    let filtered: Vec<_> = snap
                                        .project
                                        .media_pool
                                        .iter()
                                        .filter(|a| {
                                            q.is_empty() || a.name.to_ascii_lowercase().contains(&q)
                                        })
                                        .collect();
                                    if filtered.is_empty() {
                                        ui.add_space(28.0_f32);
                                        ui.vertical_centered(|ui| {
                                            ui.label(
                                                egui::RichText::new("No clips in media pool")
                                                    .strong()
                                                    .size(13.0_f32)
                                                    .color(theme::TEXT_MUTED),
                                            );
                                            ui.label(
                                                egui::RichText::new(
                                                    "Add clips from Media Storage to get started",
                                                )
                                                .size(10.5_f32)
                                                .color(theme::TEXT_MUTED),
                                            );
                                        });
                                    } else {
                                        for asset in filtered {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    egui::RichText::new(&asset.name)
                                                        .size(11.0_f32)
                                                        .color(theme::TEXT_PRIMARY),
                                                );
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        if ui.small_button("Add").clicked() {
                                                            let tid =
                                                                if asset.name.ends_with(".wav") {
                                                                    3
                                                                } else {
                                                                    1
                                                                };
                                                            engine.append_media_asset(
                                                                asset.id, tid, None,
                                                            );
                                                        }
                                                        ui.label(
                                                            egui::RichText::new(format!(
                                                                "{}f",
                                                                asset.duration_frames
                                                            ))
                                                            .monospace()
                                                            .size(9.5_f32)
                                                            .color(theme::TEXT_MUTED),
                                                        );
                                                    },
                                                );
                                            });
                                        }
                                    }
                                } else {
                                    let items: &[&str] = match state.active_left_tab {
                                        1 => &[
                                            "Cam A — Sync",
                                            "Cam B — Sync",
                                            "Audio Master — 48kHz",
                                        ],
                                        2 => &[
                                            "Cross Dissolve",
                                            "Smooth Cut",
                                            "Dip to Color",
                                            "Additive Dissolve",
                                        ],
                                        3 => &["Text", "Text+", "Lower Third", "Scroll"],
                                        4 => &[
                                            "Gaussian Blur",
                                            "Prism Blur",
                                            "Lens Flare",
                                            "Vignette",
                                        ],
                                        _ => &["Transform", "Opacity", "Crop", "Pitch"],
                                    };
                                    for item in items {
                                        ui.label(
                                            egui::RichText::new(*item)
                                                .size(11.0_f32)
                                                .color(theme::TEXT_SECONDARY),
                                        );
                                    }
                                }
                            });
                    });
            },
        );

        // Draggable vertical splitter: Media Pool | Viewer
        let (vsp_rect, vsp_resp) =
            ui.allocate_exact_size(Vec2::new(5.0_f32, upper_h), Sense::drag());
        if vsp_resp.hovered() || vsp_resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            ui.painter()
                .rect_filled(vsp_rect, CornerRadius::ZERO, theme::BORDER_STRONG);
        }
        if vsp_resp.dragged() {
            state.pool_ratio = (state.pool_ratio + vsp_resp.drag_delta().x / avail.x.max(1.0_f32))
                .clamp(0.18_f32, 0.55_f32);
        }

        // Center-Right: Cut Viewer with Source Clip / Source Tape / Timeline modes
        ui.allocate_ui_with_layout(
            Vec2::new(viewer_w, upper_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                let top_h = 22.0_f32;
                let scr_h = (upper_h - top_h - 4.0_f32).max(110.0_f32);
                ui.horizontal(|ui| {
                    for (idx, lbl) in ["Source Clip", "Source Tape", "Timeline"]
                        .iter()
                        .enumerate()
                    {
                        if ui
                            .selectable_label(
                                state.viewer_mode == idx,
                                egui::RichText::new(*lbl).size(10.0_f32),
                            )
                            .clicked()
                        {
                            state.viewer_mode = idx;
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new("HQ")
                                .monospace()
                                .size(9.5_f32)
                                .color(theme::ACCENT_AMBER),
                        );
                        ui.separator();
                        ui.label(
                            egui::RichText::new(&snap.timecode)
                                .monospace()
                                .strong()
                                .size(10.5_f32)
                                .color(theme::TEXT_PRIMARY),
                        );
                    });
                });
                let (rect, _) = ui.allocate_exact_size(Vec2::new(viewer_w, scr_h), Sense::hover());
                let p = ui.painter_at(rect);
                p.rect_filled(rect, CornerRadius::ZERO, theme::BG_VIEWER);
                let (pw, ph) = engine.preview_dimensions(1920, 1080);
                let frame_img = engine.preview_frame(pw, ph);
                state.preview.paint_with_source(
                    ui,
                    rect,
                    &frame_img,
                    (snap.revision, tl.playhead_frame, 0, "cut_viewer"),
                );
                p.rect_stroke(
                    rect,
                    CornerRadius::ZERO,
                    Stroke::new(1.0_f32, theme::BORDER),
                    StrokeKind::Inside,
                );
                // Broadcast Monitor safe-area guides (90% action-safe, 80% title-safe) + crosshair.
                let guide_col = Color32::from_rgba_unmultiplied(220, 224, 232, 62);
                let action_safe =
                    rect.shrink2(Vec2::new(rect.width() * 0.05_f32, rect.height() * 0.05_f32));
                let title_safe =
                    rect.shrink2(Vec2::new(rect.width() * 0.10_f32, rect.height() * 0.10_f32));
                p.rect_stroke(
                    action_safe,
                    CornerRadius::ZERO,
                    Stroke::new(1.0_f32, guide_col),
                    StrokeKind::Inside,
                );
                p.rect_stroke(
                    title_safe,
                    CornerRadius::ZERO,
                    Stroke::new(0.8_f32, guide_col),
                    StrokeKind::Inside,
                );
                let c = rect.center();
                p.line_segment(
                    [Pos2::new(c.x - 6.0_f32, c.y), Pos2::new(c.x + 6.0_f32, c.y)],
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(80, 200, 120, 140)),
                );
                p.line_segment(
                    [Pos2::new(c.x, c.y - 6.0_f32), Pos2::new(c.x, c.y + 6.0_f32)],
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(80, 200, 120, 140)),
                );
                let mode_tag = match state.viewer_mode {
                    0 => "SOURCE CLIP",
                    1 => "SOURCE TAPE",
                    _ => "TIMELINE",
                };
                p.text(
                    Pos2::new(rect.left() + 8.0_f32, rect.top() + 6.0_f32),
                    Align2::LEFT_TOP,
                    mode_tag,
                    FontId::monospace(8.5_f32),
                    theme::TEXT_SECONDARY,
                );
                let tc_ov = if snap.timeline_timecode.is_empty() {
                    &snap.timecode
                } else {
                    &snap.timeline_timecode
                };
                let tc_badge = Rect::from_min_size(
                    Pos2::new(rect.right() - 82.0_f32, rect.top() + 5.0_f32),
                    Vec2::new(76.0_f32, 16.0_f32),
                );
                p.rect_filled(
                    tc_badge,
                    CornerRadius::same(2),
                    Color32::from_rgba_unmultiplied(0, 0, 0, 165),
                );
                p.text(
                    tc_badge.center(),
                    Align2::CENTER_CENTER,
                    tc_ov,
                    FontId::monospace(9.5_f32),
                    Color32::WHITE,
                );
                p.text(
                    Pos2::new(rect.left() + 8.0_f32, rect.bottom() - 6.0_f32),
                    Align2::LEFT_BOTTOM,
                    format!("{pw}x{ph}"),
                    FontId::monospace(8.5_f32),
                    theme::TEXT_SECONDARY,
                );
                p.text(
                    Pos2::new(rect.right() - 8.0_f32, rect.bottom() - 6.0_f32),
                    Align2::RIGHT_BOTTOM,
                    if engine.color_pipeline().working_space == nle_core::WorkingSpace::LinearRec709
                    {
                        "[REC 709]"
                    } else {
                        "[ACEScg]"
                    },
                    FontId::monospace(8.5_f32),
                    theme::TEXT_SECONDARY,
                );
                if tl.tracks.iter().all(|t| t.clips.is_empty()) {
                    p.text(
                        Pos2::new(rect.center().x, rect.center().y),
                        Align2::CENTER_CENTER,
                        "Drop video, image, or audio onto timeline",
                        FontId::proportional(11.5_f32),
                        theme::TEXT_MUTED,
                    );
                }
            },
        );

        // Far-Right: Vertical dB Monitor Meter Rail
        let (m_rect, _) = ui.allocate_exact_size(Vec2::new(meter_w, upper_h), Sense::hover());
        let mp = ui.painter_at(m_rect);
        mp.rect_filled(m_rect, CornerRadius::ZERO, theme::BG_BAR);
        mp.rect_stroke(
            m_rect,
            CornerRadius::ZERO,
            Stroke::new(1.0_f32, theme::BORDER),
            StrokeKind::Inside,
        );
        let bar_top = m_rect.top() + 14.0_f32;
        let bar_bot = m_rect.bottom() - 8.0_f32;
        let bar_h = (bar_bot - bar_top).max(20.0_f32);
        mp.rect_stroke(
            Rect::from_min_size(
                Pos2::new(m_rect.left() + 16.0_f32, bar_top),
                Vec2::new(10.0_f32, bar_h),
            ),
            CornerRadius::ZERO,
            Stroke::new(1.0_f32, theme::BORDER_STRONG),
            StrokeKind::Inside,
        );
        if snap.playing {
            let lvl = snap
                .meter_levels
                .0
                .max(snap.meter_levels.1)
                .clamp(0.0_f32, 1.0_f32);
            if lvl > 0.001_f32 {
                let fh = bar_h * lvl;
                mp.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(m_rect.left() + 17.0_f32, bar_bot - fh),
                        Vec2::new(8.0_f32, fh),
                    ),
                    CornerRadius::ZERO,
                    theme::ACCENT_GREEN,
                );
            }
        }
        for (idx, lbl) in [
            (0.0_f32, "0"),
            (0.25_f32, "-10"),
            (0.5_f32, "-20"),
            (0.75_f32, "-30"),
            (0.96_f32, "-50"),
        ] {
            mp.text(
                Pos2::new(m_rect.left() + 2.0_f32, bar_top + bar_h * idx),
                Align2::LEFT_CENTER,
                lbl,
                FontId::monospace(7.5_f32),
                theme::TEXT_MUTED,
            );
        }
    });

    // Draggable horizontal splitter: Upper | Middle Toolbar + Dual Timeline
    let (hsp_rect, hsp_resp) = ui.allocate_exact_size(Vec2::new(avail.x, 5.0_f32), Sense::drag());
    if hsp_resp.hovered() || hsp_resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        ui.painter()
            .rect_filled(hsp_rect, CornerRadius::ZERO, theme::BORDER_STRONG);
    }
    if hsp_resp.dragged() {
        state.upper_ratio = (state.upper_ratio + hsp_resp.drag_delta().y / avail.y.max(1.0_f32))
            .clamp(0.28_f32, 0.68_f32);
    }

    // ── MIDDLE EDIT TOOLBAR: Smart Insert | Split | Transport | Loop | TCG ───
    egui::Frame::NONE
        .fill(theme::BG_BAR)
        .stroke(Stroke::new(1.0_f32, theme::BORDER))
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.set_min_size(Vec2::new(avail.x - 16.0_f32, strip_h - 8.0_f32));
            ui.horizontal(|ui| {
                // Fast Cut Smart Edit Buttons
                if ui
                    .small_button("Smart Insert")
                    .on_hover_text("Insert clip at playhead or nearest cut")
                    .clicked()
                {
                    if let Some(asset) = snap.project.media_pool.first() {
                        engine.append_media_asset(asset.id, 1, Some(tl.playhead_frame));
                    }
                }
                if ui
                    .small_button("Append")
                    .on_hover_text("Append clip to end of timeline")
                    .clicked()
                {
                    if let Some(asset) = snap.project.media_pool.first() {
                        engine.append_media_asset(asset.id, 1, None);
                    }
                }
                if ui
                    .small_button("Place on Top")
                    .on_hover_text("Place clip on upper video track at playhead")
                    .clicked()
                {
                    if let Some(asset) = snap.project.media_pool.first() {
                        engine.append_media_asset(asset.id, 2, Some(tl.playhead_frame));
                    }
                }
                ui.separator();
                if ui
                    .small_button("Split")
                    .on_hover_text("Split clips at playhead (Ctrl+B)")
                    .clicked()
                {
                    engine.apply_action(Action::SplitAtPlayhead);
                }
                if ui
                    .small_button("Marker")
                    .on_hover_text("Add timeline marker at playhead (M)")
                    .clicked()
                {
                    engine.apply_action(Action::AddMarker);
                }
                ui.separator();
                if ui
                    .small_button("|<")
                    .on_hover_text("Jump to timeline start (Home)")
                    .clicked()
                {
                    engine.apply_action(Action::JumpBoundary { to_end: false });
                }
                if ui
                    .small_button("<")
                    .on_hover_text("Step back 1 frame (Left)")
                    .clicked()
                {
                    engine.apply_action(Action::StepFrame { delta: -1 });
                }
                if ui
                    .small_button(if snap.playing { "||" } else { ">" })
                    .on_hover_text("Play / Pause (Space)")
                    .clicked()
                {
                    engine.apply_action(Action::TogglePlayPause);
                }
                if ui
                    .small_button(">")
                    .on_hover_text("Step forward 1 frame (Right)")
                    .clicked()
                {
                    engine.apply_action(Action::StepFrame { delta: 1 });
                }
                if ui
                    .small_button(">|")
                    .on_hover_text("Jump to timeline end (End)")
                    .clicked()
                {
                    engine.apply_action(Action::JumpBoundary { to_end: true });
                }
                if ui
                    .selectable_label(state.loop_playback, "Loop")
                    .on_hover_text("Toggle loop playback")
                    .clicked()
                {
                    state.loop_playback = !state.loop_playback;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "TCG  {}",
                            tc.format_frames(tl.playhead_frame)
                        ))
                        .monospace()
                        .strong()
                        .size(11.5_f32)
                        .color(theme::TEXT_PRIMARY),
                    );
                });
            });
        });

    ui.add_space(3.0_f32);

    // ── LOWER ROW: SIGNATURE DUAL TIMELINE (Upper Macro + Lower Detail) ──────
    let total_frames = tl.total_duration_frames().max(24) as f32;
    let lane_left_pad = 86.0_f32;
    let lane_w = (avail.x - lane_left_pad).max(200.0_f32);

    let macro_h = (dual_h * 0.34_f32).max(46.0_f32);
    let detail_h = (dual_h - macro_h - 6.0_f32).max(88.0_f32);

    // 1. Upper Macro Overview Timeline (full duration)
    let (m_full, _) = ui.allocate_exact_size(Vec2::new(avail.x, macro_h), Sense::hover());
    let p_m = ui.painter_at(m_full);
    p_m.rect_filled(m_full, CornerRadius::ZERO, theme::BG_LANE);
    p_m.rect_stroke(
        m_full,
        CornerRadius::ZERO,
        Stroke::new(1.0_f32, theme::BORDER),
        StrokeKind::Inside,
    );
    let m_lane = Rect::from_min_size(
        Pos2::new(m_full.left() + lane_left_pad, m_full.top()),
        Vec2::new(lane_w, macro_h),
    );
    p_m.line_segment(
        [
            Pos2::new(m_lane.left(), m_full.top()),
            Pos2::new(m_lane.left(), m_full.bottom()),
        ],
        Stroke::new(1.0_f32, theme::BORDER_STRONG),
    );
    p_m.text(
        Pos2::new(m_full.left() + 8.0_f32, m_full.center().y),
        Align2::LEFT_CENTER,
        "OVERVIEW",
        FontId::monospace(8.5_f32),
        theme::TEXT_MUTED,
    );

    let m_resp = ui.interact(
        m_lane,
        ui.id().with("cut_macro_tl"),
        Sense::click_and_drag(),
    );
    if (m_resp.clicked() || m_resp.dragged())
        && let Some(pos) = m_resp.interact_pointer_pos()
    {
        let ratio = ((pos.x - m_lane.left()) / lane_w).clamp(0.0_f32, 1.0_f32);
        engine.scrub_playhead((ratio * total_frames).round() as i64, 0.0);
    }

    for (ti, track) in tl.tracks.iter().enumerate() {
        let row_y = m_lane.top()
            + 10.0_f32
            + (ti as f32) * ((macro_h - 14.0_f32) / tl.tracks.len().max(1) as f32);
        let row_h = ((macro_h - 16.0_f32) / tl.tracks.len().max(1) as f32 - 2.0_f32).max(5.0_f32);
        for clip in &track.clips {
            let x0 = m_lane.left() + (clip.start_frame as f32 / total_frames) * lane_w;
            let cw = ((clip.duration_frames as f32 / total_frames) * lane_w).max(3.0_f32);
            let col = theme::parse_hex_color(&clip.color_hex, Color32::from_rgb(70, 74, 86));
            p_m.rect_filled(
                Rect::from_min_size(Pos2::new(x0, row_y), Vec2::new(cw, row_h)),
                CornerRadius::same(1),
                col,
            );
        }
    }
    let m_ph_x = m_lane.left() + (tl.playhead_frame as f32 / total_frames) * lane_w;
    p_m.line_segment(
        [
            Pos2::new(m_ph_x, m_lane.top()),
            Pos2::new(m_ph_x, m_lane.bottom()),
        ],
        Stroke::new(1.5_f32, Color32::WHITE),
    );

    ui.add_space(4.0_f32);

    // 2. Lower Detailed Zoomed Timeline (centered around playhead ±72 frames)
    let half_win = 72_i64;
    let win_start = (tl.playhead_frame - half_win).max(0);
    let win_end = win_start + half_win * 2;
    let win_span = (win_end - win_start).max(1) as f32;

    let (d_full, _) = ui.allocate_exact_size(Vec2::new(avail.x, detail_h), Sense::hover());
    let p_d = ui.painter_at(d_full);
    p_d.rect_filled(d_full, CornerRadius::ZERO, theme::BG_LANE);
    p_d.rect_stroke(
        d_full,
        CornerRadius::ZERO,
        Stroke::new(1.0_f32, theme::BORDER),
        StrokeKind::Inside,
    );
    let d_lane = Rect::from_min_size(
        Pos2::new(d_full.left() + lane_left_pad, d_full.top()),
        Vec2::new(lane_w, detail_h),
    );
    p_d.line_segment(
        [
            Pos2::new(d_lane.left(), d_full.top()),
            Pos2::new(d_lane.left(), d_full.bottom()),
        ],
        Stroke::new(1.0_f32, theme::BORDER_STRONG),
    );
    p_d.text(
        Pos2::new(d_full.left() + 8.0_f32, d_full.top() + 8.0_f32),
        Align2::LEFT_TOP,
        "DETAIL",
        FontId::monospace(8.5_f32),
        theme::TEXT_MUTED,
    );

    // Left quick tool indicators (Select / Blade)
    let sel_rect = Rect::from_min_size(
        Pos2::new(d_full.left() + 8.0_f32, d_full.top() + 24.0_f32),
        Vec2::new(30.0_f32, 16.0_f32),
    );
    let bld_rect = Rect::from_min_size(
        Pos2::new(d_full.left() + 42.0_f32, d_full.top() + 24.0_f32),
        Vec2::new(30.0_f32, 16.0_f32),
    );
    p_d.rect_filled(
        sel_rect,
        CornerRadius::same(2),
        if snap.active_tool == Tool::Select {
            theme::ACCENT_RED
        } else {
            theme::BG_PANEL_RAISED
        },
    );
    p_d.text(
        sel_rect.center(),
        Align2::CENTER_CENTER,
        "Sel",
        FontId::proportional(8.5_f32),
        Color32::WHITE,
    );
    p_d.rect_filled(
        bld_rect,
        CornerRadius::same(2),
        if snap.active_tool == Tool::Blade {
            theme::ACCENT_RED
        } else {
            theme::BG_PANEL_RAISED
        },
    );
    p_d.text(
        bld_rect.center(),
        Align2::CENTER_CENTER,
        "Cut",
        FontId::proportional(8.5_f32),
        Color32::WHITE,
    );
    if ui
        .interact(sel_rect, ui.id().with("cut_sel_btn"), Sense::click())
        .clicked()
    {
        engine.apply_action(Action::SelectTool { tool: Tool::Select });
    }
    if ui
        .interact(bld_rect, ui.id().with("cut_bld_btn"), Sense::click())
        .clicked()
    {
        engine.apply_action(Action::SelectTool { tool: Tool::Blade });
    }

    let d_row_h = ((detail_h - 24.0_f32) / tl.tracks.len().max(1) as f32).max(18.0_f32);
    for (ti, track) in tl.tracks.iter().enumerate() {
        let ry = d_lane.top() + 20.0_f32 + (ti as f32) * d_row_h;
        p_d.text(
            Pos2::new(d_full.left() + 10.0_f32, ry + d_row_h * 0.5_f32 + 12.0_f32),
            Align2::LEFT_CENTER,
            &track.name,
            FontId::proportional(9.5_f32),
            theme::TEXT_SECONDARY,
        );
        for clip in &track.clips {
            let cs = clip.start_frame.max(win_start);
            let ce = clip.end_frame().min(win_end);
            if ce <= cs {
                continue;
            }
            let x0 = d_lane.left() + ((cs - win_start) as f32 / win_span) * lane_w;
            let cw = (((ce - cs) as f32 / win_span) * lane_w).max(6.0_f32);
            let c_rect = Rect::from_min_size(
                Pos2::new(x0, ry + 2.0_f32),
                Vec2::new(cw, d_row_h - 4.0_f32),
            );
            let base = theme::parse_hex_color(&clip.color_hex, Color32::from_rgb(66, 70, 82));
            p_d.rect_filled(c_rect, CornerRadius::same(2), base);
            if snap.selected_clip_id == Some(clip.id) {
                p_d.rect_stroke(
                    c_rect,
                    CornerRadius::same(2),
                    Stroke::new(1.5_f32, theme::ACCENT_RED),
                    StrokeKind::Inside,
                );
            }
            if track.kind == TrackKind::Audio && !snap.waveform_samples.is_empty() {
                let bars = snap
                    .waveform_samples
                    .len()
                    .min((cw / 4.0_f32) as usize)
                    .max(1);
                let step = cw / bars as f32;
                let my = c_rect.center().y;
                for i in 0..bars {
                    let s = snap.waveform_samples[i % snap.waveform_samples.len()];
                    let bh = s * (c_rect.height() * 0.4_f32);
                    let bx = c_rect.left() + i as f32 * step + 1.0_f32;
                    p_d.line_segment(
                        [Pos2::new(bx, my - bh), Pos2::new(bx, my + bh)],
                        Stroke::new(1.5_f32, theme::ACCENT_GREEN),
                    );
                }
            }
            if cw > 36.0_f32 {
                p_d.text(
                    Pos2::new(c_rect.left() + 6.0_f32, c_rect.top() + 3.0_f32),
                    Align2::LEFT_TOP,
                    &clip.name,
                    FontId::proportional(9.5_f32),
                    Color32::WHITE,
                );
            }
        }
    }

    // Crisp amber/orange detail playhead with diamond cap (matching studio mockup)
    let d_ph_x = d_lane.left() + ((tl.playhead_frame - win_start) as f32 / win_span) * lane_w;
    p_d.line_segment(
        [
            Pos2::new(d_ph_x, d_lane.top() + 9.0_f32),
            Pos2::new(d_ph_x, d_lane.bottom()),
        ],
        Stroke::new(1.8_f32, theme::ACCENT_AMBER),
    );
    p_d.add(Shape::convex_polygon(
        vec![
            Pos2::new(d_ph_x, d_lane.top()),
            Pos2::new(d_ph_x + 5.5_f32, d_lane.top() + 5.0_f32),
            Pos2::new(d_ph_x, d_lane.top() + 10.0_f32),
            Pos2::new(d_ph_x - 5.5_f32, d_lane.top() + 5.0_f32),
        ],
        theme::ACCENT_AMBER,
        Stroke::NONE,
    ));

    // ── BOTTOM PARAMETERS STRIP (matching Cut screenshot footer) ───────────
    if state.show_parameters {
        ui.add_space(3.0_f32);
        egui::Frame::NONE
            .fill(theme::BG_BAR)
            .stroke(Stroke::new(1.0_f32, theme::BORDER))
            .inner_margin(egui::Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(avail.x - 16.0_f32, params_h - 8.0_f32));
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Parameters")
                            .strong()
                            .size(10.5_f32)
                            .color(theme::TEXT_SECONDARY),
                    );
                    ui.separator();
                    ui.label(
                        egui::RichText::new(format!(
                            "Playhead: {}f  ·  In: {}  ·  Out: {}",
                            tl.playhead_frame,
                            tl.mark_in
                                .map_or_else(|| "—".to_owned(), |f| format!("{f}f")),
                            tl.mark_out
                                .map_or_else(|| "—".to_owned(), |f| format!("{f}f"))
                        ))
                        .monospace()
                        .size(10.0_f32)
                        .color(theme::TEXT_MUTED),
                    );
                });
            });
    }
}
