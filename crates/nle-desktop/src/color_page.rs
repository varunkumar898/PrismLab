use crate::nodes::{self, NodeGraph, NodeKind};
use crate::preview::PreviewTexture;
use crate::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Sense, Stroke, StrokeKind, Vec2,
};
use nle_core::{ColorGrade, EditorEngine, EditorSnapshot, ScopeData, WorkingSpace};
use std::path::Path;

#[derive(Debug)]
pub struct ColorPageState {
    pub active_left_tab: usize, // 0=Gallery, 1=LUTs, 2=Media Pool, 3=Clips
    pub show_bars: bool,
    pub show_effects: bool,
    pub show_lightbox: bool,
    pub show_timeline: bool,
    pub fx_search: String,
    pub scope_tab: usize, // 0=RGB Parade, 1=Keyframes
    pub top_ratio: f32,
    pub node_ratio: f32,
    pub fx_ratio: f32,
    pub left_bot_ratio: f32,
    pub lut_path: String,
    pub status_msg: String,
    pub preview: PreviewTexture,
}

impl Default for ColorPageState {
    fn default() -> Self {
        Self::new()
    }
}

impl ColorPageState {
    pub fn new() -> Self {
        Self {
            active_left_tab: 3,
            show_bars: true,
            show_effects: true,
            show_lightbox: false,
            show_timeline: false,
            fx_search: String::new(),
            scope_tab: 0,
            top_ratio: 0.50_f32,
            node_ratio: 0.24_f32,
            fx_ratio: 0.22_f32,
            left_bot_ratio: 0.52_f32,
            lut_path: String::new(),
            status_msg: String::new(),
            preview: PreviewTexture::default(),
        }
    }
}

pub fn draw_color_toolbar(ui: &mut egui::Ui, state: &mut ColorPageState, snap: &EditorSnapshot) {
    ui.horizontal_centered(|ui| {
        for (idx, (lbl, tip)) in [
            ("Gallery", "Reference stills and saved grades"),
            ("LUTs", "Browse 1D/3D lookup tables"),
            ("Media Pool", "Browse project media assets"),
            ("Clips", "Toggle timeline clip thumbnails strip"),
        ]
        .iter()
        .enumerate()
        {
            if ui
                .selectable_label(
                    state.active_left_tab == idx,
                    egui::RichText::new(*lbl).size(11.0_f32).color(
                        if state.active_left_tab == idx {
                            Color32::WHITE
                        } else {
                            theme::TEXT_SECONDARY
                        },
                    ),
                )
                .on_hover_text(*tip)
                .clicked()
            {
                state.active_left_tab = idx;
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .selectable_label(state.show_lightbox, "Lightbox")
                .on_hover_text("Overview grid of all clip grades")
                .clicked()
            {
                state.show_lightbox = !state.show_lightbox;
            }
            if ui
                .selectable_label(state.show_effects, "Effects")
                .on_hover_text("Toggle Color Effects library")
                .clicked()
            {
                state.show_effects = !state.show_effects;
            }
            if ui
                .selectable_label(!state.show_lightbox, "Nodes")
                .on_hover_text("Node graph editor")
                .clicked()
            {
                state.show_lightbox = false;
            }
            if ui
                .selectable_label(state.show_timeline, "Timeline")
                .on_hover_text("Toggle mini timeline clip strip")
                .clicked()
            {
                state.show_timeline = !state.show_timeline;
            }
            ui.separator();
            ui.label(
                egui::RichText::new(&snap.project.name)
                    .size(11.0_f32)
                    .color(theme::TEXT_SECONDARY),
            );
        });
    });
}

