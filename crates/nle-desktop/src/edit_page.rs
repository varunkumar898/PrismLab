use crate::preview::PreviewTexture;
use crate::theme;
use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Vec2,
};
use nle_core::{
    Action, Clip, EditorEngine, EditorSnapshot, KEYFRAME_PARAMS, Timecode, Tool, TrackKind,
    transform_param,
};
use std::collections::HashMap;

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
    pub param_ratio: f32,
    pub timeline_zoom: f32,
    pub preview: PreviewTexture,
    pub thumb_cache: HashMap<(u64, i64), TextureHandle>,
}

impl std::fmt::Debug for EditPageState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditPageState")
            .field("left_tab", &self.left_tab)
            .field("inspector_tab", &self.inspector_tab)
            .field("thumb_cache_len", &self.thumb_cache.len())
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
            param_ratio: 0.14_f32,
            timeline_zoom: 1.0_f32,
            preview: PreviewTexture::default(),
            thumb_cache: HashMap::new(),
        }
    }
}

pub fn draw_edit_toolbar(
    ui: &mut egui::Ui,
    state: &mut EditPageState,
    snap: &EditorSnapshot,
    engine: &mut EditorEngine,
) {
    ui.horizontal_centered(|ui| {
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
            let resp = ui
                .selectable_label(
                    active,
                    egui::RichText::new(*label).size(11.0_f32).color(if active {
                        Color32::WHITE
                    } else {
                        theme::TEXT_SECONDARY
                    }),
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
            if ui
                .selectable_label(true, "Quick Export")
                .on_hover_text("Open Deliver page for export settings")
                .clicked()
            {
                engine.apply_action(Action::SwitchPage { page: nle_core::Page::Deliver });
            }
            ui.label(
                egui::RichText::new("Quick Export")
                    .size(11.0_f32)
                    .color(theme::TEXT_MUTED),
            )
            .on_hover_text("Open Deliver page for export settings");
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
    let upper_h =
        (avail.y * state.upper_ratio).clamp(160.0_f32, (avail.y - 190.0_f32).max(165.0_f32));
    let lower_h = (avail.y - upper_h - tool_strip_h - 14.0_f32).max(135.0_f32);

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
                        ui.label(
                            egui::RichText::new("Bins")
                                .strong()
                                .size(11.0_f32)
                                .color(theme::TEXT_SECONDARY),
                        );
                        ui.separator();
                        let _ = ui
                            .selectable_label(true, "Master")
                            .on_hover_text("Root project bin");
                        ui.add_space(12.0_f32);
                        ui.label(
                            egui::RichText::new("Smart Bins")
                                .strong()
                                .size(10.5_f32)
                                .color(theme::TEXT_SECONDARY),
                        );
                        ui.separator();
                        ui.label(
                            egui::RichText::new("Keywords")
                                .size(10.0_f32)
                                .color(theme::TEXT_MUTED),
                        );
                        ui.label(
                            egui::RichText::new("Collections")
                                .size(10.0_f32)
                                .color(theme::TEXT_MUTED),
                        );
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
                        ui.label(
                            egui::RichText::new(hdr)
                                .strong()
                                .size(11.0_f32)
                                .color(theme::TEXT_SECONDARY),
                        );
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
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new(&asset.name).size(10.5_f32),
                                            );
                                            if ui
                                                .small_button("Add")
                                                .on_hover_text("Append asset to timeline")
                                                .clicked()
                                            {
                                                let tid = if asset.name.ends_with(".wav") {
                                                    2
                                                } else {
                                                    1
                                                };
                                                engine.append_media_asset(asset.id, tid, None);
                                            }
                                        });
                                    }
                                } else if state.left_tab == 4 {
                                    draw_keyframes_panel(ui, snap, engine);
                                } else {
                                    let items: &[&str] = match state.left_tab {
                                        1 => &[
                                            "Cross Dissolve",
                                            "Dip to Color",
                                            "Gaussian Blur",
                                            "Color Balance",
                                            "Masking",
                                        ],
                                        2 => &[
                                            "Tracks",
                                            "Markers",
                                            "Flags",
                                            "Keyframes",
                                        ],
                                        3 => &[
                                            "Local SFX Library",
                                            "Audio Transitions",
                                            "Fairlight FX",
                                            "Favorites",
                                        ],
                                        _ => &["Add KF", "Rem KF", "Param"],
                                    };
                                    for item in items {
                                        ui.label(
                                            egui::RichText::new(*item)
                                                .size(10.5_f32)
                                                .color(theme::TEXT_SECONDARY),
                                        );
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
                let hdr_h = 20.0_f32;
                let tr_h = 28.0_f32;
                let scr_h = (upper_h - hdr_h - tr_h - 6.0_f32).max(100.0_f32);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("FIT")
                            .monospace()
                            .size(10.0_f32)
                            .color(theme::TEXT_SECONDARY),
                    )
                    .on_hover_text("Viewer zoom level");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(&snap.timecode)
                                .monospace()
                                .strong()
                                .size(10.0_f32)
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
                    p.text(
                        Pos2::new(rect.left() + 8.0_f32, rect.top() + 8.0_f32),
                        Align2::LEFT_TOP,
                        &clip.name,
                        FontId::proportional(11.0_f32),
                        Color32::from_rgba_unmultiplied(240, 240, 245, 210),
                    );
                } else if tl.tracks.iter().all(|t| t.clips.is_empty()) {
                    p.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        "Drop video, image, or audio onto timeline",
                        FontId::proportional(11.5_f32),
                        theme::TEXT_MUTED,
                    );
                }
                ui.horizontal(|ui| {
                    if ui
                        .small_button("|<")
                        .on_hover_text("Timeline Start (Home)")
                        .clicked()
                    {
                        engine.apply_action(Action::JumpBoundary { to_end: false });
                    }
                    if ui
                        .small_button("<")
                        .on_hover_text("Step Back 1 Frame (Left)")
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
                        .on_hover_text("Step Forward 1 Frame (Right)")
                        .clicked()
                    {
                        engine.apply_action(Action::StepFrame { delta: 1 });
                    }
                    if ui
                        .small_button(">|")
                        .on_hover_text("Timeline End (End)")
                        .clicked()
                    {
                        engine.apply_action(Action::JumpBoundary { to_end: true });
                    }
                });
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
                            ui.horizontal(|ui| {
                                for (i, t) in ["Video", "Audio", "FX", "Trans", "Image", "File"]
                                    .iter()
                                    .enumerate()
                                {
                                    if ui
                                        .selectable_label(
                                            state.inspector_tab == i,
                                            egui::RichText::new(*t).size(9.5_f32),
                                        )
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
                                .and_then(|id| {
                                    tl.tracks
                                        .iter()
                                        .flat_map(|t| t.clips.iter())
                                        .find(|c| c.id == id)
                                })
                                .cloned()
                            {
                                ui.label(egui::RichText::new(&clip.name).strong().size(11.0_f32));
                                ui.label(
                                    egui::RichText::new(format!(
                                        "Start: {}f  Dur: {}f  In: {}f",
                                        clip.start_frame,
                                        clip.duration_frames,
                                        clip.source_in_frame
                                    ))
                                    .monospace()
                                    .size(10.0_f32)
                                    .color(theme::TEXT_MUTED),
                                );
                                ui.horizontal(|ui| {
                                    if ui
                                        .small_button("L -1f")
                                        .on_hover_text("Trim left edge back 1 frame")
                                        .clicked()
                                    {
                                        engine.trim_clip(clip.id, "left", -1);
                                    }
                                    if ui
                                        .small_button("L +1f")
                                        .on_hover_text("Trim left edge forward 1 frame")
                                        .clicked()
                                    {
                                        engine.trim_clip(clip.id, "left", 1);
                                    }
                                    if ui
                                        .small_button("R -1f")
                                        .on_hover_text("Trim right edge back 1 frame")
                                        .clicked()
                                    {
                                        engine.trim_clip(clip.id, "right", -1);
                                    }
                                    if ui
                                        .small_button("R +1f")
                                        .on_hover_text("Trim right edge forward 1 frame")
                                        .clicked()
                                    {
                                        engine.trim_clip(clip.id, "right", 1);
                                    }
                                });
                                ui.separator();
                                let mut g = clip.grade.clone();
                                let mut changed = false;
                                changed |= ui
                                    .add(
                                        egui::Slider::new(&mut g.contrast, 0.0_f32..=2.0_f32)
                                            .text("Contrast"),
                                    )
                                    .changed();
                                changed |= ui
                                    .add(
                                        egui::Slider::new(&mut g.saturation, 0.0_f32..=2.0_f32)
                                            .text("Sat"),
                                    )
                                    .changed();
                                changed |= ui
                                    .add(
                                        egui::Slider::new(&mut g.gain, 0.0_f32..=2.0_f32)
                                            .text("Gain"),
                                    )
                                    .changed();
                                if changed {
                                    engine.update_selected_grade(g);
                                }
                                ui.separator();
                                let local_frame = (tl.playhead_frame - clip.start_frame).clamp(
                                    0,
                                    clip.duration_frames.saturating_sub(1).max(0),
                                );
                                let mut tr = clip.eval_transform(local_frame);
                                let mut tr_changed = false;
                                tr_changed |= draw_kf_slider(
                                    ui,
                                    engine,
                                    &clip,
                                    local_frame,
                                    "Pos X",
                                    "pos_x",
                                    &mut tr.pos_x,
                                    -1920.0_f32..=1920.0_f32,
                                );
                                tr_changed |= draw_kf_slider(
                                    ui,
                                    engine,
                                    &clip,
                                    local_frame,
                                    "Pos Y",
                                    "pos_y",
                                    &mut tr.pos_y,
                                    -1080.0_f32..=1080.0_f32,
                                );
                                tr_changed |= draw_kf_slider(
                                    ui,
                                    engine,
                                    &clip,
                                    local_frame,
                                    "Scale X",
                                    "scale_x",
                                    &mut tr.scale_x,
                                    0.1_f32..=4.0_f32,
                                );
                                tr_changed |= draw_kf_slider(
                                    ui,
                                    engine,
                                    &clip,
                                    local_frame,
                                    "Scale Y",
                                    "scale_y",
                                    &mut tr.scale_y,
                                    0.1_f32..=4.0_f32,
                                );
                                tr_changed |= draw_kf_slider(
                                    ui,
                                    engine,
                                    &clip,
                                    local_frame,
                                    "Rotate",
                                    "rotation",
                                    &mut tr.rotation_deg,
                                    -180.0_f32..=180.0_f32,
                                );
                                tr_changed |= draw_kf_slider(
                                    ui,
                                    engine,
                                    &clip,
                                    local_frame,
                                    "Opacity",
                                    "opacity",
                                    &mut tr.opacity,
                                    0.0_f32..=1.0_f32,
                                );
                                tr_changed |= ui
                                    .add(
                                        egui::Slider::new(&mut tr.speed, 0.1_f32..=4.0_f32)
                                            .text("Speed"),
                                    )
                                    .changed();
                                tr_changed |= ui
                                    .add(
                                        egui::Slider::new(&mut tr.volume_db, -48.0_f32..=12.0_f32)
                                            .text("Vol dB"),
                                    )
                                    .changed();
                                if tr_changed {
                                    engine.update_selected_transform_at_playhead(tr);
                                }
                            } else {
                                ui.add_space(40.0_f32);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        egui::RichText::new("Nothing to inspect")
                                            .size(12.5_f32)
                                            .color(theme::TEXT_MUTED),
                                    );
                                });
                            }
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

    // ── EDIT TOOLBAR ROW ─────────────────────────────────────────────────────
    egui::Frame::NONE
        .fill(theme::BG_BAR)
        .stroke(Stroke::new(1.0_f32, theme::BORDER))
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.set_min_size(Vec2::new(avail.x - 16.0_f32, tool_strip_h - 6.0_f32));
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(snap.active_tool == Tool::Select, "Select [A]")
                    .on_hover_text("Normal selection mode (A)")
                    .clicked()
                {
                    engine.apply_action(Action::SelectTool { tool: Tool::Select });
                }
                if ui
                    .selectable_label(snap.active_tool == Tool::Blade, "Blade [B]")
                    .on_hover_text("Blade / razor edit mode (B)")
                    .clicked()
                {
                    engine.apply_action(Action::SelectTool { tool: Tool::Blade });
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
                    .small_button("Lift")
                    .on_hover_text("Lift delete selected clip (Delete)")
                    .clicked()
                {
                    engine.apply_action(Action::DeleteClip { ripple: false });
                }
                if ui
                    .small_button("Ripple")
                    .on_hover_text("Ripple delete selected clip (Backspace)")
                    .clicked()
                {
                    engine.apply_action(Action::DeleteClip { ripple: true });
                }
                ui.separator();
                let snapping = engine.is_snapping();
                if ui
                    .selectable_label(snapping, "Snap")
                    .on_hover_text("Snap to edit points, markers, and playhead")
                    .clicked()
                {
                    engine.set_snapping(!snapping);
                }
                let linked = engine.is_linked_selection();
                if ui
                    .selectable_label(linked, "Link")
                    .on_hover_text("Keep linked video and audio clips paired")
                    .clicked()
                {
                    engine.set_linked_selection(!linked);
                }
                ui.separator();
                if ui
                    .small_button("Marker")
                    .on_hover_text("Add marker at playhead (M)")
                    .clicked()
                {
                    engine.apply_action(Action::AddMarker);
                }
                if ui
                    .small_button("In")
                    .on_hover_text("Mark In point (I)")
                    .clicked()
                {
                    engine.apply_action(Action::MarkIn);
                }
                if ui
                    .small_button("Out")
                    .on_hover_text("Mark Out point (O)")
                    .clicked()
                {
                    engine.apply_action(Action::MarkOut);
                }
                if ui
                    .small_button("Clear")
                    .on_hover_text("Clear In/Out marks")
                    .clicked()
                {
                    engine.apply_action(Action::ClearMarks);
                }
                ui.separator();
                if ui
                    .small_button("+V")
                    .on_hover_text("Add Video track")
                    .clicked()
                {
                    let count = tl
                        .tracks
                        .iter()
                        .filter(|t| t.kind == TrackKind::Video)
                        .count()
                        + 1;
                    let _ = engine.add_track(&format!("Video {count}"), TrackKind::Video);
                }
                if ui
                    .small_button("+A")
                    .on_hover_text("Add Audio track")
                    .clicked()
                {
                    let count = tl
                        .tracks
                        .iter()
                        .filter(|t| t.kind == TrackKind::Audio)
                        .count()
                        + 1;
                    let _ = engine.add_track(&format!("Audio {count}"), TrackKind::Audio);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(
                            tc.format_timeline_frames(tl.playhead_frame, nle_core::DEFAULT_TIMELINE_START_HOUR),
                        )
                        .monospace()
                        .size(11.0_f32)
                        .color(theme::TEXT_PRIMARY),
                    );
                    ui.add(
                        egui::Slider::new(&mut state.timeline_zoom, 1.0_f32..=8.0_f32)
                            .show_value(false)
                            .text("Zoom"),
                    );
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
    let mixer_w = if state.show_mixer { 168.0_f32 } else { 0.0_f32 };
    let tl_w = (avail.x
        - param_w
        - mixer_w
        - if state.show_parameters { 6.0_f32 } else { 0.0_f32 }
        - if state.show_mixer { 6.0_f32 } else { 0.0_f32 })
    .max(240.0_f32);

    ui.horizontal(|ui| {
        if state.show_parameters {
            ui.allocate_ui_with_layout(
                Vec2::new(param_w, lower_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::Frame::NONE
                        .fill(theme::BG_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(param_w - 12.0_f32, lower_h - 12.0_f32));
                            ui.label(
                                egui::RichText::new("Parameters")
                                    .strong()
                                    .size(11.0_f32)
                                    .color(theme::TEXT_SECONDARY),
                            );
                            ui.separator();
                            ui.label(
                                egui::RichText::new(format!("FPS: {}", tl.fps))
                                    .monospace()
                                    .size(10.0_f32)
                                    .color(theme::TEXT_MUTED),
                            );
                            ui.label(
                                egui::RichText::new(format!("Tracks: {}", tl.tracks.len()))
                                    .monospace()
                                    .size(10.0_f32)
                                    .color(theme::TEXT_MUTED),
                            );
                            ui.label(
                                egui::RichText::new(format!("Markers: {}", tl.markers.len()))
                                    .monospace()
                                    .size(10.0_f32)
                                    .color(theme::TEXT_MUTED),
                            );
                        });
                },
            );
            draw_v_splitter(ui, lower_h, |dx| {
                state.param_ratio =
                    (state.param_ratio + dx / avail.x.max(1.0_f32)).clamp(0.08_f32, 0.28_f32);
            });
        }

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

                let hdr_w = 132.0_f32;
                p.line_segment(
                    [
                        Pos2::new(rect.left() + hdr_w, rect.top()),
                        Pos2::new(rect.left() + hdr_w, rect.bottom()),
                    ],
                    Stroke::new(1.0_f32, theme::BORDER_STRONG),
                );
                p.text(
                    Pos2::new(rect.left() + hdr_w * 0.5_f32, rect.top() + 20.0_f32),
                    Align2::CENTER_CENTER,
                    tc.format_frames(tl.playhead_frame),
                    FontId::monospace(13.5_f32),
                    theme::TEXT_PRIMARY,
                );
                p.line_segment(
                    [
                        Pos2::new(rect.left() + hdr_w, rect.top() + 28.0_f32),
                        Pos2::new(rect.right(), rect.top() + 28.0_f32),
                    ],
                    Stroke::new(1.0_f32, theme::BORDER_STRONG),
                );

                let base_frames = tl.total_duration_frames().max(24) as f32;
                let total_frames = (base_frames / state.timeline_zoom.max(1.0_f32)).max(12.0_f32);
                let lane_left = rect.left() + hdr_w;
                let lane_w = (rect.width() - hdr_w).max(100.0_f32);
                let ruler_rect = Rect::from_min_size(
                    Pos2::new(lane_left, rect.top()),
                    Vec2::new(lane_w, 28.0_f32),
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
                    scrub_frame = Some((ratio * total_frames).round() as i64);
                }

                // Ruler timecode ticks
                let fps = i64::from(tl.fps.max(1));
                let step_secs = (total_frames / fps as f32 / 8.0_f32).ceil().max(1.0_f32) as i64;
                let major_step = step_secs * fps;
                let mut tf = 0_i64;
                while tf <= total_frames as i64 {
                    let tx = lane_left + (tf as f32 / total_frames) * lane_w;
                    p.line_segment(
                        [
                            Pos2::new(tx, ruler_rect.bottom() - 8.0_f32),
                            Pos2::new(tx, ruler_rect.bottom()),
                        ],
                        Stroke::new(1.0_f32, theme::TEXT_MUTED),
                    );
                    p.text(
                        Pos2::new(tx + 3.0_f32, ruler_rect.top() + 5.0_f32),
                        Align2::LEFT_TOP,
                        tc.format_frames(tf),
                        FontId::monospace(8.5_f32),
                        theme::TEXT_MUTED,
                    );
                    tf += major_step;
                }

                let row_h = ((lower_h - 32.0_f32) / tl.tracks.len().max(1) as f32).max(38.0_f32);
                let mut clicked_clip: Option<u64> = None;
                let mut toggle_mute: Option<u64> = None;
                let mut toggle_lock: Option<u64> = None;
                let mut move_op: Option<(u64, i64)> = None;
                let mut new_thumbs_this_frame = 0_usize;

                for (ti, track) in tl.tracks.iter().enumerate() {
                    let ry = rect.top() + 30.0_f32 + (ti as f32) * row_h;
                    let stripe = if track.kind == TrackKind::Video {
                        theme::ACCENT_RED
                    } else {
                        theme::ACCENT_GREEN
                    };
                    p.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(rect.left(), ry),
                            Vec2::new(3.0_f32, row_h - 2.0_f32),
                        ),
                        CornerRadius::ZERO,
                        stripe,
                    );
                    let badge = if track.kind == TrackKind::Video {
                        format!("V{}", ti + 1)
                    } else {
                        format!("A{}", ti + 1)
                    };
                    p.text(
                        Pos2::new(rect.left() + 8.0_f32, ry + 11.0_f32),
                        Align2::LEFT_CENTER,
                        badge,
                        FontId::monospace(9.5_f32),
                        Color32::WHITE,
                    );
                    p.text(
                        Pos2::new(rect.left() + 28.0_f32, ry + 11.0_f32),
                        Align2::LEFT_CENTER,
                        &track.name,
                        FontId::proportional(10.0_f32),
                        theme::TEXT_SECONDARY,
                    );
                    p.text(
                        Pos2::new(rect.left() + 8.0_f32, ry + row_h - 9.0_f32),
                        Align2::LEFT_CENTER,
                        format!(
                            "{} Clip{}",
                            track.clips.len(),
                            if track.clips.len() == 1 { "" } else { "s" }
                        ),
                        FontId::proportional(8.5_f32),
                        theme::TEXT_MUTED,
                    );
                    let lock_rect = Rect::from_min_size(
                        Pos2::new(rect.left() + 74.0_f32, ry + row_h - 17.0_f32),
                        Vec2::new(22.0_f32, 14.0_f32),
                    );
                    let mute_rect = Rect::from_min_size(
                        Pos2::new(rect.left() + 100.0_f32, ry + row_h - 17.0_f32),
                        Vec2::new(22.0_f32, 14.0_f32),
                    );
                    p.rect_filled(
                        lock_rect,
                        CornerRadius::same(2),
                        if track.locked {
                            theme::ACCENT_AMBER
                        } else {
                            theme::BG_PANEL_RAISED
                        },
                    );
                    p.text(
                        lock_rect.center(),
                        Align2::CENTER_CENTER,
                        "L",
                        FontId::proportional(8.5_f32),
                        Color32::WHITE,
                    );
                    p.rect_filled(
                        mute_rect,
                        CornerRadius::same(2),
                        if track.muted {
                            theme::ACCENT_RED
                        } else {
                            theme::BG_PANEL_RAISED
                        },
                    );
                    p.text(
                        mute_rect.center(),
                        Align2::CENTER_CENTER,
                        "M",
                        FontId::proportional(8.5_f32),
                        Color32::WHITE,
                    );
                    if ui
                        .interact(
                            lock_rect,
                            ui.id().with(("edit_lk", track.id)),
                            Sense::click(),
                        )
                        .on_hover_text("Lock/unlock track")
                        .clicked()
                    {
                        toggle_lock = Some(track.id);
                    }
                    if ui
                        .interact(
                            mute_rect,
                            ui.id().with(("edit_mt", track.id)),
                            Sense::click(),
                        )
                        .on_hover_text("Mute/unmute track")
                        .clicked()
                    {
                        toggle_mute = Some(track.id);
                    }
                    p.line_segment(
                        [
                            Pos2::new(rect.left(), ry + row_h),
                            Pos2::new(rect.right(), ry + row_h),
                        ],
                        Stroke::new(1.0_f32, theme::BORDER),
                    );

                    for clip in &track.clips {
                        let x0 = lane_left + (clip.start_frame as f32 / total_frames) * lane_w;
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
                            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 55)),
                        );

                        // Paint real video filmstrip thumbnails inside the clip capsule.
                        if track.kind == TrackKind::Video
                            && let Some(asset_id) = clip.asset_id
                            && crect.height() >= 18.0_f32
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
                            let thumb_h = (crect.height() - 14.0_f32).max(14.0_f32);
                            let thumb_w = (thumb_h * aspect).max(18.0_f32);
                            let req_h = 54_u32;
                            let req_w = ((req_h as f32 * aspect).round() as u32).clamp(24, 160);
                            let tiles = ((crect.width() / thumb_w).ceil() as usize).clamp(1, 12);
                            for tile in 0..tiles {
                                let tx = crect.left() + (tile as f32) * thumb_w;
                                if tx >= crect.right() {
                                    break;
                                }
                                let tw = (crect.right() - tx).min(thumb_w);
                                let trect = Rect::from_min_size(
                                    Pos2::new(tx, crect.top() + 13.0_f32),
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
                                    && new_thumbs_this_frame < 2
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
                                    p.image(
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
                        } else if track.kind == TrackKind::Audio
                            && !snap.waveform_samples.is_empty()
                        {
                            // Draw real decoded PCM waveform bars inside the green audio clip capsule.
                            let top = crect.top() + 14.0_f32;
                            let bot = crect.bottom() - 2.0_f32;
                            let mid = (top + bot) * 0.5_f32;
                            let half_max = ((bot - top) * 0.48_f32).max(2.0_f32);
                            let bars = ((crect.width() / 2.5_f32) as usize)
                                .clamp(1, snap.waveform_samples.len());
                            let step = crect.width() / bars as f32;
                            for i in 0..bars {
                                let sample_idx = i * snap.waveform_samples.len() / bars.max(1);
                                let peak =
                                    snap.waveform_samples[sample_idx].clamp(0.0_f32, 1.0_f32);
                                let h = (peak * half_max).max(0.5_f32);
                                let bx = crect.left() + (i as f32) * step + step * 0.5_f32;
                                p.line_segment(
                                    [Pos2::new(bx, mid - h), Pos2::new(bx, mid + h)],
                                    Stroke::new(1.5_f32, Color32::from_rgb(168, 232, 198)),
                                );
                            }
                        }

                        // Bottom title bar with vector chain-link & FX sparkle badges + duration.
                        let bar_rect = Rect::from_min_size(
                            Pos2::new(crect.left(), crect.bottom() - 14.0_f32),
                            Vec2::new(cw, 14.0_f32),
                        );
                        p.rect_filled(
                            bar_rect,
                            CornerRadius::same(2),
                            Color32::from_rgba_unmultiplied(0, 0, 0, 185),
                        );
                        let mut text_x = bar_rect.left() + 4.0_f32;
                        if clip.linked_clip_id.is_some() && cw >= 28.0_f32 {
                            crate::icons::draw_badge_link(
                                &p,
                                Pos2::new(text_x + 5.0_f32, bar_rect.center().y),
                                9.0_f32,
                                Color32::from_rgb(220, 224, 232),
                            );
                            text_x += 13.0_f32;
                        }
                        if !clip.keyframes.is_empty() && cw >= 42.0_f32 {
                            crate::icons::draw_badge_fx(
                                &p,
                                Pos2::new(text_x + 4.0_f32, bar_rect.center().y),
                                8.5_f32,
                                theme::ACCENT_CYAN,
                            );
                            text_x += 11.0_f32;
                        }
                        let secs = (clip.duration_frames.max(0) / i64::from(tl.fps.max(1))) as u32;
                        let label = format!("{}  {:02}:{:02}", clip.name, secs / 60, secs % 60);
                        p.text(
                            Pos2::new(text_x, bar_rect.center().y),
                            Align2::LEFT_CENTER,
                            label,
                            FontId::proportional(8.8_f32),
                            Color32::WHITE,
                        );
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
                        let cresp = ui.interact(
                            crect,
                            ui.id().with(("edit_clip", clip.id)),
                            Sense::click_and_drag(),
                        );
                        if cresp.clicked() {
                            clicked_clip = Some(clip.id);
                        }
                        if cresp.dragged() {
                            let df = (cresp.drag_delta().x / lane_w) * total_frames;
                            let raw_start = (clip.start_frame + df.round() as i64).max(0);
                            let snapped = engine.snap_frame(raw_start, 4);
                            if snapped != clip.start_frame {
                                move_op = Some((clip.id, snapped));
                            }
                        }
                    }
                }

                // Transition wedges drawn directly on timeline edit points.
                for tr in &tl.transitions {
                    let tx = lane_left + (tr.frame as f32 / total_frames) * lane_w;
                    let tw = ((tr.duration_frames as f32 / total_frames) * lane_w).max(6.0_f32);
                    let trect = Rect::from_center_size(
                        Pos2::new(tx, rect.top() + 36.0_f32),
                        Vec2::new(tw, 10.0_f32),
                    );
                    p.rect_filled(trect, CornerRadius::same(1), theme::ACCENT_AMBER);
                }

                let ph_x = lane_left + (tl.playhead_frame as f32 / total_frames) * lane_w;
                p.line_segment(
                    [Pos2::new(ph_x, rect.top()), Pos2::new(ph_x, rect.bottom())],
                    Stroke::new(1.5_f32, Color32::WHITE),
                );
                p.rect_filled(
                    Rect::from_center_size(
                        Pos2::new(ph_x, rect.top() + 5.0_f32),
                        Vec2::new(9.0_f32, 10.0_f32),
                    ),
                    CornerRadius::same(1),
                    theme::ACCENT_RED,
                );

                if let Some(frame) = scrub_frame {
                    engine.scrub_playhead(frame, 0.0);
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
                if let Some((cid, new_start)) = move_op {
                    engine.move_clip(cid, new_start, None);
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
                            ui.label(
                                egui::RichText::new("Mixer  ·  FX → DY → EQ")
                                    .strong()
                                    .size(10.0_f32)
                                    .color(theme::TEXT_SECONDARY),
                            );
                            ui.separator();
                            let audio_tracks: Vec<(u64, String, bool)> = snap
                                .project
                                .timeline
                                .tracks
                                .iter()
                                .filter(|t| t.kind == TrackKind::Audio)
                                .map(|t| (t.id, t.name.clone(), t.muted))
                                .collect();
                            for (tid, tname, muted) in audio_tracks {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(&tname).size(9.5_f32).color(theme::TEXT_PRIMARY));
                                    if ui
                                        .selectable_label(muted, egui::RichText::new("M").size(9.0_f32))
                                        .on_hover_text("Mute track")
                                        .clicked()
                                    {
                                        engine.toggle_track_mute(tid);
                                    }
                                });
                            }
                            ui.separator();
                            let (ml, mr) = snap.meter_levels;
                            ui.label(
                                egui::RichText::new(format!("L {:.2}   R {:.2}", ml, mr))
                                    .monospace()
                                    .size(9.5_f32)
                                    .color(if ml > 0.01 || mr > 0.01 {
                                        theme::ACCENT_GREEN
                                    } else {
                                        theme::TEXT_MUTED
                                    }),
                            );
                        });
                },
            );
        }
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
        ui.spacing_mut().slider_width = (ui.available_width() - 96.0_f32).clamp(60.0_f32, 170.0_f32);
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
    let Some(clip) = snap
        .selected_clip_id
        .and_then(|id| {
            tl.tracks
                .iter()
                .flat_map(|t| t.clips.iter())
                .find(|c| c.id == id)
        })
        .cloned()
    else {
        ui.label(
            egui::RichText::new("Select a clip to edit keyframes")
                .size(9.5_f32)
                .color(theme::TEXT_MUTED),
        );
        return;
    };
    let local = (tl.playhead_frame - clip.start_frame)
        .clamp(0, clip.duration_frames.saturating_sub(1).max(0));
    let eval = clip.eval_transform(local);
    ui.label(
        egui::RichText::new(&clip.name)
            .size(10.0_f32)
            .color(theme::TEXT_PRIMARY),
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
        let animated = clip.has_keyframes(key);
        let at_key = clip.keyframe_at(key, local).is_some();
        let value = transform_param(&eval, key).unwrap_or(0.0_f32);
        let (glyph, color) = kf_marker(animated, at_key);
        ui.horizontal(|ui| {
            let tip = if at_key {
                format!("Remove {label} keyframe at {local}f")
            } else {
                format!("Add {label} keyframe at {local}f")
            };
            if ui
                .small_button(egui::RichText::new(glyph).color(color))
                .on_hover_text(tip)
                .clicked()
            {
                engine.toggle_selected_keyframe(key, value);
            }
            ui.label(
                egui::RichText::new(label)
                    .size(9.5_f32)
                    .color(if animated {
                        theme::TEXT_PRIMARY
                    } else {
                        theme::TEXT_SECONDARY
                    }),
            );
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
    for (param, frame, value) in clip.keyframes.clone() {
        let label = KEYFRAME_PARAMS
            .iter()
            .find(|(k, _)| *k == param)
            .map_or(param.as_str(), |(_, l)| *l);
        ui.horizontal(|ui| {
            let on_playhead = frame == local;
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
                    remove = Some((param.clone(), frame));
                }
                if ui
                    .small_button("Go")
                    .on_hover_text("Move playhead to keyframe")
                    .clicked()
                {
                    go_to = Some(frame);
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
