use crate::nodes::{self, NodeGraph, NodeKind};
use crate::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Sense, Stroke, StrokeKind,
    Vec2,
};
use nle_core::{ColorGrade, EditorEngine, EditorSnapshot};

#[derive(Debug)]
pub struct ColorPageState {
    pub show_bars: bool,
    pub show_effects: bool,
    pub scope_tab: usize, // 0=RGB Parade, 1=Keyframes
    pub top_ratio: f32,
    pub node_ratio: f32,
    pub fx_ratio: f32,
    pub left_bot_ratio: f32,
}

impl Default for ColorPageState {
    fn default() -> Self {
        Self::new()
    }
}

impl ColorPageState {
    pub const fn new() -> Self {
        Self {
            show_bars: true,
            show_effects: true,
            scope_tab: 0,
            top_ratio: 0.50_f32,
            node_ratio: 0.24_f32,
            fx_ratio: 0.22_f32,
            left_bot_ratio: 0.52_f32,
        }
    }
}

pub fn draw_color_toolbar(ui: &mut egui::Ui, state: &mut ColorPageState, snap: &EditorSnapshot) {
    ui.horizontal_centered(|ui| {
        for (lbl, tip) in [
            ("Gallery", "Reference stills and saved grades"),
            ("LUTs", "Browse 1D/3D lookup tables"),
            ("Media Pool", "Toggle Media Pool bin"),
            ("Clips", "Toggle timeline clip thumbnails strip"),
        ] {
            let _ = ui
                .selectable_label(
                    lbl == "Clips",
                    egui::RichText::new(lbl).size(11.0_f32).color(theme::TEXT_SECONDARY),
                )
                .on_hover_text(tip);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let _ = ui
                .selectable_label(false, "Lightbox")
                .on_hover_text("Overview grid of all clip grades");
            if ui
                .selectable_label(state.show_effects, "Effects")
                .on_hover_text("Toggle Color Effects library")
                .clicked()
            {
                state.show_effects = !state.show_effects;
            }
            let _ = ui
                .selectable_label(true, "Nodes")
                .on_hover_text("Node graph editor");
            let _ = ui
                .selectable_label(false, "Timeline")
                .on_hover_text("Mini timeline strip");
            ui.separator();
            ui.label(egui::RichText::new(&snap.project.name).size(11.0_f32).color(theme::TEXT_SECONDARY));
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
    let top_h = (avail.y * state.top_ratio).clamp(150.0_f32, (avail.y - 170.0_f32).max(160.0_f32));
    let bot_h = (avail.y - top_h - 10.0_f32).max(140.0_f32);

    let fx_w = if state.show_effects {
        (avail.x * state.fx_ratio).clamp(150.0_f32, (avail.x * 0.34_f32).max(170.0_f32))
    } else {
        0.0_f32
    };
    let node_w = (avail.x * state.node_ratio).clamp(160.0_f32, (avail.x * 0.38_f32).max(180.0_f32));
    let sp_top = 6.0_f32 + if state.show_effects { 6.0_f32 } else { 0.0_f32 };
    let viewer_w = (avail.x - fx_w - node_w - sp_top).max(200.0_f32);

    // ── UPPER ROW: Viewer | Node Grid | Effects Library ──────────────────────
    ui.horizontal(|ui| {
        let (v_rect, _) = ui.allocate_exact_size(Vec2::new(viewer_w, top_h), Sense::hover());
        let vp = ui.painter_at(v_rect);
        vp.rect_filled(v_rect, CornerRadius::ZERO, theme::BG_VIEWER);
        vp.rect_stroke(v_rect, CornerRadius::ZERO, Stroke::new(1.0_f32, theme::BORDER), StrokeKind::Inside);
        vp.text(Pos2::new(v_rect.left() + 8.0_f32, v_rect.top() + 6.0_f32), Align2::LEFT_TOP, "FIT", FontId::monospace(9.5_f32), theme::TEXT_MUTED);
        vp.text(v_rect.center(), Align2::CENTER_CENTER, &snap.timecode, FontId::monospace(18.0_f32), Color32::WHITE);

        draw_v_splitter(ui, top_h, |dx| {
            state.node_ratio = (state.node_ratio - dx / avail.x.max(1.0_f32)).clamp(0.14_f32, 0.38_f32);
        });

        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Clip").strong().size(10.5_f32).color(theme::TEXT_SECONDARY));
                if ui.small_button("+ Serial").on_hover_text("Append serial corrector node").clicked() {
                    graph.add_node(NodeKind::ColorCorrect);
                }
                if ui.small_button("Bypass").on_hover_text("Toggle bypass on selected node").clicked() {
                    graph.toggle_bypass_selected();
                }
            });
            nodes::draw_node_graph(ui, graph, "color_nodes", Vec2::new(node_w, (top_h - 22.0_f32).max(110.0_f32)));
        });

        if state.show_effects {
            draw_v_splitter(ui, top_h, |dx| {
                state.fx_ratio = (state.fx_ratio - dx / avail.x.max(1.0_f32)).clamp(0.12_f32, 0.34_f32);
            });
            ui.allocate_ui_with_layout(Vec2::new(fx_w, top_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                egui::Frame::NONE
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(fx_w - 12.0_f32, top_h - 12.0_f32));
                        ui.label(egui::RichText::new("Library  |  Settings").strong().size(10.5_f32).color(theme::TEXT_SECONDARY));
                        ui.separator();
                        egui::ScrollArea::vertical().id_salt("color_fx_scroll").show(ui, |ui| {
                            for fx in ["Box Blur", "CineFocus", "Directional Blur", "Gaussian Blur", "Lens Blur", "Mosaic Blur", "Radial Blur", "Zoom Blur", "Vignette", "Film Grain"] {
                                ui.label(egui::RichText::new(fx).size(10.5_f32).color(theme::TEXT_SECONDARY))
                                    .on_hover_text(format!("Apply {fx} effect to selected node"));
                            }
                        });
                    });
            });
        }
    });

    draw_h_splitter(ui, avail.x, |dy| {
        state.top_ratio = (state.top_ratio + dy / avail.y.max(1.0_f32)).clamp(0.28_f32, 0.72_f32);
    });

    // ── LOWER ROW: Primaries (Color Bars / Wheels) | Scopes & Keyframes ──────
    let left_w = (avail.x * state.left_bot_ratio).clamp(260.0_f32, (avail.x * 0.72_f32).max(280.0_f32));
    let right_w = (avail.x - left_w - 6.0_f32).max(180.0_f32);
    let sel_grade = snap
        .selected_clip_id
        .and_then(|id| snap.project.timeline.tracks.iter().flat_map(|t| t.clips.iter()).find(|c| c.id == id))
        .map(|c| c.grade.clone())
        .unwrap_or_default();

    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(Vec2::new(left_w, bot_h), egui::Layout::top_down(egui::Align::Min), |ui| {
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
                        if ui.selectable_label(state.show_bars, "Color Bars").on_hover_text("Vertical RGBY bar sliders").clicked() {
                            state.show_bars = true;
                        }
                        if ui.selectable_label(!state.show_bars, "Wheels").on_hover_text("Interactive Lift/Gamma/Gain wheels").clicked() {
                            state.show_bars = false;
                        }
                        if ui.small_button("Reset").on_hover_text("Reset selected clip grade").clicked() {
                            grade = ColorGrade::default();
                            changed = true;
                        }
                    });
                    ui.separator();
                    ui.horizontal(|ui| {
                        changed |= ui.add(egui::DragValue::new(&mut grade.contrast).speed(0.02_f32).range(0.0_f32..=2.0_f32).prefix("Contrast ")).changed();
                        changed |= ui.add(egui::DragValue::new(&mut grade.saturation).speed(0.02_f32).range(0.0_f32..=2.0_f32).prefix("Sat ")).changed();
                        changed |= ui.add(egui::DragValue::new(&mut grade.offset).speed(0.02_f32).range(-1.0_f32..=1.0_f32).prefix("Offset ")).changed();
                    });
                    ui.add_space(6.0_f32);
                    if state.show_bars {
                        ui.horizontal(|ui| {
                            changed |= ui.add(egui::Slider::new(&mut grade.lift, -1.0_f32..=1.0_f32).vertical().text("Lift")).changed();
                            changed |= ui.add(egui::Slider::new(&mut grade.gamma, -1.0_f32..=1.0_f32).vertical().text("Gamma")).changed();
                            changed |= ui.add(egui::Slider::new(&mut grade.gain, 0.0_f32..=2.0_f32).vertical().text("Gain")).changed();
                        });
                    } else {
                        let wheel_w = ((left_w - 36.0_f32) / 3.0_f32).max(70.0_f32);
                        let wheel_h = (bot_h - 88.0_f32).max(72.0_f32);
                        ui.horizontal(|ui| {
                            changed |= draw_color_wheel(ui, "LIFT", &mut grade.lift, wheel_w, wheel_h);
                            changed |= draw_color_wheel(ui, "GAMMA", &mut grade.gamma, wheel_w, wheel_h);
                            changed |= draw_color_wheel(ui, "GAIN", &mut grade.gain, wheel_w, wheel_h);
                        });
                    }
                    if changed {
                        engine.update_selected_grade(grade);
                    }
                });
        });

        draw_v_splitter(ui, bot_h, |dx| {
            state.left_bot_ratio = (state.left_bot_ratio + dx / avail.x.max(1.0_f32)).clamp(0.30_f32, 0.72_f32);
        });

        ui.allocate_ui_with_layout(Vec2::new(right_w, bot_h), egui::Layout::top_down(egui::Align::Min), |ui| {
            egui::Frame::NONE
                .fill(theme::BG_PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_size(Vec2::new(right_w - 16.0_f32, bot_h - 16.0_f32));
                    ui.horizontal(|ui| {
                        if ui.selectable_label(state.scope_tab == 0, "RGB Parade").on_hover_text("Live RGB Parade scope").clicked() {
                            state.scope_tab = 0;
                        }
                        if ui.selectable_label(state.scope_tab == 1, "Keyframes").on_hover_text("Color keyframes").clicked() {
                            state.scope_tab = 1;
                        }
                    });
                    ui.separator();
                    if state.scope_tab == 0 {
                        draw_rgb_scope(ui, &sel_grade, Vec2::new((right_w - 20.0_f32).max(120.0_f32), (bot_h - 56.0_f32).max(70.0_f32)));
                    } else {
                        ui.label(egui::RichText::new(&snap.timecode).monospace().size(10.5_f32).color(theme::ACCENT_RED));
                    }
                });
        });
    });
}