pub fn draw_color_page(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    graph: &mut NodeGraph,
    state: &mut ColorPageState,
) {
    let avail = ui.available_size();
    let strip_h = if state.show_timeline {
        72.0_f32.min((avail.y * 0.18_f32).max(56.0_f32))
    } else {
        0.0_f32
    };
    let strip_gap = if state.show_timeline {
        6.0_f32
    } else {
        0.0_f32
    };
    let usable_h = (avail.y - strip_h - strip_gap).max(300.0_f32);
    let top_h =
        (usable_h * state.top_ratio).clamp(150.0_f32, (usable_h - 170.0_f32).max(160.0_f32));
    let bot_h = (usable_h - top_h - 10.0_f32).max(140.0_f32);

    let fx_w = if state.show_effects {
        (avail.x * state.fx_ratio).clamp(150.0_f32, (avail.x * 0.34_f32).max(170.0_f32))
    } else {
        0.0_f32
    };
    let node_w = (avail.x * state.node_ratio).clamp(160.0_f32, (avail.x * 0.38_f32).max(180.0_f32));
    let sp_top = 6.0_f32 + if state.show_effects { 6.0_f32 } else { 0.0_f32 };
    let viewer_w = (avail.x - fx_w - node_w - sp_top).max(200.0_f32);

    let (pw, ph) = engine.preview_dimensions(960, 540);
    let frame_img = engine.preview_frame(pw, ph);

    // ── UPPER ROW: Lightbox Grid OR Viewer | Node Grid | Effects Library ─────
    if state.show_lightbox {
        draw_lightbox_grid(ui, engine, snap, Vec2::new(avail.x, top_h));
    } else {
        ui.horizontal(|ui| {
            let (v_rect, _) = ui.allocate_exact_size(Vec2::new(viewer_w, top_h), Sense::hover());
            let vp = ui.painter_at(v_rect);
            vp.rect_filled(v_rect, CornerRadius::ZERO, theme::BG_VIEWER);
            vp.rect_stroke(
                v_rect,
                CornerRadius::ZERO,
                Stroke::new(1.0_f32, theme::BORDER),
                StrokeKind::Inside,
            );
            let lut_salt = engine.lut_name().map_or(0_u64, |n| n.len() as u64);
            state.preview.paint_with_source(
                ui,
                v_rect,
                &frame_img,
                (
                    snap.revision,
                    snap.project.timeline.playhead_frame,
                    lut_salt,
                    "color_preview",
                ),
            );
            vp.text(
                Pos2::new(v_rect.left() + 8.0_f32, v_rect.top() + 6.0_f32),
                Align2::LEFT_TOP,
                "FIT",
                FontId::monospace(9.5_f32),
                theme::TEXT_MUTED,
            );
            let tc_display = if snap.timeline_timecode.is_empty() {
                &snap.timecode
            } else {
                &snap.timeline_timecode
            };
            vp.text(
                Pos2::new(v_rect.right() - 8.0_f32, v_rect.top() + 6.0_f32),
                Align2::RIGHT_TOP,
                tc_display,
                FontId::monospace(10.0_f32),
                Color32::WHITE,
            );
            vp.text(
                Pos2::new(v_rect.left() + 8.0_f32, v_rect.bottom() - 8.0_f32),
                Align2::LEFT_BOTTOM,
                format!(
                    "Space: {}",
                    if engine.color_pipeline().working_space == WorkingSpace::LinearRec709 {
                        "Linear Rec.709"
                    } else {
                        "ACEScg"
                    }
                ),
                FontId::monospace(9.0_f32),
                theme::TEXT_SECONDARY,
            );

            draw_v_splitter(ui, top_h, |dx| {
                state.node_ratio =
                    (state.node_ratio - dx / avail.x.max(1.0_f32)).clamp(0.14_f32, 0.38_f32);
            });

            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Clip")
                            .strong()
                            .size(10.5_f32)
                            .color(theme::TEXT_SECONDARY),
                    );
                    if ui
                        .small_button("+ Serial")
                        .on_hover_text("Append serial corrector node")
                        .clicked()
                    {
                        graph.add_node(NodeKind::ColorCorrect);
                    }
                    if ui
                        .small_button("Bypass")
                        .on_hover_text("Toggle bypass on selected node")
                        .clicked()
                    {
                        graph.toggle_bypass_selected();
                    }
                });
                let exec = graph.to_exec_graph();
                match exec.topological_order() {
                    Ok(order) => {
                        ui.label(
                            egui::RichText::new(format!(
                                "DAG valid · {} nodes · topo {:?}",
                                order.len(),
                                order
                            ))
                            .monospace()
                            .size(8.5_f32)
                            .color(theme::TEXT_MUTED),
                        );
                    }
                    Err(err) => {
                        ui.label(
                            egui::RichText::new(format!("Graph error: {err}"))
                                .size(9.5_f32)
                                .color(theme::ACCENT_RED),
                        );
                    }
                }
                nodes::draw_node_graph(
                    ui,
                    graph,
                    "color_nodes",
                    Vec2::new(node_w, (top_h - 38.0_f32).max(100.0_f32)),
                );
            });

            if state.show_effects {
                draw_v_splitter(ui, top_h, |dx| {
                    state.fx_ratio =
                        (state.fx_ratio - dx / avail.x.max(1.0_f32)).clamp(0.12_f32, 0.34_f32);
                });
                ui.allocate_ui_with_layout(
                    Vec2::new(fx_w, top_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        egui::Frame::NONE
                            .fill(theme::BG_PANEL)
                            .stroke(Stroke::new(1.0_f32, theme::BORDER))
                            .inner_margin(egui::Margin::same(6))
                            .show(ui, |ui| {
                                ui.set_min_size(Vec2::new(fx_w - 12.0_f32, top_h - 12.0_f32));
                                ui.label(
                                    egui::RichText::new(format!(
                                        "FX Library ({})  |  Settings",
                                        nle_core::RESOLVE_FX_FAMILIES.len()
                                    ))
                                    .strong()
                                    .size(10.5_f32)
                                    .color(theme::TEXT_SECONDARY),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut state.fx_search)
                                        .hint_text("Filter FX...")
                                        .desired_width((fx_w - 20.0_f32).max(80.0_f32)),
                                );
                                ui.separator();
                                let q = state.fx_search.trim().to_ascii_lowercase();
                                egui::ScrollArea::vertical()
                                    .id_salt("color_fx_scroll")
                                    .show(ui, |ui| {
                                        for fx in nle_core::RESOLVE_FX_FAMILIES {
                                            if !q.is_empty()
                                                && !fx.to_ascii_lowercase().contains(&q)
                                            {
                                                continue;
                                            }
                                            let kind = if fx.contains("Blur")
                                                || fx.contains("Sharpen")
                                                || fx.contains("Texture")
                                            {
                                                NodeKind::Blur
                                            } else if fx.contains("Transform")
                                                || fx.contains("Warp")
                                                || fx.contains("Generate")
                                                || fx.contains("Temporal")
                                            {
                                                NodeKind::Transform
                                            } else {
                                                NodeKind::ColorCorrect
                                            };
                                            if ui
                                                .selectable_label(
                                                    false,
                                                    egui::RichText::new(fx)
                                                        .size(10.5_f32)
                                                        .color(theme::TEXT_SECONDARY),
                                                )
                                                .on_hover_text(format!(
                                                    "Add {fx} node to the active Color graph"
                                                ))
                                                .clicked()
                                            {
                                                graph.add_node(kind);
                                            }
                                        }
                                    });
                            });
                    },
                );
            }
        });
    }

    draw_h_splitter(ui, avail.x, |dy| {
        state.top_ratio = (state.top_ratio + dy / usable_h.max(1.0_f32)).clamp(0.28_f32, 0.72_f32);
    });

    if state.show_timeline {
        draw_mini_timeline_strip(ui, engine, snap, Vec2::new(avail.x, strip_h));
        ui.add_space(strip_gap);
    }

    // ── LOWER ROW: Primaries (Color Bars / Wheels) | Scopes & Keyframes ──────
    let left_w =
        (avail.x * state.left_bot_ratio).clamp(260.0_f32, (avail.x * 0.72_f32).max(280.0_f32));
    let right_w = (avail.x - left_w - 6.0_f32).max(180.0_f32);
    let sel_grade = snap
        .selected_clip_id
        .and_then(|id| {
            snap.project
                .timeline
                .tracks
                .iter()
                .flat_map(|t| t.clips.iter())
                .find(|c| c.id == id)
        })
        .map(|c| c.grade.clone())
        .unwrap_or_default();

    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(left_w, bot_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                egui::Frame::NONE
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(left_w - 16.0_f32, bot_h - 16.0_f32));
                        let mut grade = sel_grade.clone();
                        let mut changed = false;
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Primaries").strong().size(11.0_f32));
                            if ui
                                .selectable_label(state.show_bars, "Color Bars")
                                .on_hover_text("Vertical RGBY bar sliders")
                                .clicked()
                            {
                                state.show_bars = true;
                            }
                            if ui
                                .selectable_label(!state.show_bars, "Wheels")
                                .on_hover_text("Interactive Lift/Gamma/Gain wheels")
                                .clicked()
                            {
                                state.show_bars = false;
                            }
                            if ui
                                .small_button("Reset")
                                .on_hover_text("Reset selected clip grade")
                                .clicked()
                            {
                                grade = ColorGrade::default();
                                changed = true;
                            }
                        });
                        ui.separator();
                        ui.horizontal(|ui| {
                            changed |= ui
                                .add(
                                    egui::DragValue::new(&mut grade.contrast)
                                        .speed(0.02_f32)
                                        .range(0.0_f32..=2.0_f32)
                                        .prefix("Contrast "),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::DragValue::new(&mut grade.saturation)
                                        .speed(0.02_f32)
                                        .range(0.0_f32..=2.0_f32)
                                        .prefix("Sat "),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::DragValue::new(&mut grade.offset)
                                        .speed(0.02_f32)
                                        .range(-1.0_f32..=1.0_f32)
                                        .prefix("Offset "),
                                )
                                .changed();
                        });
                        ui.add_space(6.0_f32);
                        if state.show_bars {
                            let group_w = ((left_w - 44.0_f32) / 4.0_f32).max(86.0_f32);
                            let bars_h = (bot_h - 108.0_f32).max(88.0_f32);
                            ui.horizontal(|ui| {
                                changed |= draw_primary_bar_group(
                                    ui,
                                    "Lift",
                                    &mut grade.lift,
                                    -1.0_f32,
                                    1.0_f32,
                                    0.0_f32,
                                    group_w,
                                    bars_h,
                                );
                                changed |= draw_primary_bar_group(
                                    ui,
                                    "Gamma",
                                    &mut grade.gamma,
                                    -1.0_f32,
                                    1.0_f32,
                                    0.0_f32,
                                    group_w,
                                    bars_h,
                                );
                                changed |= draw_primary_bar_group(
                                    ui,
                                    "Gain",
                                    &mut grade.gain,
                                    0.0_f32,
                                    2.0_f32,
                                    1.0_f32,
                                    group_w,
                                    bars_h,
                                );
                                changed |= draw_primary_bar_group(
                                    ui,
                                    "Offset",
                                    &mut grade.offset,
                                    -1.0_f32,
                                    1.0_f32,
                                    0.0_f32,
                                    group_w,
                                    bars_h,
                                );
                            });
                        } else {
                            let wheel_w = ((left_w - 36.0_f32) / 3.0_f32).max(70.0_f32);
                            let wheel_h = (bot_h - 88.0_f32).max(72.0_f32);
                            ui.horizontal(|ui| {
                                changed |=
                                    draw_color_wheel(ui, "LIFT", &mut grade.lift, wheel_w, wheel_h);
                                changed |= draw_color_wheel(
                                    ui,
                                    "GAMMA",
                                    &mut grade.gamma,
                                    wheel_w,
                                    wheel_h,
                                );
                                changed |=
                                    draw_color_wheel(ui, "GAIN", &mut grade.gain, wheel_w, wheel_h);
                            });
                        }
                        if changed {
                            engine.update_selected_grade(grade);
                        }
                    });
            },
        );

        draw_v_splitter(ui, bot_h, |dx| {
            state.left_bot_ratio =
                (state.left_bot_ratio + dx / avail.x.max(1.0_f32)).clamp(0.30_f32, 0.72_f32);
        });

        ui.allocate_ui_with_layout(
            Vec2::new(right_w, bot_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                egui::Frame::NONE
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(right_w - 16.0_f32, bot_h - 16.0_f32));
                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(state.scope_tab == 0, "RGB Parade")
                                .on_hover_text("Live RGB Parade scope computed from preview pixels")
                                .clicked()
                            {
                                state.scope_tab = 0;
                            }
                            if ui
                                .selectable_label(state.scope_tab == 1, "Keyframes")
                                .on_hover_text("Color keyframes")
                                .clicked()
                            {
                                state.scope_tab = 1;
                            }
                        });
                        ui.separator();
                        // LUT + working-space controls (real ColorPipeline state)
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("LUT")
                                    .size(9.5_f32)
                                    .color(theme::TEXT_MUTED),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut state.lut_path)
                                    .hint_text("path/to/look.cube")
                                    .desired_width((right_w - 170.0_f32).max(70.0_f32)),
                            );
                            if ui
                                .small_button("Load")
                                .on_hover_text("Load a .cube or .3dl LUT into the preview pipeline")
                                .clicked()
                            {
                                let path = state.lut_path.trim().to_owned();
                                if path.is_empty() {
                                    state.status_msg = "Enter a .cube or .3dl LUT path".to_owned();
                                } else {
                                    match engine.load_lut_file(Path::new(&path)) {
                                        Ok(name) => {
                                            state.status_msg = format!("Loaded LUT: {name}")
                                        }
                                        Err(err) => state.status_msg = format!("LUT error: {err}"),
                                    }
                                }
                            }
                            if ui
                                .small_button("Clear")
                                .on_hover_text("Remove active LUT")
                                .clicked()
                            {
                                engine.clear_lut();
                                state.status_msg = "Cleared LUT".to_owned();
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("Working Space")
                                    .size(9.5_f32)
                                    .color(theme::TEXT_MUTED),
                            );
                            let current = engine.color_pipeline().working_space;
                            egui::ComboBox::from_id_salt("color_working_space")
                                .selected_text(match current {
                                    WorkingSpace::LinearRec709 => "Linear Rec.709",
                                    WorkingSpace::AcesCg => "ACEScg",
                                })
                                .show_ui(ui, |ui| {
                                    for space in [WorkingSpace::LinearRec709, WorkingSpace::AcesCg]
                                    {
                                        let label = match space {
                                            WorkingSpace::LinearRec709 => "Linear Rec.709",
                                            WorkingSpace::AcesCg => "ACEScg",
                                        };
                                        if ui.selectable_label(current == space, label).clicked() {
                                            engine.set_working_space(space);
                                        }
                                    }
                                });
                            if let Some(name) = engine.lut_name() {
                                ui.label(
                                    egui::RichText::new(format!("Active LUT: {name}"))
                                        .size(9.5_f32)
                                        .color(theme::ACCENT_AMBER),
                                );
                            }
                        });
                        if !state.status_msg.is_empty() {
                            ui.label(
                                egui::RichText::new(&state.status_msg)
                                    .size(9.5_f32)
                                    .color(theme::ACCENT_AMBER),
                            );
                        }
                        ui.separator();
                        if state.scope_tab == 0 {
                            let scope = ScopeData::from_image(&frame_img, 64);
                            ui.label(
                                egui::RichText::new(format!(
                                    "RGB min {:?} · max {:?} · avg {:?}",
                                    scope.min_rgb, scope.max_rgb, scope.average_rgb
                                ))
                                .monospace()
                                .size(8.5_f32)
                                .color(theme::TEXT_MUTED),
                            );
                            draw_scope_bars(
                                ui,
                                &scope,
                                Vec2::new(
                                    (right_w - 20.0_f32).max(120.0_f32),
                                    (bot_h - 118.0_f32).max(60.0_f32),
                                ),
                            );
                        } else {
                            ui.label(
                                egui::RichText::new(&snap.timecode)
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(theme::ACCENT_RED),
                            );
                        }
                    });
            },
        );
    });
}

