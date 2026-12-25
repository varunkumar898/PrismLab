use crate::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, StrokeKind,
    Vec2,
};
use nle_core::{Action, EditorEngine, EditorSnapshot, Timecode, Tool, TrackKind};

#[derive(Debug)]
pub struct EditPageState {
    pub left_tab: usize,      // 0=Media Pool, 1=Effects, 2=Index, 3=Sound Library, 4=Keyframes
    pub inspector_tab: usize, // 0=Video, 1=Audio, 2=Effects, 3=Transition, 4=Image, 5=File
    pub show_mixer: bool,
    pub show_metadata: bool,
    pub show_inspector: bool,
    pub show_parameters: bool,
    pub bins_ratio: f32,
    pub pool_ratio: f32,
    pub insp_ratio: f32,
    pub upper_ratio: f32,
    pub param_ratio: f32,
}

impl Default for EditPageState {
    fn default() -> Self {
        Self::new()
    }
}

impl EditPageState {
    pub const fn new() -> Self {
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
            param_ratio: 0.14_f32,
        }
    }
}

pub fn draw_edit_toolbar(ui: &mut egui::Ui, state: &mut EditPageState, snap: &EditorSnapshot) {
    ui.horizontal_centered(|ui| {
        for (i, label) in ["Media Pool", "Effects", "Index", "Sound Library", "Keyframes"]
            .iter()
            .enumerate()
        {
            let active = state.left_tab == i;
            let resp = ui
                .selectable_label(
                    active,
                    egui::RichText::new(*label)
                        .size(11.0_f32)
                        .color(if active { Color32::WHITE } else { theme::TEXT_SECONDARY }),
                )
                .on_hover_text(format!("Toggle {label} panel"));
            if resp.clicked() {
                state.left_tab = i;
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
                .on_hover_text("Toggle clip properties Inspector")
                .clicked()
            {
                state.show_inspector = !state.show_inspector;
            }
            if ui
                .selectable_label(state.show_metadata, "Metadata")
                .on_hover_text("Toggle metadata panel")
                .clicked()
            {
                state.show_metadata = !state.show_metadata;
            }
            if ui
                .selectable_label(state.show_mixer, "Mixer")
                .on_hover_text("Toggle audio mixer panel")
                .clicked()
            {
                state.show_mixer = !state.show_mixer;
            }
            ui.label(egui::RichText::new("Quick Export").size(11.0_f32).color(theme::TEXT_MUTED))
                .on_hover_text("Quick export current timeline");
            ui.separator();
            ui.label(
                egui::RichText::new(format!("{}  |  Edited", snap.project.name))
                    .size(11.0_f32)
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
    let avail = ui.available_size();
    let tool_strip_h = 28.0_f32;
    let upper_h = (avail.y * state.upper_ratio).clamp(160.0_f32, (avail.y - 190.0_f32).max(165.0_f32));
    let lower_h = (avail.y - upper_h - tool_strip_h - 14.0_f32).max(135.0_f32);

    let bins_w = (avail.x * state.bins_ratio).clamp(80.0_f32, (avail.x * 0.22_f32).max(100.0_f32));
    let pool_w = (avail.x * state.pool_ratio).clamp(150.0_f32, (avail.x * 0.36_f32).max(170.0_f32));
    let insp_w = if state.show_inspector {
        (avail.x * state.insp_ratio).clamp(190.0_f32, (avail.x * 0.38_f32).max(210.0_f32))
    } else {
        0.0_f32
    };
    let splitter_total = if state.show_inspector { 18.0_f32 } else { 12.0_f32 };
    let viewer_w = (avail.x - bins_w - pool_w - insp_w - splitter_total).max(200.0_f32);

    // ── UPPER ROW: Bins | Master Pool | Viewer | Inspector ───────────────────
    ui.horizontal(|ui| {
        // Bins & Smart Bins
        ui.allocate_ui_with_layout(Vec2::new(bins_w, upper_h), egui::Layout::top_down(egui::Align::Min), |ui| {
            egui::Frame::NONE
                .fill(theme::BG_PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    ui.set_min_size(Vec2::new(bins_w - 12.0_f32, upper_h - 12.0_f32));
                    ui.label(egui::RichText::new("Bins").strong().size(11.0_f32).color(theme::TEXT_SECONDARY));
                    ui.separator();
                    let _ = ui.selectable_label(true, "Master").on_hover_text("Root project bin");
                    ui.add_space(12.0_f32);
                    ui.label(egui::RichText::new("Smart Bins").strong().size(10.5_f32).color(theme::TEXT_SECONDARY));
                    ui.separator();
                    ui.label(egui::RichText::new("Keywords").size(10.0_f32).color(theme::TEXT_MUTED));
                    ui.label(egui::RichText::new("Collections").size(10.0_f32).color(theme::TEXT_MUTED));
                });
        });

        // Splitter: Bins | Pool
        draw_v_splitter(ui, upper_h, |dx| {
            state.bins_ratio = (state.bins_ratio + dx / avail.x.max(1.0_f32)).clamp(0.06_f32, 0.22_f32);
        });

        // Master Media Pool / Left Tab
        ui.allocate_ui_with_layout(Vec2::new(pool_w, upper_h), egui::Layout::top_down(egui::Align::Min), |ui| {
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
                    ui.label(egui::RichText::new(hdr).strong().size(11.0_f32).color(theme::TEXT_SECONDARY));
                    ui.separator();
                    egui::ScrollArea::vertical().id_salt("edit_pool_scroll").show(ui, |ui| {
                        if state.left_tab == 0 && snap.project.media_pool.is_empty() {
                            ui.add_space(36.0_f32);
                            ui.vertical_centered(|ui| {
                                ui.label(egui::RichText::new("No clips in media pool").strong().size(12.5_f32).color(theme::TEXT_MUTED));
                                ui.label(egui::RichText::new("Add clips from Media Storage to get started").size(10.0_f32).color(theme::TEXT_MUTED));
                            });
                        } else if state.left_tab == 0 {
                            for asset in &snap.project.media_pool {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(&asset.name).size(10.5_f32));
                                    if ui.small_button("Add").on_hover_text("Append asset to timeline").clicked() {
                                        let tid = if asset.name.ends_with(".wav") { 2 } else { 1 };
                                        engine.append_media_asset(asset.id, tid, None);
                                    }
                                });
                            }
                        } else {
                            let items: &[&str] = match state.left_tab {
                                1 => &["Cross Dissolve", "Dip to Color", "Gaussian Blur", "Color Balance", "Masking"],
                                2 => &["Tracks", "Markers", "Flags"],
                                3 => &["Local SFX Library"],
                                _ => &["Transform", "Opacity", "Crop"],
                            };
                            for item in items {
                                ui.label(egui::RichText::new(*item).size(10.5_f32).color(theme::TEXT_SECONDARY));
                            }
                        }
                    });
                });
        });

        // Splitter: Pool | Viewer
        draw_v_splitter(ui, upper_h, |dx| {
            state.pool_ratio = (state.pool_ratio + dx / avail.x.max(1.0_f32)).clamp(0.12_f32, 0.36_f32);
        });

        // Center Viewer
        ui.allocate_ui_with_layout(Vec2::new(viewer_w, upper_h), egui::Layout::top_down(egui::Align::Min), |ui| {
            let hdr_h = 20.0_f32;
            let tr_h = 28.0_f32;
            let scr_h = (upper_h - hdr_h - tr_h - 6.0_f32).max(100.0_f32);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("FIT").monospace().size(10.0_f32).color(theme::TEXT_SECONDARY))
                    .on_hover_text("Viewer zoom level");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(&snap.timecode).monospace().strong().size(10.0_f32).color(theme::TEXT_PRIMARY));
                });
            });
            let (rect, _) = ui.allocate_exact_size(Vec2::new(viewer_w, scr_h), Sense::hover());
            let p = ui.painter_at(rect);
            p.rect_filled(rect, CornerRadius::ZERO, theme::BG_VIEWER);
            p.rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0_f32, theme::BORDER), StrokeKind::Inside);
            if let Some(clip) = snap
                .selected_clip_id
                .and_then(|id| tl.tracks.iter().flat_map(|t| t.clips.iter()).find(|c| c.id == id))
            {
                p.text(rect.center(), Align2::CENTER_CENTER, &clip.name, FontId::proportional(14.0_f32), theme::TEXT_PRIMARY);
            }
            ui.horizontal(|ui| {
                if ui.small_button("|<").on_hover_text("Timeline Start (Home)").clicked() {
                    engine.apply_action(Action::JumpBoundary { to_end: false });
                }
                if ui.small_button("<").on_hover_text("Step Back 1 Frame (Left)").clicked() {
                    engine.apply_action(Action::StepFrame { delta: -1 });
                }
                if ui.small_button(if snap.playing { "||" } else { ">" }).on_hover_text("Play / Pause (Space)").clicked() {
                    engine.apply_action(Action::TogglePlayPause);
                }
                if ui.small_button(">").on_hover_text("Step Forward 1 Frame (Right)").clicked() {
                    engine.apply_action(Action::StepFrame { delta: 1 });
                }
                if ui.small_button(">|").on_hover_text("Timeline End (End)").clicked() {
                    engine.apply_action(Action::JumpBoundary { to_end: true });
                }
            });
        });

        // Right Inspector (Video | Audio | FX | Trans | Image | File)
        if state.show_inspector {
            draw_v_splitter(ui, upper_h, |dx| {
                state.insp_ratio = (state.insp_ratio - dx / avail.x.max(1.0_f32)).clamp(0.16_f32, 0.38_f32);
            });
            ui.allocate_ui_with_layout(Vec2::new(insp_w, upper_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                egui::Frame::NONE
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(insp_w - 12.0_f32, upper_h - 12.0_f32));
                        ui.horizontal(|ui| {
                            for (i, t) in ["Video", "Audio", "FX", "Trans", "Image", "File"].iter().enumerate() {
                                if ui
                                    .selectable_label(state.inspector_tab == i, egui::RichText::new(*t).size(9.5_f32))
                                    .on_hover_text(format!("{t} Inspector tab"))
                                    .clicked()
                                {
                                    state.inspector_tab = i;
                                }
                            }
                        });
                        ui.separator();
                        if let Some(clip) = snap
                            .selected_clip_id
                            .and_then(|id| tl.tracks.iter().flat_map(|t| t.clips.iter()).find(|c| c.id == id))
                            .cloned()
                        {
                            ui.label(egui::RichText::new(&clip.name).strong().size(11.0_f32));
                            ui.label(egui::RichText::new(format!("Start: {}f  Dur: {}f  In: {}f", clip.start_frame, clip.duration_frames, clip.source_in_frame)).monospace().size(10.0_f32).color(theme::TEXT_MUTED));
                            ui.horizontal(|ui| {
                                if ui.small_button("L -1f").on_hover_text("Trim left edge back 1 frame").clicked() {
                                    engine.trim_clip(clip.id, "left", -1);
                                }
                                if ui.small_button("L +1f").on_hover_text("Trim left edge forward 1 frame").clicked() {
                                    engine.trim_clip(clip.id, "left", 1);
                                }
                                if ui.small_button("R -1f").on_hover_text("Trim right edge back 1 frame").clicked() {
                                    engine.trim_clip(clip.id, "right", -1);
                                }
                                if ui.small_button("R +1f").on_hover_text("Trim right edge forward 1 frame").clicked() {
                                    engine.trim_clip(clip.id, "right", 1);
                                }
                            });
                            ui.separator();
                            let mut g = clip.grade;
                            let mut changed = false;
                            changed |= ui.add(egui::Slider::new(&mut g.contrast, 0.0_f32..=2.0_f32).text("Contrast")).changed();
                            changed |= ui.add(egui::Slider::new(&mut g.saturation, 0.0_f32..=2.0_f32).text("Sat")).changed();
                            changed |= ui.add(egui::Slider::new(&mut g.gain, 0.0_f32..=2.0_f32).text("Gain")).changed();
                            if changed {
                                engine.update_selected_grade(g);
                            }
                        } else {
                            ui.add_space(40.0_f32);
                            ui.vertical_centered(|ui| {
                                ui.label(egui::RichText::new("Nothing to inspect").size(12.5_f32).color(theme::TEXT_MUTED));
                            });
                        }
                    });
            });
        }
    });

    // Horizontal splitter: Upper | Toolbar + Timeline
    draw_h_splitter(ui, avail.x, |dy| {
        state.upper_ratio = (state.upper_ratio + dy / avail.y.max(1.0_f32)).clamp(0.28_f32, 0.68_f32);
    });

    // ── EDIT TOOLBAR ROW ─────────────────────────────────────────────────────
    egui::Frame::NONE
        .fill(theme::BG_BAR)
        .stroke(Stroke::new(1.0_f32, theme::BORDER))
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.set_min_size(Vec2::new(avail.x - 16.0_f32, tool_strip_h - 6.0_f32));
            ui.horizontal(|ui| {
                if ui.selectable_label(snap.active_tool == Tool::Select, "Select [A]").on_hover_text("Normal selection mode (A)").clicked() {
                    engine.apply_action(Action::SelectTool { tool: Tool::Select });
                }
                if ui.selectable_label(snap.active_tool == Tool::Blade, "Blade [B]").on_hover_text("Blade / razor edit mode (B)").clicked() {
                    engine.apply_action(Action::SelectTool { tool: Tool::Blade });
                }
                ui.separator();
                if ui.small_button("Split").on_hover_text("Split clips at playhead (Ctrl+B)").clicked() {
                    engine.apply_action(Action::SplitAtPlayhead);
                }
                if ui.small_button("Marker").on_hover_text("Add marker at playhead (M)").clicked() {
                    engine.apply_action(Action::AddMarker);
                }
                if ui.small_button("In").on_hover_text("Mark In point (I)").clicked() {
                    engine.apply_action(Action::MarkIn);
                }
                if ui.small_button("Out").on_hover_text("Mark Out point (O)").clicked() {
                    engine.apply_action(Action::MarkOut);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(tc.format_frames(tl.playhead_frame)).monospace().size(11.0_f32).color(theme::TEXT_PRIMARY));
                });
            });
        });

    ui.add_space(3.0_f32);

    // ── BOTTOM ROW: Parameters Sidebar + Clean Multi-Track Timeline ──────────
    let param_w = if state.show_parameters {
        (avail.x * state.param_ratio).clamp(110.0_f32, (avail.x * 0.28_f32).max(130.0_f32))
    } else {
        0.0_f32
    };
    let tl_w = (avail.x - param_w - if state.show_parameters { 6.0_f32 } else { 0.0_f32 }).max(240.0_f32);

    ui.horizontal(|ui| {
        if state.show_parameters {
            ui.allocate_ui_with_layout(Vec2::new(param_w, lower_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                egui::Frame::NONE
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(param_w - 12.0_f32, lower_h - 12.0_f32));
                        ui.label(egui::RichText::new("Parameters").strong().size(11.0_f32).color(theme::TEXT_SECONDARY));
                        ui.separator();
                        ui.label(egui::RichText::new(format!("FPS: {}", tl.fps)).monospace().size(10.0_f32).color(theme::TEXT_MUTED));
                        ui.label(egui::RichText::new(format!("Tracks: {}", tl.tracks.len())).monospace().size(10.0_f32).color(theme::TEXT_MUTED));
                        ui.label(egui::RichText::new(format!("Markers: {}", tl.markers.len())).monospace().size(10.0_f32).color(theme::TEXT_MUTED));
                    });
            });
            draw_v_splitter(ui, lower_h, |dx| {
                state.param_ratio = (state.param_ratio + dx / avail.x.max(1.0_f32)).clamp(0.08_f32, 0.28_f32);
            });
        }

        ui.allocate_ui_with_layout(Vec2::new(tl_w, lower_h), egui::Layout::top_down(egui::Align::Min), |ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(tl_w, lower_h), Sense::hover());
            let p = ui.painter_at(rect);
            p.rect_filled(rect, CornerRadius::ZERO, theme::BG_LANE);
            p.rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0_f32, theme::BORDER), StrokeKind::Inside);

            let hdr_w = 132.0_f32;
            p.line_segment([Pos2::new(rect.left() + hdr_w, rect.top()), Pos2::new(rect.left() + hdr_w, rect.bottom())], Stroke::new(1.0_f32, theme::BORDER_STRONG));
            p.text(Pos2::new(rect.left() + hdr_w * 0.5_f32, rect.top() + 20.0_f32), Align2::CENTER_CENTER, tc.format_frames(tl.playhead_frame), FontId::monospace(13.5_f32), theme::TEXT_PRIMARY);
            p.line_segment([Pos2::new(rect.left() + hdr_w, rect.top() + 28.0_f32), Pos2::new(rect.right(), rect.top() + 28.0_f32)], Stroke::new(1.0_f32, theme::BORDER_STRONG));

            let total_frames = tl.total_duration_frames().max(24) as f32;
            let lane_left = rect.left() + hdr_w;
            let lane_w = (rect.width() - hdr_w).max(100.0_f32);
            let row_h = ((lower_h - 32.0_f32) / tl.tracks.len().max(1) as f32).max(26.0_f32);

            for (ti, track) in tl.tracks.iter().enumerate() {
                let ry = rect.top() + 30.0_f32 + (ti as f32) * row_h;
                let stripe = if track.kind == TrackKind::Video { theme::ACCENT_RED } else { theme::ACCENT_GREEN };
                p.rect_filled(Rect::from_min_size(Pos2::new(rect.left(), ry), Vec2::new(3.0_f32, row_h - 2.0_f32)), CornerRadius::ZERO, stripe);
                p.text(Pos2::new(rect.left() + 10.0_f32, ry + row_h * 0.5_f32), Align2::LEFT_CENTER, &track.name, FontId::proportional(10.5_f32), theme::TEXT_SECONDARY);
                p.line_segment([Pos2::new(rect.left(), ry + row_h), Pos2::new(rect.right(), ry + row_h)], Stroke::new(1.0_f32, theme::BORDER));

                for clip in &track.clips {
                    let x0 = lane_left + (clip.start_frame as f32 / total_frames) * lane_w;
                    let cw = ((clip.duration_frames as f32 / total_frames) * lane_w).max(10.0_f32);
                    let crect = Rect::from_min_size(Pos2::new(x0, ry + 3.0_f32), Vec2::new(cw, row_h - 6.0_f32));
                    let col = theme::parse_hex_color(&clip.color_hex, Color32::from_rgb(66, 68, 76));
                    p.rect_filled(crect, CornerRadius::same(2), col);
                    if snap.selected_clip_id == Some(clip.id) {
                        p.rect_stroke(crect, CornerRadius::same(2), Stroke::new(1.5_f32, theme::ACCENT_RED), StrokeKind::Inside);
                    }
                    p.text(Pos2::new(crect.left() + 5.0_f32, crect.top() + 3.0_f32), Align2::LEFT_TOP, &clip.name, FontId::proportional(9.5_f32), Color32::WHITE);
                }
            }

            let ph_x = lane_left + (tl.playhead_frame as f32 / total_frames) * lane_w;
            p.line_segment([Pos2::new(ph_x, rect.top()), Pos2::new(ph_x, rect.bottom())], Stroke::new(1.5_f32, Color32::WHITE));
        });
    });
}

fn draw_v_splitter(ui: &mut egui::Ui, height: f32, mut on_drag: impl FnMut(f32)) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(5.0_f32, height), Sense::drag());
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        ui.painter().rect_filled(rect, CornerRadius::ZERO, theme::BORDER_STRONG);
    }
    if resp.dragged() {
        on_drag(resp.drag_delta().x);
    }
}

fn draw_h_splitter(ui: &mut egui::Ui, width: f32, mut on_drag: impl FnMut(f32)) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 5.0_f32), Sense::drag());
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
        ui.painter().rect_filled(rect, CornerRadius::ZERO, theme::BORDER_STRONG);
    }
    if resp.dragged() {
        on_drag(resp.drag_delta().y);
    }
}