fn draw_color_wheel(ui: &mut egui::Ui, label: &str, value: &mut f32, width: f32, height: f32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(2), theme::BG_VIEWER);
    painter.rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0_f32, theme::BORDER), StrokeKind::Inside);

    let radius = (width.min(height - 28.0_f32) * 0.42_f32).max(16.0_f32);
    let center = Pos2::new(rect.center().x, rect.top() + (height - 18.0_f32) * 0.5_f32);
    let segs = 36_usize;
    for i in 0..segs {
        let a0 = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let a1 = ((i + 1) as f32 / segs as f32) * std::f32::consts::TAU;
        let p0 = Pos2::new(center.x + a0.cos() * radius, center.y + a0.sin() * radius);
        let p1 = Pos2::new(center.x + a1.cos() * radius, center.y + a1.sin() * radius);
        let c = Color32::from(egui::ecolor::Hsva::new(i as f32 / segs as f32, 0.72_f32, 0.85_f32, 0.85_f32));
        painter.line_segment([p0, p1], Stroke::new(2.2_f32, c));
    }
    let norm = if label == "GAIN" { (*value - 1.0_f32).clamp(-1.0_f32, 1.0_f32) } else { value.clamp(-1.0_f32, 1.0_f32) };
    let puck = Pos2::new(center.x + norm * radius * 0.7_f32, center.y);
    painter.circle_filled(puck, 4.0_f32, Color32::WHITE);
    painter.text(Pos2::new(rect.center().x, rect.bottom() - 9.0_f32), Align2::CENTER_CENTER, format!("{label} {value:.2}"), FontId::monospace(9.5_f32), theme::TEXT_SECONDARY);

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