/// Renders a studio-style Primaries Color Bars group (`Y`/`R`/`G`/`B` recessed tracks,
/// colored underline numeric boxes, center zero-tick, and ribbed horizontal jog wheel).
#[allow(clippy::too_many_arguments)]
fn draw_primary_bar_group(
    ui: &mut egui::Ui,
    title: &str,
    value: &mut f32,
    min_v: f32,
    max_v: f32,
    default_v: f32,
    width: f32,
    bars_height: f32,
) -> bool {
    let mut changed = false;
    let total_h = bars_height + 46.0_f32;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, total_h), Sense::hover());
    let p = ui.painter_at(rect);

    // Group label + subtle top bevel divider
    p.text(
        Pos2::new(rect.center().x, rect.top() + 8.0_f32),
        Align2::CENTER_CENTER,
        title,
        FontId::proportional(11.0_f32),
        theme::TEXT_PRIMARY,
    );

    let reset_rect = eframe::egui::Rect::from_center_size(
        Pos2::new(rect.right() - 10.0_f32, rect.top() + 8.0_f32),
        Vec2::splat(14.0_f32),
    );
    let reset_resp = ui.interact(reset_rect, ui.id().with((title, "reset")), Sense::click());
    p.text(
        reset_rect.center(),
        Align2::CENTER_CENTER,
        "↺",
        FontId::proportional(10.5_f32),
        if reset_resp.hovered() {
            Color32::WHITE
        } else {
            theme::TEXT_MUTED
        },
    );
    if reset_resp.clicked() {
        *value = default_v;
        changed = true;
    }

    let channels = [
        (
            Color32::from_rgb(228, 230, 235),
            Color32::from_rgb(130, 132, 140),
        ), // Y (luma)
        (
            Color32::from_rgb(214, 62, 62),
            Color32::from_rgb(110, 32, 32),
        ), // R
        (
            Color32::from_rgb(66, 196, 98),
            Color32::from_rgb(32, 96, 48),
        ), // G
        (
            Color32::from_rgb(68, 126, 232),
            Color32::from_rgb(34, 64, 120),
        ), // B
    ];

    let track_top = rect.top() + 20.0_f32;
    let track_h = (bars_height - 24.0_f32).max(48.0_f32);
    let col_w = (width - 10.0_f32) / 4.0_f32;
    let span = (max_v - min_v).max(1e-4);
    let norm = ((*value - min_v) / span).clamp(0.0_f32, 1.0_f32);
    let mid_y = track_top + track_h * 0.5_f32;

    for (ci, (bright, dark)) in channels.iter().enumerate() {
        let cx = rect.left() + 5.0_f32 + col_w * (ci as f32 + 0.5_f32);
        let slot = eframe::egui::Rect::from_min_max(
            Pos2::new(cx - 5.0_f32, track_top),
            Pos2::new(cx + 5.0_f32, track_top + track_h),
        );
        // Recessed vertical well + inner border depth
        p.rect_filled(slot, CornerRadius::same(2), Color32::from_rgb(14, 14, 17));
        p.rect_stroke(
            slot,
            CornerRadius::same(2),
            Stroke::new(1.0_f32, Color32::from_rgb(52, 54, 60)),
            StrokeKind::Inside,
        );

        // Center zero-reference line
        p.line_segment(
            [
                Pos2::new(slot.left() - 2.0_f32, mid_y),
                Pos2::new(slot.right() + 2.0_f32, mid_y),
            ],
            Stroke::new(1.0_f32, Color32::from_rgb(76, 78, 86)),
        );

        // Active colored bar fill from center to value
        let val_y = track_top + track_h * (1.0_f32 - norm);
        let fill_top = val_y.min(mid_y);
        let fill_bot = val_y.max(mid_y);
        if fill_bot - fill_top > 1.0_f32 {
            let fill = eframe::egui::Rect::from_min_max(
                Pos2::new(slot.left() + 2.0_f32, fill_top),
                Pos2::new(slot.right() - 2.0_f32, fill_bot),
            );
            p.rect_filled(fill, CornerRadius::same(1), *dark);
        }

        // Tactile thumb cap with bright bevel
        let thumb = eframe::egui::Rect::from_center_size(
            Pos2::new(cx, val_y),
            Vec2::new(12.0_f32, 5.0_f32),
        );
        p.rect_filled(thumb, CornerRadius::same(1), *bright);

        // Recessed numeric readout box + colored underline
        let box_rect = eframe::egui::Rect::from_min_size(
            Pos2::new(
                cx - (col_w * 0.44_f32).max(16.0_f32),
                track_top + track_h + 6.0_f32,
            ),
            Vec2::new((col_w * 0.88_f32).max(32.0_f32), 16.0_f32),
        );
        p.rect_filled(
            box_rect,
            CornerRadius::same(2),
            Color32::from_rgb(16, 16, 19),
        );
        p.line_segment(
            [
                Pos2::new(box_rect.left() + 1.0_f32, box_rect.bottom()),
                Pos2::new(box_rect.right() - 1.0_f32, box_rect.bottom()),
            ],
            Stroke::new(2.0_f32, *bright),
        );
        p.text(
            box_rect.center(),
            Align2::CENTER_CENTER,
            format!("{:.2}", *value),
            FontId::monospace(8.5_f32),
            theme::TEXT_PRIMARY,
        );

        let resp = ui.interact(
            slot.expand(3.0_f32),
            ui.id().with((title, "ch", ci)),
            Sense::drag(),
        );
        if resp.dragged() {
            let delta_v = -(resp.drag_delta().y / track_h.max(1.0_f32)) * span;
            *value = (*value + delta_v).clamp(min_v, max_v);
            changed = true;
        }
    }

    // Ribbed horizontal jog wheel beneath the readout row
    let jog_rect = eframe::egui::Rect::from_min_size(
        Pos2::new(rect.left() + 8.0_f32, track_top + track_h + 27.0_f32),
        Vec2::new((width - 16.0_f32).max(36.0_f32), 11.0_f32),
    );
    p.rect_filled(
        jog_rect,
        CornerRadius::same(5),
        Color32::from_rgb(16, 16, 20),
    );
    p.rect_stroke(
        jog_rect,
        CornerRadius::same(5),
        Stroke::new(1.0_f32, Color32::from_rgb(56, 58, 66)),
        StrokeKind::Inside,
    );
    let ribs = ((jog_rect.width() / 4.5_f32) as usize).max(4);
    for r in 1..ribs {
        let rx = jog_rect.left() + (r as f32 / ribs as f32) * jog_rect.width();
        p.line_segment(
            [
                Pos2::new(rx, jog_rect.top() + 2.0_f32),
                Pos2::new(rx, jog_rect.bottom() - 2.0_f32),
            ],
            Stroke::new(1.0_f32, Color32::from_rgb(66, 68, 76)),
        );
    }
    let jog_resp = ui.interact(jog_rect, ui.id().with((title, "jog")), Sense::drag());
    if jog_resp.hovered() || jog_resp.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
    }
    if jog_resp.dragged() {
        *value = (*value + jog_resp.drag_delta().x * 0.004_f32 * span).clamp(min_v, max_v);
        changed = true;
    }

    changed
}

fn draw_color_wheel(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    width: f32,
    height: f32,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(2), theme::BG_VIEWER);
    painter.rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(1.0_f32, theme::BORDER),
        StrokeKind::Inside,
    );

    let radius = (width.min(height - 28.0_f32) * 0.42_f32).max(16.0_f32);
    let center = Pos2::new(rect.center().x, rect.top() + (height - 18.0_f32) * 0.5_f32);
    let segs = 36_usize;
    for i in 0..segs {
        let a0 = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let a1 = ((i + 1) as f32 / segs as f32) * std::f32::consts::TAU;
        let p0 = Pos2::new(center.x + a0.cos() * radius, center.y + a0.sin() * radius);
        let p1 = Pos2::new(center.x + a1.cos() * radius, center.y + a1.sin() * radius);
        let c = Color32::from(egui::ecolor::Hsva::new(
            i as f32 / segs as f32,
            0.72_f32,
            0.85_f32,
            0.85_f32,
        ));
        painter.line_segment([p0, p1], Stroke::new(2.2_f32, c));
    }
    let norm = if label == "GAIN" {
        (*value - 1.0_f32).clamp(-1.0_f32, 1.0_f32)
    } else {
        value.clamp(-1.0_f32, 1.0_f32)
    };
    let puck = Pos2::new(center.x + norm * radius * 0.7_f32, center.y);
    painter.circle_filled(puck, 4.0_f32, Color32::WHITE);
    painter.text(
        Pos2::new(rect.center().x, rect.bottom() - 9.0_f32),
        Align2::CENTER_CENTER,
        format!("{label} {value:.2}"),
        FontId::monospace(9.5_f32),
        theme::TEXT_SECONDARY,
    );

    if resp.dragged() {
        let delta = resp.drag_delta().x / (radius * 1.4_f32);
        *value = if label == "GAIN" {
            (*value + delta).clamp(0.0_f32, 2.0_f32)
        } else {
            (*value + delta).clamp(-1.0_f32, 1.0_f32)
        };
        return true;
    }
    false
}