fn draw_rgb_scope(ui: &mut egui::Ui, grade: &ColorGrade, size: Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::same(2), theme::BG_VIEWER);
    p.rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0_f32, theme::BORDER), StrokeKind::Inside);

    for frac in [0.25_f32, 0.5_f32, 0.75_f32] {
        let y = rect.top() + rect.height() * frac;
        p.line_segment([Pos2::new(rect.left() + 4.0_f32, y), Pos2::new(rect.right() - 4.0_f32, y)], Stroke::new(0.6_f32, theme::BORDER));
    }

    let bars = 18_usize;
    let step = (rect.width() - 12.0_f32) / bars as f32;
    let gain = grade.gain.clamp(0.1_f32, 2.0_f32);
    for i in 0..bars {
        let t = i as f32 / bars as f32;
        let r = ((t * 3.1_f32).sin().abs() * 0.55_f32 + 0.15_f32 + grade.lift * 0.2_f32) * gain;
        let g = ((t * 2.4_f32 + 1.0_f32).sin().abs() * 0.5_f32 + 0.15_f32 + grade.gamma * 0.2_f32) * gain;
        let b = ((t * 3.9_f32 + 2.0_f32).cos().abs() * 0.5_f32 + 0.15_f32 + grade.offset * 0.2_f32) * gain;
        let x = rect.left() + 6.0_f32 + i as f32 * step;
        let bot = rect.bottom() - 6.0_f32;
        p.line_segment([Pos2::new(x, bot), Pos2::new(x, bot - r.clamp(0.05_f32, 0.95_f32) * (rect.height() - 14.0_f32))], Stroke::new(1.2_f32, Color32::from_rgba_unmultiplied(230, 82, 82, 150)));
        p.line_segment([Pos2::new(x + 1.5_f32, bot), Pos2::new(x + 1.5_f32, bot - g.clamp(0.05_f32, 0.95_f32) * (rect.height() - 14.0_f32))], Stroke::new(1.2_f32, Color32::from_rgba_unmultiplied(90, 210, 128, 150)));
        p.line_segment([Pos2::new(x + 3.0_f32, bot), Pos2::new(x + 3.0_f32, bot - b.clamp(0.05_f32, 0.95_f32) * (rect.height() - 14.0_f32))], Stroke::new(1.2_f32, Color32::from_rgba_unmultiplied(180, 180, 195, 150)));
    }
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