/// Draws the RGB parade (plus luma overlay) from real per-column pixel maxima in a [`ScopeData`].
fn draw_scope_bars(ui: &mut egui::Ui, scope: &ScopeData, size: Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::same(2), theme::BG_VIEWER);
    p.rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(1.0_f32, theme::BORDER),
        StrokeKind::Inside,
    );

    for frac in [0.25_f32, 0.5_f32, 0.75_f32] {
        let y = rect.top() + rect.height() * frac;
        p.line_segment(
            [
                Pos2::new(rect.left() + 4.0_f32, y),
                Pos2::new(rect.right() - 4.0_f32, y),
            ],
            Stroke::new(0.6_f32, theme::BORDER),
        );
    }

    let cols = scope
        .columns
        .min(scope.red.len())
        .min(scope.green.len())
        .min(scope.blue.len());
    if cols == 0 {
        return;
    }
    let inner = rect.shrink2(Vec2::new(6.0_f32, 8.0_f32));
    let step = inner.width() / cols as f32;
    let channels = [
        (
            &scope.red,
            Color32::from_rgba_unmultiplied(235, 84, 84, 170),
        ),
        (
            &scope.green,
            Color32::from_rgba_unmultiplied(84, 214, 132, 170),
        ),
        (
            &scope.blue,
            Color32::from_rgba_unmultiplied(120, 150, 240, 170),
        ),
    ];
    for (values, color) in channels {
        for (i, value) in values.iter().take(cols).enumerate() {
            let h = value.clamp(0.0_f32, 1.0_f32) * inner.height();
            let x = inner.left() + i as f32 * step + step * 0.5_f32;
            p.line_segment(
                [
                    Pos2::new(x, inner.bottom()),
                    Pos2::new(x, inner.bottom() - h),
                ],
                Stroke::new(1.4_f32, color),
            );
        }
    }
    for (i, value) in scope.luma_waveform.iter().take(cols).enumerate() {
        let h = value.clamp(0.0_f32, 1.0_f32) * inner.height();
        let x = inner.left() + i as f32 * step + step * 0.5_f32;
        let y = inner.bottom() - h;
        p.line_segment(
            [
                Pos2::new(x - step * 0.35_f32, y),
                Pos2::new(x + step * 0.35_f32, y),
            ],
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(240, 240, 245, 200)),
        );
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

fn is_grade_modified(grade: &ColorGrade) -> bool {
    let def = ColorGrade::default();
    (grade.lift - def.lift).abs() > 1e-4_f32
        || (grade.gamma - def.gamma).abs() > 1e-4_f32
        || (grade.gain - def.gain).abs() > 1e-4_f32
        || (grade.offset - def.offset).abs() > 1e-4_f32
        || (grade.contrast - def.contrast).abs() > 1e-4_f32
        || (grade.saturation - def.saturation).abs() > 1e-4_f32
}

fn parse_clip_color(hex: &str) -> Color32 {
    let cleaned = hex.trim().trim_start_matches('#');
    if cleaned.is_ascii() && cleaned.len() == 6 {
        if let (Some(rs), Some(gs), Some(bs)) =
            (cleaned.get(0..2), cleaned.get(2..4), cleaned.get(4..6))
        {
            if let (Ok(r), Ok(g), Ok(b)) = (
                u8::from_str_radix(rs, 16),
                u8::from_str_radix(gs, 16),
                u8::from_str_radix(bs, 16),
            ) {
                return Color32::from_rgb(r, g, b);
            }
        }
    }
    Color32::from_rgb(76, 86, 106)
}

fn grade_swatch_color(base: Color32, grade: &ColorGrade, tone: f32) -> Color32 {
    let r0 = f32::from(base.r()) / 255.0_f32;
    let g0 = f32::from(base.g()) / 255.0_f32;
    let b0 = f32::from(base.b()) / 255.0_f32;
    let scale =
        (tone * grade.gain + grade.offset + grade.lift * (1.0_f32 - tone) * 0.6_f32).max(0.05_f32);
    let gamma_exp = (1.0_f32 - grade.gamma * 0.45_f32).clamp(0.4_f32, 2.2_f32);
    let apply_ch = |c: f32| -> f32 {
        let v = (c * scale).clamp(0.0_f32, 1.0_f32).powf(gamma_exp);
        ((v - 0.5_f32) * grade.contrast + 0.5_f32).clamp(0.0_f32, 1.0_f32)
    };
    let mut r = apply_ch(r0);
    let mut g = apply_ch(g0);
    let mut b = apply_ch(b0);
    let luma = 0.2126_f32 * r + 0.7152_f32 * g + 0.0722_f32 * b;
    r = (luma + (r - luma) * grade.saturation).clamp(0.0_f32, 1.0_f32);
    g = (luma + (g - luma) * grade.saturation).clamp(0.0_f32, 1.0_f32);
    b = (luma + (b - luma) * grade.saturation).clamp(0.0_f32, 1.0_f32);
    Color32::from_rgb(
        (r * 255.0_f32).round() as u8,
        (g * 255.0_f32).round() as u8,
        (b * 255.0_f32).round() as u8,
    )
}

fn draw_lightbox_grid(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    size: Vec2,
) {
    let clips: Vec<_> = snap
        .project
        .timeline
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter().map(move |c| (t.name.as_str(), c)))
        .collect();

    ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
        egui::Frame::NONE
            .fill(theme::BG_PANEL)
            .stroke(Stroke::new(1.0_f32, theme::BORDER))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(
                    (size.x - 16.0_f32).max(120.0_f32),
                    (size.y - 16.0_f32).max(100.0_f32),
                ));
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Lightbox").strong().size(11.0_f32));
                    ui.label(
                        egui::RichText::new(format!("{} clips", clips.len()))
                            .monospace()
                            .size(9.5_f32)
                            .color(theme::TEXT_MUTED),
                    );
                    ui.label(
                        egui::RichText::new("Click a thumbnail to select its clip")
                            .size(9.5_f32)
                            .color(theme::TEXT_SECONDARY),
                    );
                });
                ui.separator();

                if clips.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            egui::RichText::new("No clips on the timeline yet.")
                                .size(11.0_f32)
                                .color(theme::TEXT_MUTED),
                        );
                    });
                    return;
                }

                let inner_w = (size.x - 28.0_f32).max(160.0_f32);
                let card_w = 176.0_f32;
                let card_h = 104.0_f32;
                let gap = 8.0_f32;
                let cols = ((inner_w + gap) / (card_w + gap)).floor().max(1.0_f32) as usize;
                let actual_card_w =
                    ((inner_w - gap * (cols.saturating_sub(1) as f32)) / cols as f32).max(120.0_f32);

                let mut selected_now: Option<u64> = None;
                egui::ScrollArea::vertical()
                    .id_salt("color_lightbox_scroll")
                    .show(ui, |ui| {
                        for row in clips.chunks(cols) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for (track_name, clip) in row {
                                    let is_selected = snap.selected_clip_id == Some(clip.id);
                                    let modified = is_grade_modified(&clip.grade);
                                    let base_color = parse_clip_color(&clip.color_hex);

                                    let (card_rect, resp) = ui.allocate_exact_size(
                                        Vec2::new(actual_card_w, card_h),
                                        Sense::click(),
                                    );
                                    let p = ui.painter_at(card_rect);
                                    p.rect_filled(card_rect, CornerRadius::same(3), theme::BG_VIEWER);
                                    let border_color = if is_selected {
                                        theme::ACCENT_AMBER
                                    } else if resp.hovered() {
                                        theme::BORDER_STRONG
                                    } else {
                                        theme::BORDER
                                    };
                                    p.rect_stroke(
                                        card_rect,
                                        CornerRadius::same(3),
                                        Stroke::new(
                                            if is_selected { 1.6_f32 } else { 1.0_f32 },
                                            border_color,
                                        ),
                                        StrokeKind::Inside,
                                    );

                                    // 3-band grade swatch thumbnail (shadows / midtones / highlights)
                                    let thumb_rect = eframe::egui::Rect::from_min_max(
                                        Pos2::new(card_rect.left() + 4.0_f32, card_rect.top() + 4.0_f32),
                                        Pos2::new(
                                            card_rect.right() - 4.0_f32,
                                            card_rect.bottom() - 36.0_f32,
                                        ),
                                    );
                                    let band_w = thumb_rect.width() / 3.0_f32;
                                    for (bi, tone) in [0.35_f32, 0.72_f32, 1.05_f32].iter().enumerate()
                                    {
                                        let br = eframe::egui::Rect::from_min_max(
                                            Pos2::new(
                                                thumb_rect.left() + band_w * bi as f32,
                                                thumb_rect.top(),
                                            ),
                                            Pos2::new(
                                                thumb_rect.left() + band_w * (bi + 1) as f32,
                                                thumb_rect.bottom(),
                                            ),
                                        );
                                        p.rect_filled(
                                            br,
                                            CornerRadius::ZERO,
                                            grade_swatch_color(base_color, &clip.grade, *tone),
                                        );
                                    }
                                    p.rect_stroke(
                                        thumb_rect,
                                        CornerRadius::same(1),
                                        Stroke::new(0.8_f32, Color32::from_black_alpha(120)),
                                        StrokeKind::Inside,
                                    );

                                    // Clip id badge
                                    p.text(
                                        Pos2::new(thumb_rect.left() + 4.0_f32, thumb_rect.top() + 3.0_f32),
                                        Align2::LEFT_TOP,
                                        format!("#{}", clip.id),
                                        FontId::monospace(8.5_f32),
                                        Color32::WHITE,
                                    );
                                    if modified {
                                        p.circle_filled(
                                            Pos2::new(
                                                thumb_rect.right() - 7.0_f32,
                                                thumb_rect.top() + 7.0_f32,
                                            ),
                                            3.5_f32,
                                            theme::ACCENT_AMBER,
                                        );
                                    }

                                    // Clip metadata footer
                                    let label_name: String = clip.name.chars().take(20).collect();
                                    p.text(
                                        Pos2::new(
                                            card_rect.left() + 6.0_f32,
                                            thumb_rect.bottom() + 4.0_f32,
                                        ),
                                        Align2::LEFT_TOP,
                                        label_name,
                                        FontId::proportional(10.0_f32),
                                        if is_selected {
                                            Color32::WHITE
                                        } else {
                                            theme::TEXT_PRIMARY
                                        },
                                    );
                                    p.text(
                                        Pos2::new(
                                            card_rect.left() + 6.0_f32,
                                            card_rect.bottom() - 14.0_f32,
                                        ),
                                        Align2::LEFT_TOP,
                                        format!(
                                            "{track_name} · {}f · C{:.2} S{:.2}",
                                            clip.duration_frames,
                                            clip.grade.contrast,
                                            clip.grade.saturation
                                        ),
                                        FontId::monospace(8.0_f32),
                                        theme::TEXT_MUTED,
                                    );

                                    if resp.clicked() {
                                        selected_now = Some(clip.id);
                                    }
                                    resp.on_hover_text(format!(
                                        "{} ({track_name})\nLift {:.2}  Gamma {:.2}  Gain {:.2}  Offset {:.2}",
                                        clip.name,
                                        clip.grade.lift,
                                        clip.grade.gamma,
                                        clip.grade.gain,
                                        clip.grade.offset
                                    ));
                                }
                            });
                            ui.add_space(gap);
                        }
                    });

                if let Some(cid) = selected_now {
                    engine.select_clip(Some(cid));
                }
            });
    });
}

fn draw_mini_timeline_strip(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    size: Vec2,
) {
    let tracks = &snap.project.timeline.tracks;
    let total_clips: usize = tracks.iter().map(|t| t.clips.len()).sum();
    let max_end = tracks
        .iter()
        .flat_map(|t| t.clips.iter())
        .map(|c| c.start_frame.saturating_add(c.duration_frames.max(1)))
        .max()
        .unwrap_or(1)
        .max(snap.project.timeline.playhead_frame)
        .max(1);

    ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
        egui::Frame::NONE
            .fill(theme::BG_PANEL)
            .stroke(Stroke::new(1.0_f32, theme::BORDER))
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(
                    (size.x - 12.0_f32).max(120.0_f32),
                    (size.y - 12.0_f32).max(36.0_f32),
                ));
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Timeline Strip")
                            .strong()
                            .size(10.0_f32),
                    );
                    let tc_display = if snap.timeline_timecode.is_empty() {
                        &snap.timecode
                    } else {
                        &snap.timeline_timecode
                    };
                    ui.label(
                        egui::RichText::new(tc_display)
                            .monospace()
                            .size(9.0_f32)
                            .color(theme::ACCENT_RED),
                    );
                    ui.label(
                        egui::RichText::new(format!("{total_clips} clips · {max_end}f"))
                            .monospace()
                            .size(9.0_f32)
                            .color(theme::TEXT_MUTED),
                    );
                });

                let strip_w = (size.x - 16.0_f32).max(100.0_f32);
                let strip_h = (size.y - 34.0_f32).max(20.0_f32);
                let (rect, _) = ui.allocate_exact_size(Vec2::new(strip_w, strip_h), Sense::hover());
                let p = ui.painter_at(rect);
                p.rect_filled(rect, CornerRadius::same(2), theme::BG_VIEWER);
                p.rect_stroke(
                    rect,
                    CornerRadius::same(2),
                    Stroke::new(1.0_f32, theme::BORDER),
                    StrokeKind::Inside,
                );

                let track_count = tracks.len().max(1);
                let lane_h = (rect.height() - 4.0_f32) / track_count as f32;
                let mut selected_now: Option<u64> = None;

                for (ti, track) in tracks.iter().enumerate() {
                    let ly = rect.top() + 2.0_f32 + lane_h * ti as f32;
                    for clip in &track.clips {
                        let start_frac = (clip.start_frame.max(0) as f32 / max_end as f32)
                            .clamp(0.0_f32, 1.0_f32);
                        let end_frac =
                            (clip.start_frame.saturating_add(clip.duration_frames.max(1)) as f32
                                / max_end as f32)
                                .clamp(start_frac, 1.0_f32);
                        let x0 = rect.left() + 2.0_f32 + start_frac * (rect.width() - 4.0_f32);
                        let x1 = (rect.left() + 2.0_f32 + end_frac * (rect.width() - 4.0_f32))
                            .max(x0 + 6.0_f32)
                            .min(rect.right() - 2.0_f32);
                        let c_rect = eframe::egui::Rect::from_min_max(
                            Pos2::new(x0, ly + 1.0_f32),
                            Pos2::new(x1, (ly + lane_h - 1.5_f32).max(ly + 6.0_f32)),
                        );
                        let is_selected = snap.selected_clip_id == Some(clip.id);
                        let modified = is_grade_modified(&clip.grade);
                        let fill = grade_swatch_color(
                            parse_clip_color(&clip.color_hex),
                            &clip.grade,
                            0.85_f32,
                        );
                        p.rect_filled(c_rect, CornerRadius::same(2), fill);
                        p.rect_stroke(
                            c_rect,
                            CornerRadius::same(2),
                            Stroke::new(
                                if is_selected { 1.5_f32 } else { 0.8_f32 },
                                if is_selected {
                                    theme::ACCENT_AMBER
                                } else {
                                    Color32::from_black_alpha(140)
                                },
                            ),
                            StrokeKind::Inside,
                        );
                        if c_rect.width() >= 36.0_f32 {
                            let label: String = clip.name.chars().take(16).collect();
                            p.text(
                                Pos2::new(c_rect.left() + 4.0_f32, c_rect.center().y),
                                Align2::LEFT_CENTER,
                                label,
                                FontId::proportional(8.5_f32),
                                Color32::WHITE,
                            );
                        }
                        if modified {
                            p.circle_filled(
                                Pos2::new(c_rect.right() - 4.5_f32, c_rect.top() + 4.5_f32),
                                2.2_f32,
                                theme::ACCENT_AMBER,
                            );
                        }
                        let resp = ui.interact(
                            c_rect,
                            ui.id().with(("color_mini_clip", clip.id)),
                            Sense::click(),
                        );
                        if resp.clicked() {
                            selected_now = Some(clip.id);
                        }
                        resp.on_hover_text(format!(
                            "{} ({} · {}f)",
                            clip.name, track.name, clip.duration_frames
                        ));
                    }
                }

                // Playhead indicator
                let ph_frac = (snap.project.timeline.playhead_frame.max(0) as f32 / max_end as f32)
                    .clamp(0.0_f32, 1.0_f32);
                let ph_x = rect.left() + 2.0_f32 + ph_frac * (rect.width() - 4.0_f32);
                p.line_segment(
                    [Pos2::new(ph_x, rect.top()), Pos2::new(ph_x, rect.bottom())],
                    Stroke::new(1.5_f32, theme::ACCENT_RED),
                );

                if let Some(cid) = selected_now {
                    engine.select_clip(Some(cid));
                }
            });
    });
}
