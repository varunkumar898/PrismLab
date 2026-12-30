use crate::icons::{self, TransportIcon};
use crate::nodes::{self, NodeGraph, NodeKind};
use crate::preview::PreviewTexture;
use crate::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, StrokeKind,
    Vec2,
};
use nle_core::{Action, EditorEngine, EditorSnapshot, RgbaImage};

#[derive(Debug)]
struct GraphEvalCache {
    graph_fp: u64,
    revision: u64,
    frame: i64,
    output: RgbaImage,
    status: String,
    ok: bool,
}

#[derive(Debug)]
pub struct FusionPageState {
    pub show_media_pool: bool,
    pub show_effects: bool,
    pub show_clips: bool,
    pub show_nodes: bool,
    pub show_spline: bool,
    pub show_keyframes: bool,
    pub show_metadata: bool,
    pub show_inspector: bool,
    pub inspector_tab: usize, // 0=Tools, 1=Settings, 2=Modifiers
    pub fx_category: usize,   // 0=Tools, 1=Templates, 2=LUTs
    pub fx_search: String,
    pub lut_pre_gain: f32,
    pub lut_post_gain: f32,
    pub lut_pre_divide: bool,
    pub apply_mask_inverted: bool,
    pub multiply_by_mask: bool,
    pub use_object: bool,
    pub use_material: bool,
    pub spline_mode: usize,         // 0=Smooth, 1=Linear, 2=Step
    pub spline_channels: [bool; 4], // Zoom, Angle, Blend, Pre-gain
    pub fx_ratio: f32,
    pub insp_ratio: f32,
    pub viewer_ratio: f32,
    pub preview: PreviewTexture,
    pub preview_input: PreviewTexture,
    eval_cache: Option<GraphEvalCache>,
}

impl Default for FusionPageState {
    fn default() -> Self {
        Self::new()
    }
}

impl FusionPageState {
    pub fn new() -> Self {
        Self {
            show_media_pool: false,
            show_effects: true,
            show_clips: false,
            show_nodes: true,
            show_spline: false,
            show_keyframes: false,
            show_metadata: false,
            show_inspector: true,
            inspector_tab: 0,
            fx_category: 0,
            fx_search: String::new(),
            lut_pre_gain: 1.0_f32,
            lut_post_gain: 1.0_f32,
            lut_pre_divide: false,
            apply_mask_inverted: false,
            multiply_by_mask: false,
            use_object: false,
            use_material: false,
            spline_mode: 0,
            spline_channels: [true, false, true, false],
            fx_ratio: 0.19_f32,
            insp_ratio: 0.22_f32,
            viewer_ratio: 0.48_f32,
            preview: PreviewTexture::default(),
            preview_input: PreviewTexture::default(),
            eval_cache: None,
        }
    }

    fn evaluate_if_needed(
        &mut self,
        graph: &NodeGraph,
        engine: &mut EditorEngine,
        revision: u64,
        frame: i64,
    ) -> RgbaImage {
        let (pw, ph) = engine.preview_dimensions(1920, 1080);
        let base = engine.preview_frame(pw, ph);
        let fp = graph.fingerprint();
        let fresh = self.eval_cache.as_ref().is_some_and(|cache| {
            cache.graph_fp == fp && cache.revision == revision && cache.frame == frame
        });
        if fresh && let Some(cache) = &self.eval_cache {
            return cache.output.clone();
        }
        let (output, status, ok) = match graph.to_exec_graph().evaluate(&base, frame) {
            Ok(image) => {
                let order = graph
                    .to_exec_graph()
                    .topological_order()
                    .map(|o| o.len())
                    .unwrap_or(0);
                (
                    image,
                    format!("ExecGraph OK · {order} nodes · f{frame}"),
                    true,
                )
            }
            Err(err) => (base.clone(), format!("ExecGraph error: {err}"), false),
        };
        self.eval_cache = Some(GraphEvalCache {
            graph_fp: fp,
            revision,
            frame,
            output: output.clone(),
            status,
            ok,
        });
        output
    }
}

fn draw_toolbar_icon(painter: &egui::Painter, kind: &str, c: Pos2, col: Color32) {
    let s = Stroke::new(1.1_f32, col);
    match kind {
        "media" => {
            let r =
                Rect::from_center_size(Pos2::new(c.x, c.y + 0.6_f32), Vec2::new(9.2_f32, 6.2_f32));
            painter.rect_stroke(r, CornerRadius::same(1), s, StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(r.left(), r.top() - 1.8_f32),
                    Pos2::new(r.left() + 4.0_f32, r.top() - 1.8_f32),
                ],
                s,
            );
        }
        "effects" => icons::draw_badge_fx(painter, c, 9.5_f32, col),
        "clips" => {
            let r = Rect::from_center_size(c, Vec2::new(10.0_f32, 6.0_f32));
            painter.rect_stroke(r, CornerRadius::same(1), s, StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(c.x - 1.6_f32, r.top()),
                    Pos2::new(c.x - 1.6_f32, r.bottom()),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + 1.6_f32, r.top()),
                    Pos2::new(c.x + 1.6_f32, r.bottom()),
                ],
                s,
            );
        }
        "nodes" => {
            let p0 = Pos2::new(c.x - 3.6_f32, c.y + 1.5_f32);
            let p1 = Pos2::new(c.x, c.y - 2.4_f32);
            let p2 = Pos2::new(c.x + 3.6_f32, c.y + 1.5_f32);
            painter.line_segment([p0, p1], s);
            painter.line_segment([p1, p2], s);
            for pt in [p0, p1, p2] {
                painter.rect_filled(
                    Rect::from_center_size(pt, Vec2::splat(2.6_f32)),
                    CornerRadius::ZERO,
                    col,
                );
            }
        }
        "spline" => {
            let pts: Vec<Pos2> = (0..=10)
                .map(|i| {
                    let t = i as f32 / 10.0_f32;
                    let y = (t * std::f32::consts::PI).sin() * 4.0_f32;
                    Pos2::new(c.x - 4.5_f32 + t * 9.0_f32, c.y + 2.0_f32 - y)
                })
                .collect();
            painter.add(egui::Shape::line(pts, s));
        }
        "keyframes" => {
            painter.add(egui::Shape::closed_line(
                vec![
                    Pos2::new(c.x, c.y - 4.0_f32),
                    Pos2::new(c.x + 4.0_f32, c.y),
                    Pos2::new(c.x, c.y + 4.0_f32),
                    Pos2::new(c.x - 4.0_f32, c.y),
                ],
                s,
            ));
        }
        "metadata" => {
            let r = Rect::from_center_size(c, Vec2::new(8.8_f32, 7.0_f32));
            painter.rect_stroke(r, CornerRadius::same(1), s, StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(r.left() + 1.8_f32, c.y - 1.2_f32),
                    Pos2::new(r.right() - 1.8_f32, c.y - 1.2_f32),
                ],
                Stroke::new(0.9_f32, col),
            );
            painter.line_segment(
                [
                    Pos2::new(r.left() + 1.8_f32, c.y + 1.3_f32),
                    Pos2::new(r.right() - 3.0_f32, c.y + 1.3_f32),
                ],
                Stroke::new(0.9_f32, col),
            );
        }
        _ => {
            let r = Rect::from_center_size(c, Vec2::new(8.8_f32, 7.8_f32));
            painter.rect_stroke(r, CornerRadius::same(1), s, StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(r.right() - 3.0_f32, r.top()),
                    Pos2::new(r.right() - 3.0_f32, r.bottom()),
                ],
                s,
            );
        }
    }
}

fn toolbar_chip(
    ui: &mut egui::Ui,
    icon_kind: &str,
    label: &str,
    active: bool,
    tip: &str,
) -> egui::Response {
    let font = FontId::proportional(10.5_f32);
    let col = if active {
        Color32::WHITE
    } else {
        theme::TEXT_SECONDARY
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), col);
    let w = 20.0_f32 + galley.size().x + 9.0_f32;
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 21.0_f32), Sense::click());
    let resp = resp.on_hover_text(tip);
    let p = ui.painter_at(r);
    if active || resp.hovered() {
        p.rect_filled(
            r,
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
    } else if resp.hovered() {
        theme::TEXT_PRIMARY
    } else {
        theme::TEXT_SECONDARY
    };
    draw_toolbar_icon(
        &p,
        icon_kind,
        Pos2::new(r.left() + 10.0_f32, r.center().y),
        ic_col,
    );
    p.text(
        Pos2::new(r.left() + 19.0_f32, r.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        ic_col,
    );
    if active {
        p.line_segment(
            [
                Pos2::new(r.left() + 2.0_f32, r.bottom() - 0.5_f32),
                Pos2::new(r.right() - 2.0_f32, r.bottom() - 0.5_f32),
            ],
            Stroke::new(1.8_f32, theme::ACCENT_AMBER),
        );
    }
    resp
}

pub fn draw_fusion_toolbar(ui: &mut egui::Ui, state: &mut FusionPageState, snap: &EditorSnapshot) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0_f32;
        if toolbar_chip(
            ui,
            "media",
            "Media Pool",
            state.show_media_pool,
            "Toggle Media Pool bin",
        )
        .clicked()
        {
            state.show_media_pool = !state.show_media_pool;
        }
        if toolbar_chip(
            ui,
            "effects",
            "Effects",
            state.show_effects,
            "Toggle Effects library",
        )
        .clicked()
        {
            state.show_effects = !state.show_effects;
        }
        if toolbar_chip(
            ui,
            "clips",
            "Clips",
            state.show_clips,
            "Toggle bottom timeline clips filmstrip",
        )
        .clicked()
        {
            state.show_clips = !state.show_clips;
        }
        if toolbar_chip(
            ui,
            "nodes",
            "Nodes",
            state.show_nodes,
            "Toggle compositor node graph",
        )
        .clicked()
        {
            state.show_nodes = !state.show_nodes;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 3.0_f32;
            if toolbar_chip(
                ui,
                "inspector",
                "Inspector",
                state.show_inspector,
                "Toggle node Inspector",
            )
            .clicked()
            {
                state.show_inspector = !state.show_inspector;
            }
            if toolbar_chip(
                ui,
                "metadata",
                "Metadata",
                state.show_metadata,
                "Toggle Metadata card",
            )
            .clicked()
            {
                state.show_metadata = !state.show_metadata;
            }
            if toolbar_chip(
                ui,
                "keyframes",
                "Keyframes",
                state.show_keyframes,
                "Toggle Keyframes timeline",
            )
            .clicked()
            {
                state.show_keyframes = !state.show_keyframes;
            }
            if toolbar_chip(
                ui,
                "spline",
                "Spline",
                state.show_spline,
                "Toggle Spline curve editor",
            )
            .clicked()
            {
                state.show_spline = !state.show_spline;
            }
            ui.separator();
            ui.label(
                egui::RichText::new(&snap.project.name)
                    .size(10.5_f32)
                    .color(theme::TEXT_SECONDARY),
            );
        });
    });
}

pub fn draw_fusion_page(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    graph: &mut NodeGraph,
    state: &mut FusionPageState,
) {
    let avail = ui.available_size();
    let show_left = state.show_media_pool || state.show_effects;
    let fx_w = if show_left {
        (avail.x * state.fx_ratio).clamp(150.0_f32, (avail.x * 0.30_f32).max(170.0_f32))
    } else {
        0.0_f32
    };
    let insp_w = if state.show_inspector {
        (avail.x * state.insp_ratio).clamp(180.0_f32, (avail.x * 0.34_f32).max(200.0_f32))
    } else {
        0.0_f32
    };
    let clips_h = if state.show_clips { 58.0_f32 } else { 0.0_f32 };
    let body_h = (avail.y - clips_h).max(220.0_f32);
    let sp_w = (if show_left { 6.0_f32 } else { 0.0_f32 })
        + (if state.show_inspector {
            6.0_f32
        } else {
            0.0_f32
        });
    let center_w = (avail.x - fx_w - insp_w - sp_w).max(260.0_f32);
    let viewer_h =
        (body_h * state.viewer_ratio).clamp(115.0_f32, (body_h - 165.0_f32).max(130.0_f32));
    let bottom_h = (body_h - viewer_h - 46.0_f32).max(115.0_f32);

    ui.horizontal(|ui| {
        // Left: Media Pool &/or Effects Library
        if show_left {
            ui.allocate_ui_with_layout(
                Vec2::new(fx_w, body_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::Frame::NONE
                        .fill(theme::BG_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(fx_w - 12.0_f32, body_h - 12.0_f32));
                            if state.show_media_pool {
                                ui.label(
                                    egui::RichText::new("Media Pool · Master")
                                        .strong()
                                        .size(10.5_f32)
                                        .color(theme::TEXT_PRIMARY),
                                );
                                ui.horizontal(|ui| {
                                    for b in ["Bins", "Smart Bins", "Collections"] {
                                        ui.label(
                                            egui::RichText::new(b)
                                                .size(9.0_f32)
                                                .color(theme::TEXT_MUTED),
                                        );
                                    }
                                });
                                ui.separator();
                                if snap.project.media_pool.is_empty() {
                                    ui.label(
                                        egui::RichText::new("No clips in Media Pool")
                                            .size(9.5_f32)
                                            .color(theme::TEXT_MUTED),
                                    );
                                } else {
                                    for asset in &snap.project.media_pool {
                                        ui.horizontal(|ui| {
                                            let (dr, _) = ui.allocate_exact_size(
                                                Vec2::new(26.0_f32, 16.0_f32),
                                                Sense::hover(),
                                            );
                                            ui.painter().rect_filled(
                                                dr,
                                                CornerRadius::same(2),
                                                Color32::from_rgb(38, 46, 58),
                                            );
                                            ui.label(
                                                egui::RichText::new(&asset.name)
                                                    .size(9.5_f32)
                                                    .color(theme::TEXT_PRIMARY),
                                            );
                                        });
                                    }
                                }
                                if state.show_effects {
                                    ui.add_space(6.0_f32);
                                    ui.separator();
                                }
                            }
                            if state.show_effects {
                                draw_effects_browser(ui, state, graph, engine, snap);
                            }
                        });
                },
            );
            draw_v_splitter(ui, body_h, |dx| {
                state.fx_ratio =
                    (state.fx_ratio + dx / avail.x.max(1.0_f32)).clamp(0.12_f32, 0.30_f32);
            });
        }

        // Center: Dual Viewers + Transport + Switchable Bottom Panels (Nodes / Spline / Keyframes)
        ui.allocate_ui_with_layout(
            Vec2::new(center_w, body_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                let vw = (center_w - 6.0_f32) * 0.5_f32;
                let frame_idx = snap.project.timeline.playhead_frame;
                let total_f = snap.project.timeline.total_duration_frames().max(44);
                let (pw, ph) = engine.preview_dimensions(1920, 1080);
                let input_img = engine.preview_frame(pw, ph);
                let output_img = state.evaluate_if_needed(graph, engine, snap.revision, frame_idx);
                let graph_fp = graph.fingerprint();
                let (eval_status, eval_ok) = state
                    .eval_cache
                    .as_ref()
                    .map(|c| (c.status.clone(), c.ok))
                    .unwrap_or_else(|| ("ExecGraph idle".to_owned(), true));
                ui.horizontal(|ui| {
                    for (idx, title) in ["100%  Viewer 1  [1]", "100%  Viewer 2  [2]"]
                        .into_iter()
                        .enumerate()
                    {
                        let (r, _) =
                            ui.allocate_exact_size(Vec2::new(vw, viewer_h), Sense::hover());
                        let p = ui.painter_at(r);
                        p.rect_filled(r, CornerRadius::ZERO, theme::BG_VIEWER);
                        p.rect_stroke(
                            r,
                            CornerRadius::ZERO,
                            Stroke::new(1.0_f32, theme::BORDER),
                            StrokeKind::Inside,
                        );
                        if idx == 0 {
                            state.preview.paint_with_source(
                                ui,
                                r,
                                &output_img,
                                (snap.revision, frame_idx, graph_fp, "fusion_viewer1"),
                            );
                        } else {
                            state.preview_input.paint_with_source(
                                ui,
                                r,
                                &input_img,
                                (snap.revision, frame_idx, 0, "fusion_viewer2"),
                            );
                        }
                        p.text(
                            Pos2::new(r.left() + 8.0_f32, r.top() + 6.0_f32),
                            Align2::LEFT_TOP,
                            title,
                            FontId::monospace(9.0_f32),
                            theme::TEXT_MUTED,
                        );
                        if idx == 0 {
                            p.text(
                                Pos2::new(r.left() + 8.0_f32, r.bottom() - 6.0_f32),
                                Align2::LEFT_BOTTOM,
                                &eval_status,
                                FontId::monospace(8.5_f32),
                                if eval_ok {
                                    theme::ACCENT_GREEN
                                } else {
                                    theme::ACCENT_RED
                                },
                            );
                        }
                    }
                });

                draw_h_splitter(ui, center_w, |dy| {
                    state.viewer_ratio =
                        (state.viewer_ratio + dy / body_h.max(1.0_f32)).clamp(0.24_f32, 0.70_f32);
                });

                // Interactive frame ruler with scrubbable playhead (matches f_001–f_147)
                let (ruler_r, ruler_resp) =
                    ui.allocate_exact_size(Vec2::new(center_w, 20.0_f32), Sense::click_and_drag());
                let rp = ui.painter_at(ruler_r);
                rp.rect_filled(ruler_r, CornerRadius::ZERO, theme::BG_HEADER);
                rp.line_segment(
                    [
                        Pos2::new(ruler_r.left(), ruler_r.bottom()),
                        Pos2::new(ruler_r.right(), ruler_r.bottom()),
                    ],
                    Stroke::new(0.8_f32, theme::BORDER_STRONG),
                );
                let step_f = (total_f / 8).max(1);
                let mut tf = 0_i64;
                while tf <= total_f {
                    let tx = ruler_r.left() + (tf as f32 / total_f as f32) * ruler_r.width();
                    rp.line_segment(
                        [
                            Pos2::new(tx, ruler_r.bottom() - 6.0_f32),
                            Pos2::new(tx, ruler_r.bottom()),
                        ],
                        Stroke::new(0.8_f32, theme::TEXT_MUTED),
                    );
                    if tx + 26.0_f32 <= ruler_r.right() {
                        rp.text(
                            Pos2::new(tx + 2.0_f32, ruler_r.top() + 2.0_f32),
                            Align2::LEFT_TOP,
                            format!("{tf:.1}"),
                            FontId::monospace(7.5_f32),
                            theme::TEXT_MUTED,
                        );
                    }
                    tf += step_f;
                }
                let rph_x = ruler_r.left()
                    + (frame_idx as f32 / total_f.max(1) as f32).clamp(0.0_f32, 1.0_f32)
                        * ruler_r.width();
                rp.line_segment(
                    [
                        Pos2::new(rph_x, ruler_r.top()),
                        Pos2::new(rph_x, ruler_r.bottom()),
                    ],
                    Stroke::new(1.6_f32, theme::ACCENT_RED),
                );
                if (ruler_resp.clicked() || ruler_resp.dragged())
                    && let Some(pos) = ruler_resp.interact_pointer_pos()
                {
                    let ratio = ((pos.x - ruler_r.left()) / ruler_r.width().max(1.0_f32))
                        .clamp(0.0_f32, 1.0_f32);
                    engine.set_playhead((ratio * total_f as f32).round() as i64);
                }

                // Transport + Node Flow vector icon toolbar (zero text clutter)
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0_f32;
                    for (ic, tip, kind) in [
                        (TransportIcon::JumpStart, "Composition Start", 0),
                        (
                            if snap.playing {
                                TransportIcon::Pause
                            } else {
                                TransportIcon::Play
                            },
                            "Play / Pause (Space)",
                            1,
                        ),
                        (TransportIcon::JumpEnd, "Composition End", 2),
                    ] {
                        let (br, resp) =
                            ui.allocate_exact_size(Vec2::new(22.0_f32, 19.0_f32), Sense::click());
                        let p = ui.painter_at(br);
                        p.rect_filled(
                            br,
                            CornerRadius::same(2),
                            if resp.hovered() {
                                theme::BG_PANEL_RAISED
                            } else {
                                theme::BG_BAR
                            },
                        );
                        p.rect_stroke(
                            br,
                            CornerRadius::same(2),
                            Stroke::new(0.8_f32, theme::BORDER),
                            StrokeKind::Inside,
                        );
                        icons::draw_transport_icon(
                            &p,
                            ic,
                            br.center(),
                            10.5_f32,
                            if kind == 1 && snap.playing {
                                theme::ACCENT_GREEN
                            } else {
                                theme::TEXT_PRIMARY
                            },
                        );
                        if resp.on_hover_text(tip).clicked() {
                            match kind {
                                0 => engine.apply_action(Action::JumpBoundary { to_end: false }),
                                1 => engine.apply_action(Action::TogglePlayPause),
                                _ => engine.apply_action(Action::JumpBoundary { to_end: true }),
                            }
                        }
                    }
                    ui.label(
                        egui::RichText::new(format!("{frame_idx}.0 / {total_f}.0"))
                            .monospace()
                            .size(9.5_f32)
                            .color(theme::TEXT_SECONDARY),
                    );
                });
                // Full 27-icon horizontal Fusion tool strip (matching f_027.jpg & f_062.jpg)
                egui::ScrollArea::horizontal()
                    .id_salt("fusion_full_tool_strip")
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0_f32;
                            for (kind, tip) in [
                                ("bg", "Background generator"),
                                ("noise", "Fast Noise"),
                                ("text", "Text+ title generator"),
                                ("paint", "Paint stroke node"),
                                ("cc", "Color Corrector"),
                                ("curves", "Color Curves"),
                                ("bright", "Brightness / Contrast"),
                                ("blur_t", "Blur"),
                                ("glow", "Glow"),
                                ("merge", "Merge (FG over BG)"),
                                ("multimerge", "MultiMerge"),
                                ("transform", "Transform 2D"),
                                ("chbool", "Channel Booleans"),
                                ("rect", "Rectangle Mask"),
                                ("ellipse", "Ellipse Mask"),
                                ("polygon", "Polygon Mask"),
                                ("bspline", "BSpline Mask"),
                                ("pemitter", "Particle Emitter"),
                                ("prender", "Particle Render"),
                                ("img3d", "Image Plane 3D"),
                                ("shape3d", "Shape 3D"),
                                ("text3d", "Text 3D"),
                                ("xform3d", "Transform 3D"),
                                ("spot3d", "Spot Light 3D"),
                                ("cam3d", "Camera 3D"),
                                ("merge3d", "Merge 3D"),
                                ("render3d", "Renderer 3D"),
                            ] {
                                if draw_node_tool_icon(ui, kind, tip) {
                                    let mapped = match kind {
                                        "cc" | "curves" | "bright" | "glow" => {
                                            NodeKind::ColorCorrect
                                        }
                                        "blur_t" => NodeKind::Blur,
                                        "merge" | "multimerge" | "chbool" | "merge3d" => {
                                            NodeKind::Merge
                                        }
                                        _ => NodeKind::Transform,
                                    };
                                    graph.add_node(mapped);
                                }
                            }
                            ui.separator();
                            if draw_node_tool_icon(ui, "bypass", "Toggle bypass on selected node") {
                                graph.toggle_bypass_selected();
                            }
                            if draw_node_tool_icon(
                                ui,
                                "delete",
                                "Delete selected node (MediaIn/Out protected)",
                            ) {
                                graph.delete_selected();
                            }
                            ui.separator();
                            ui.label(
                                egui::RichText::new(format!("LUT: {}", active_lut_name(snap)))
                                    .monospace()
                                    .size(9.0_f32)
                                    .color(theme::ACCENT_CYAN),
                            );
                        });
                    });

                // Bottom docked work area: Nodes / Spline / Keyframes side-by-side (matches f_136)
                let panes = usize::from(state.show_nodes)
                    + usize::from(state.show_spline)
                    + usize::from(state.show_keyframes);
                let inner_h = (bottom_h - 22.0_f32).max(80.0_f32);
                if panes == 0 {
                    nodes::draw_node_graph(ui, graph, "fusion_flow", Vec2::new(center_w, inner_h));
                } else {
                    let pane_w =
                        (center_w - (panes.saturating_sub(1) as f32) * 4.0_f32) / panes as f32;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                        if state.show_nodes {
                            nodes::draw_node_graph(
                                ui,
                                graph,
                                "fusion_flow",
                                Vec2::new(pane_w, inner_h),
                            );
                        }
                        if state.show_spline {
                            draw_spline_panel(
                                ui,
                                state,
                                engine,
                                Vec2::new(pane_w, inner_h),
                                frame_idx,
                                total_f,
                            );
                        }
                        if state.show_keyframes {
                            draw_keyframes_timeline(
                                ui,
                                graph,
                                engine,
                                Vec2::new(pane_w, inner_h),
                                frame_idx,
                                total_f,
                            );
                        }
                    });
                }
            },
        );

        // Right: Inspector (Tools | Settings | Modifiers) + Metadata card
        if state.show_inspector {
            draw_v_splitter(ui, body_h, |dx| {
                state.insp_ratio =
                    (state.insp_ratio - dx / avail.x.max(1.0_f32)).clamp(0.16_f32, 0.34_f32);
            });
            ui.allocate_ui_with_layout(
                Vec2::new(insp_w, body_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::Frame::NONE
                        .fill(theme::BG_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(insp_w - 12.0_f32, body_h - 12.0_f32));
                            ui.horizontal(|ui| {
                                for (i, lbl) in
                                    ["Tools", "Settings", "Modifiers"].iter().enumerate()
                                {
                                    if ui
                                        .selectable_label(state.inspector_tab == i, *lbl)
                                        .clicked()
                                    {
                                        state.inspector_tab = i;
                                    }
                                }
                            });
                            ui.separator();
                            egui::ScrollArea::vertical()
                                .id_salt("fusion_insp_scroll")
                                .show(ui, |ui| {
                                    draw_fusion_inspector_body(
                                        ui, state, graph, engine, snap, insp_w,
                                    );
                                    if state.show_metadata {
                                        ui.add_space(6.0_f32);
                                        ui.separator();
                                        ui.label(
                                            egui::RichText::new("Metadata")
                                                .strong()
                                                .size(10.0_f32)
                                                .color(theme::ACCENT_CYAN),
                                        );
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "Project: {}\nNodes: {}\nLUT: {}\nFPS: {}",
                                                snap.project.name,
                                                graph.nodes.len(),
                                                active_lut_name(snap),
                                                snap.project.timeline.fps
                                            ))
                                            .monospace()
                                            .size(9.0_f32)
                                            .color(theme::TEXT_SECONDARY),
                                        );
                                    }
                                });
                        });
                },
            );
        }
    });

    // Optional bottom Clips filmstrip (matches f_136–f_147)
    if state.show_clips {
        egui::Frame::NONE
            .fill(theme::BG_BAR)
            .stroke(Stroke::new(1.0_f32, theme::BORDER))
            .inner_margin(egui::Margin::symmetric(6, 4))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(avail.x - 12.0_f32, clips_h - 8.0_f32));
                egui::ScrollArea::horizontal()
                    .id_salt("fusion_clips_strip")
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let clips: Vec<_> = snap
                                .project
                                .timeline
                                .tracks
                                .iter()
                                .flat_map(|t| t.clips.iter())
                                .collect();
                            if clips.is_empty() {
                                ui.label(
                                    egui::RichText::new("No clips in timeline")
                                        .size(9.5_f32)
                                        .color(theme::TEXT_MUTED),
                                );
                            }
                            for clip in clips {
                                let (cr, _) = ui.allocate_exact_size(
                                    Vec2::new(92.0_f32, 42.0_f32),
                                    Sense::click(),
                                );
                                let cp = ui.painter_at(cr);
                                cp.rect_filled(
                                    cr,
                                    CornerRadius::same(3),
                                    Color32::from_rgb(38, 44, 56),
                                );
                                cp.rect_stroke(
                                    cr,
                                    CornerRadius::same(3),
                                    Stroke::new(1.0_f32, theme::BORDER_STRONG),
                                    StrokeKind::Inside,
                                );
                                let short: String = clip.name.chars().take(13).collect();
                                cp.text(
                                    Pos2::new(cr.left() + 5.0_f32, cr.top() + 5.0_f32),
                                    Align2::LEFT_TOP,
                                    short,
                                    FontId::proportional(9.0_f32),
                                    Color32::WHITE,
                                );
                                cp.text(
                                    Pos2::new(cr.left() + 5.0_f32, cr.bottom() - 5.0_f32),
                                    Align2::LEFT_BOTTOM,
                                    format!("{}f", clip.duration_frames),
                                    FontId::monospace(8.0_f32),
                                    theme::TEXT_MUTED,
                                );
                            }
                        });
                    });
            });
    }
}

fn active_lut_name(snap: &EditorSnapshot) -> &str {
    snap.selected_clip_id
        .and_then(|id| {
            snap.project
                .timeline
                .tracks
                .iter()
                .flat_map(|t| t.clips.iter())
                .find(|c| c.id == id)
                .and_then(|c| c.selected_lut.as_deref())
        })
        .or(snap.project.selected_lut.as_deref())
        .unwrap_or("None")
}

fn draw_effects_browser(
    ui: &mut egui::Ui,
    state: &mut FusionPageState,
    graph: &mut NodeGraph,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
) {
    ui.label(
        egui::RichText::new("Effects")
            .strong()
            .size(10.5_f32)
            .color(theme::TEXT_PRIMARY),
    );
    ui.horizontal(|ui| {
        for (i, grp) in ["Tools", "Templates", "LUTs"].iter().enumerate() {
            if ui
                .selectable_label(
                    state.fx_category == i,
                    egui::RichText::new(*grp).size(9.5_f32),
                )
                .clicked()
            {
                state.fx_category = i;
            }
        }
    });
    ui.add(
        egui::TextEdit::singleline(&mut state.fx_search)
            .hint_text("Search tools, templates, LUTs...")
            .desired_width((ui.available_width() - 4.0_f32).max(80.0_f32)),
    );
    let q = state.fx_search.trim().to_ascii_lowercase();
    ui.separator();
    egui::ScrollArea::vertical()
        .id_salt("fusion_fx_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.5_f32;
            match state.fx_category {
                0 => {
                    let sections: [(&str, Color32, NodeKind, &[&str]); 6] = [
                        (
                            "Core Nodes",
                            theme::ACCENT_CYAN,
                            NodeKind::Transform,
                            &["Transform", "ColorCorrector", "Blur", "Merge"],
                        ),
                        (
                            "3D Light",
                            theme::ACCENT_AMBER,
                            NodeKind::ColorCorrect,
                            &[
                                "Ambient Light",
                                "Directional Light",
                                "Dome Light",
                                "Point Light",
                                "Spot Light",
                            ],
                        ),
                        (
                            "3D Material",
                            Color32::from_rgb(138, 122, 214),
                            NodeKind::Merge,
                            &[
                                "Blinn",
                                "Channel Boolean",
                                "CookTorrance",
                                "Material Merge",
                                "OpenPBR",
                                "Phong",
                                "Reflect",
                                "Ward",
                            ],
                        ),
                        (
                            "3D Texture",
                            theme::ACCENT_GREEN,
                            NodeKind::Blur,
                            &[
                                "BumpMap",
                                "Catcher",
                                "CubeMap",
                                "Falloff",
                                "Fast Noise Texture",
                                "Gradient",
                            ],
                        ),
                        (
                            "Warp & Transform",
                            theme::ACCENT_CYAN,
                            NodeKind::Transform,
                            &[
                                "Corner Positioner",
                                "Directional Scale",
                                "Kaleidoscope",
                                "Mirror",
                                "Offset",
                                "Perspective",
                                "Shear",
                                "Sphere",
                                "Stretch",
                            ],
                        ),
                        (
                            "Mask & Matte",
                            theme::ACCENT_ORANGE,
                            NodeKind::Merge,
                            &[
                                "Bitmap",
                                "BSpline",
                                "Ellipse",
                                "Polygon",
                                "Rectangle",
                                "Triangle",
                                "Alpha Divide",
                                "Chroma Keyer",
                                "CryptoMatte",
                                "Delta Keyer",
                                "Depth Map",
                            ],
                        ),
                    ];
                    for (title, col, default_kind, items) in sections {
                        let visible: Vec<&&str> = items
                            .iter()
                            .filter(|n| q.is_empty() || n.to_ascii_lowercase().contains(&q))
                            .collect();
                        if visible.is_empty() {
                            continue;
                        }
                        ui.collapsing(egui::RichText::new(title).size(9.5_f32), |ui| {
                            for item in visible {
                                let kind = match *item {
                                    "ColorCorrector" => NodeKind::ColorCorrect,
                                    "Blur" => NodeKind::Blur,
                                    "Merge" => NodeKind::Merge,
                                    "Transform" => NodeKind::Transform,
                                    _ => default_kind,
                                };
                                if draw_fx_capsule_card(
                                    ui,
                                    item,
                                    col,
                                    &format!("Insert {item} node"),
                                ) {
                                    graph.add_node(kind);
                                }
                            }
                        });
                    }
                    ui.collapsing(
                        egui::RichText::new(format!(
                            "Node Categories ({})",
                            nle_core::FUSION_NODE_CATEGORIES.len()
                        ))
                        .size(9.5_f32),
                        |ui| {
                            for cat in nle_core::FUSION_NODE_CATEGORIES {
                                if !q.is_empty() && !cat.to_ascii_lowercase().contains(&q) {
                                    continue;
                                }
                                if draw_fx_capsule_card(
                                    ui,
                                    cat,
                                    theme::ACCENT_CYAN,
                                    &format!("Insert node from {cat}"),
                                ) {
                                    graph.add_node(NodeKind::Transform);
                                }
                            }
                        },
                    );
                    ui.collapsing(
                        egui::RichText::new(format!(
                            "FX Families ({})",
                            nle_core::RESOLVE_FX_FAMILIES.len()
                        ))
                        .size(9.5_f32),
                        |ui| {
                            for fam in nle_core::RESOLVE_FX_FAMILIES {
                                if !q.is_empty() && !fam.to_ascii_lowercase().contains(&q) {
                                    continue;
                                }
                                if draw_fx_capsule_card(
                                    ui,
                                    fam,
                                    theme::ACCENT_AMBER,
                                    &format!("Insert {fam} filter node"),
                                ) {
                                    graph.add_node(NodeKind::ColorCorrect);
                                }
                            }
                        },
                    );
                }
                1 => {
                    let tpls: [(&str, Color32, &[&str]); 6] = [
                        (
                            "Edit · Titles",
                            theme::ACCENT_CYAN,
                            &[
                                "Text Box",
                                "Text Swipe",
                                "Three Line Drop",
                                "Vertical Reveal",
                                "Lower Third",
                                "Title Reveal",
                            ],
                        ),
                        (
                            "Edit · Transitions",
                            theme::ACCENT_ORANGE,
                            &[
                                "Box Turn",
                                "Camera Shake",
                                "Checker Wipe",
                                "Crash Zoom",
                                "Cross Dissolve",
                                "Radial Shape",
                                "Round Lines",
                            ],
                        ),
                        (
                            "Edit · Effects",
                            Color32::from_rgb(138, 122, 214),
                            &[
                                "Flying Flag",
                                "Glitch",
                                "Night Vision",
                                "Paper Edge",
                                "Watermark",
                            ],
                        ),
                        (
                            "Motion Graphics",
                            theme::ACCENT_GREEN,
                            &[
                                "Circle Values",
                                "Crazy Circle",
                                "Radar",
                                "Scroller",
                                "Logo Stinger",
                            ],
                        ),
                        (
                            "Particles",
                            theme::ACCENT_AMBER,
                            &["Flash Bulbs", "Galaxy Swarm", "Glitter", "Snow", "Sparks"],
                        ),
                        (
                            "Shaders & Generators",
                            Color32::from_rgb(122, 170, 220),
                            &[
                                "Aluminium",
                                "Brick",
                                "Carbon Fiber",
                                "Chrome",
                                "Concrete",
                                "Glass",
                                "Gold",
                                "Marble",
                                "Checker",
                                "Color Bars",
                                "Color Wheel",
                            ],
                        ),
                    ];
                    for (sec, col, items) in tpls {
                        let visible: Vec<&&str> = items
                            .iter()
                            .filter(|n| q.is_empty() || n.to_ascii_lowercase().contains(&q))
                            .collect();
                        if visible.is_empty() {
                            continue;
                        }
                        ui.collapsing(egui::RichText::new(sec).size(9.5_f32), |ui| {
                            for item in visible {
                                if draw_fx_capsule_card(
                                    ui,
                                    item,
                                    col,
                                    &format!("Apply template {item}"),
                                ) {
                                    graph.add_node(NodeKind::Merge);
                                }
                            }
                        });
                    }
                }
                _ => {
                    for lut in [
                        "Cineon Log to Linear",
                        "DCI to Linear",
                        "Gamma 2.2 to Linear",
                        "Gamma 2.4 to Linear",
                        "Linear to Rec.709",
                        "Linear to sRGB",
                        "LogC to Rec.709",
                        "Film Print 2383",
                        "Rec.709 Linear",
                        "sRGB to Linear",
                    ] {
                        if !q.is_empty() && !lut.to_ascii_lowercase().contains(&q) {
                            continue;
                        }
                        let active = active_lut_name(snap) == lut;
                        let col = if active {
                            theme::ACCENT_RED
                        } else {
                            theme::ACCENT_CYAN
                        };
                        if draw_fx_capsule_card(ui, lut, col, &format!("Select LUT {lut}"))
                            && !engine.set_selected_clip_lut(Some(lut.to_owned()))
                        {
                            engine.set_project_lut(Some(lut.to_owned()));
                        }
                    }
                }
            }
        });
}

fn draw_fusion_inspector_body(
    ui: &mut egui::Ui,
    state: &mut FusionPageState,
    graph: &mut NodeGraph,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    insp_w: f32,
) {
    match state.inspector_tab {
        0 => {
            if let Some(id) = graph.selected
                && let Some(node) = graph.nodes.iter_mut().find(|n| n.id == id)
            {
                ui.label(
                    egui::RichText::new("Node Name")
                        .size(9.5_f32)
                        .color(theme::TEXT_MUTED),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut node.name)
                        .desired_width((insp_w - 28.0_f32).max(100.0_f32)),
                );
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(if node.bypassed { "Bypassed" } else { "Active" })
                            .size(9.5_f32)
                            .color(if node.bypassed {
                                theme::ACCENT_AMBER
                            } else {
                                theme::ACCENT_GREEN
                            }),
                    );
                    if ui.small_button("Toggle Bypass").clicked() {
                        node.bypassed = !node.bypassed;
                    }
                });
                ui.separator();
            }
            ui.label(
                egui::RichText::new("FileLUT Controls")
                    .strong()
                    .size(9.5_f32)
                    .color(theme::TEXT_PRIMARY),
            );
            ui.label(
                egui::RichText::new(format!("LUT: {}", active_lut_name(snap)))
                    .monospace()
                    .size(9.0_f32)
                    .color(theme::ACCENT_CYAN),
            );
            ui.add(egui::Slider::new(&mut state.lut_pre_gain, 0.0_f32..=4.0_f32).text("Pre-gain"));
            ui.add(
                egui::Slider::new(&mut state.lut_post_gain, 0.0_f32..=4.0_f32).text("Post-gain"),
            );
            ui.checkbox(&mut state.lut_pre_divide, "Pre-Divide / Post-Multiply");
        }
        1 => {
            ui.label(
                egui::RichText::new("Node Settings")
                    .strong()
                    .size(9.5_f32)
                    .color(theme::TEXT_PRIMARY),
            );
            ui.checkbox(&mut state.apply_mask_inverted, "Apply Mask Inverted");
            ui.checkbox(&mut state.multiply_by_mask, "Multiply by Mask");
            ui.checkbox(&mut state.use_object, "Use Object");
            ui.checkbox(&mut state.use_material, "Use Material");
            ui.separator();
            ui.label(
                egui::RichText::new("Layers")
                    .strong()
                    .size(9.5_f32)
                    .color(theme::TEXT_SECONDARY),
            );
            ui.label(
                egui::RichText::new(
                    "Process Layer: Default Layer\nInput Layer: Auto\nEffect Mask: Auto",
                )
                .monospace()
                .size(8.5_f32)
                .color(theme::TEXT_MUTED),
            );
            ui.separator();
            // Comments & Frame Render Script stored directly inside clip.node_graph
            let mut clip_ng = snap
                .selected_clip_id
                .and_then(|id| {
                    snap.project
                        .timeline
                        .tracks
                        .iter()
                        .flat_map(|t| t.clips.iter())
                        .find(|c| c.id == id)
                        .and_then(|c| c.node_graph.clone())
                })
                .unwrap_or_default();
            if clip_ng.nodes.is_empty() {
                clip_ng.nodes.push(nle_core::ClipGraphNode {
                    id: 1,
                    name: "Default".to_owned(),
                    kind: "Identity".to_owned(),
                    pos_x: 0.0,
                    pos_y: 0.0,
                    bypassed: false,
                    params: nle_core::NodeGraphParams::Identity,
                    comments: String::new(),
                    frame_script: String::new(),
                    keyframes: Vec::new(),
                });
            }
            let mut ng_changed = false;
            ui.label(
                egui::RichText::new("Comments")
                    .strong()
                    .size(9.5_f32)
                    .color(theme::TEXT_SECONDARY),
            );
            if ui
                .add(egui::TextEdit::multiline(&mut clip_ng.nodes[0].comments).desired_rows(2))
                .changed()
            {
                ng_changed = true;
            }
            ui.label(
                egui::RichText::new("Frame Render Script")
                    .strong()
                    .size(9.5_f32)
                    .color(theme::TEXT_SECONDARY),
            );
            if ui
                .add(egui::TextEdit::multiline(&mut clip_ng.nodes[0].frame_script).desired_rows(2))
                .changed()
            {
                ng_changed = true;
            }
            if ng_changed {
                engine.set_selected_clip_node_graph(Some(clip_ng));
            }
        }
        _ => {
            ui.label(
                egui::RichText::new("Modifiers")
                    .strong()
                    .size(9.5_f32)
                    .color(theme::TEXT_PRIMARY),
            );
            ui.label(
                egui::RichText::new("No active modifiers.\nRight-click a parameter to attach Perturb, Shake, or Expression.")
                    .size(9.0_f32)
                    .color(theme::TEXT_MUTED),
            );
        }
    }
}

fn draw_node_tool_icon(ui: &mut egui::Ui, kind: &str, tip: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(24.0_f32, 19.0_f32), Sense::click());
    let p = ui.painter_at(r);
    p.rect_filled(
        r,
        CornerRadius::same(3),
        if resp.hovered() {
            theme::BG_PANEL_RAISED
        } else {
            Color32::TRANSPARENT
        },
    );
    if resp.hovered() {
        p.rect_stroke(
            r,
            CornerRadius::same(3),
            Stroke::new(0.8_f32, theme::BORDER_STRONG),
            StrokeKind::Inside,
        );
    }
    let c = r.center();
    let col = if resp.hovered() {
        Color32::WHITE
    } else {
        theme::TEXT_SECONDARY
    };
    let s = Stroke::new(1.2_f32, col);
    match kind {
        "bg" => {
            p.rect_filled(
                Rect::from_center_size(c, Vec2::new(10.0_f32, 7.5_f32)),
                CornerRadius::same(1),
                col.gamma_multiply(0.45_f32),
            );
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::new(10.0_f32, 7.5_f32)),
                CornerRadius::same(1),
                s,
                StrokeKind::Inside,
            );
        }
        "noise" => {
            for (dx, dy) in [
                (-3.0_f32, -2.0_f32),
                (1.0_f32, -3.0_f32),
                (3.0_f32, 1.0_f32),
                (-2.0_f32, 2.5_f32),
                (0.0_f32, 0.0_f32),
            ] {
                p.circle_filled(Pos2::new(c.x + dx, c.y + dy), 1.0_f32, col);
            }
        }
        "text" | "text3d" => {
            p.text(
                c,
                Align2::CENTER_CENTER,
                if kind == "text3d" { "3T" } else { "T" },
                FontId::monospace(9.5_f32),
                col,
            );
        }
        "paint" => {
            p.line_segment(
                [
                    Pos2::new(c.x - 4.5_f32, c.y + 4.5_f32),
                    Pos2::new(c.x + 4.5_f32, c.y - 4.5_f32),
                ],
                Stroke::new(1.8_f32, theme::ACCENT_AMBER),
            );
            p.circle_filled(Pos2::new(c.x - 4.5_f32, c.y + 4.5_f32), 1.8_f32, col);
        }
        "cc" | "color" => {
            p.circle_stroke(
                Pos2::new(c.x - 2.4_f32, c.y + 1.5_f32),
                2.8_f32,
                Stroke::new(1.0_f32, theme::ACCENT_RED),
            );
            p.circle_stroke(
                Pos2::new(c.x + 2.4_f32, c.y + 1.5_f32),
                2.8_f32,
                Stroke::new(1.0_f32, theme::ACCENT_GREEN),
            );
            p.circle_stroke(
                Pos2::new(c.x, c.y - 2.2_f32),
                2.8_f32,
                Stroke::new(1.0_f32, theme::ACCENT_AMBER),
            );
        }
        "curves" => {
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::new(10.0_f32, 8.0_f32)),
                CornerRadius::same(1),
                Stroke::new(0.8_f32, theme::BORDER_STRONG),
                StrokeKind::Inside,
            );
            p.line_segment(
                [
                    Pos2::new(c.x - 4.0_f32, c.y + 3.0_f32),
                    Pos2::new(c.x, c.y - 0.5_f32),
                ],
                Stroke::new(1.2_f32, theme::ACCENT_CYAN),
            );
            p.line_segment(
                [
                    Pos2::new(c.x, c.y - 0.5_f32),
                    Pos2::new(c.x + 4.0_f32, c.y - 3.0_f32),
                ],
                Stroke::new(1.2_f32, theme::ACCENT_CYAN),
            );
        }
        "bright" => {
            p.circle_stroke(c, 3.8_f32, s);
            p.circle_filled(c, 1.8_f32, theme::ACCENT_AMBER);
        }
        "blur" | "blur_t" | "glow" => {
            p.circle_stroke(
                c,
                5.0_f32,
                Stroke::new(
                    0.9_f32,
                    if kind == "glow" {
                        theme::ACCENT_AMBER
                    } else {
                        theme::ACCENT_RED
                    }
                    .gamma_multiply(0.55_f32),
                ),
            );
            p.circle_filled(
                c,
                2.5_f32,
                if kind == "glow" {
                    theme::ACCENT_AMBER
                } else {
                    theme::ACCENT_RED
                },
            );
        }
        "merge" | "multimerge" => {
            p.rect_filled(
                Rect::from_min_size(
                    Pos2::new(c.x - 6.0_f32, c.y + 0.5_f32),
                    Vec2::new(7.5_f32, 4.8_f32),
                ),
                CornerRadius::same(1),
                col.gamma_multiply(0.55_f32),
            );
            p.rect_stroke(
                Rect::from_min_size(
                    Pos2::new(c.x - 1.5_f32, c.y - 4.8_f32),
                    Vec2::new(7.5_f32, 4.8_f32),
                ),
                CornerRadius::same(1),
                Stroke::new(1.2_f32, theme::ACCENT_BLUE),
                StrokeKind::Inside,
            );
            if kind == "multimerge" {
                p.line_segment(
                    [
                        Pos2::new(c.x - 5.5_f32, c.y - 4.0_f32),
                        Pos2::new(c.x - 2.5_f32, c.y - 4.0_f32),
                    ],
                    Stroke::new(1.1_f32, theme::ACCENT_CYAN),
                );
            }
        }
        "chbool" => {
            p.circle_filled(
                Pos2::new(c.x - 2.0_f32, c.y),
                3.0_f32,
                theme::ACCENT_CYAN.gamma_multiply(0.6_f32),
            );
            p.circle_stroke(
                Pos2::new(c.x + 2.0_f32, c.y),
                3.0_f32,
                Stroke::new(1.1_f32, col),
            );
        }
        "transform" => {
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::new(9.5_f32, 7.5_f32)),
                CornerRadius::same(1),
                Stroke::new(1.1_f32, theme::ACCENT_CYAN),
                StrokeKind::Inside,
            );
            p.line_segment(
                [Pos2::new(c.x - 7.0_f32, c.y), Pos2::new(c.x + 7.0_f32, c.y)],
                s,
            );
        }
        "rect" => {
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::new(9.5_f32, 7.5_f32)),
                CornerRadius::same(1),
                s,
                StrokeKind::Inside,
            );
        }
        "ellipse" => {
            p.circle_stroke(c, 4.2_f32, s);
        }
        "polygon" | "bspline" => {
            p.add(egui::Shape::closed_line(
                vec![
                    Pos2::new(c.x - 4.0_f32, c.y + 3.0_f32),
                    Pos2::new(c.x - 2.0_f32, c.y - 4.0_f32),
                    Pos2::new(c.x + 4.0_f32, c.y - 1.5_f32),
                    Pos2::new(c.x + 2.5_f32, c.y + 4.0_f32),
                ],
                s,
            ));
        }
        "pemitter" | "prender" => {
            for (dx, dy) in [
                (-4.0_f32, 2.0_f32),
                (-1.0_f32, -2.5_f32),
                (2.5_f32, -1.0_f32),
                (4.0_f32, 3.0_f32),
                (0.0_f32, 3.5_f32),
            ] {
                p.circle_filled(Pos2::new(c.x + dx, c.y + dy), 1.15_f32, theme::ACCENT_GREEN);
            }
        }
        "img3d" => {
            // Angled 3D image plane quad
            p.add(egui::Shape::closed_line(
                vec![
                    Pos2::new(c.x - 5.5_f32, c.y + 3.0_f32),
                    Pos2::new(c.x - 2.0_f32, c.y - 3.5_f32),
                    Pos2::new(c.x + 5.5_f32, c.y - 1.5_f32),
                    Pos2::new(c.x + 2.0_f32, c.y + 4.5_f32),
                ],
                Stroke::new(1.15_f32, theme::ACCENT_CYAN),
            ));
        }
        "shape3d" => {
            // Isometric wireframe cube
            let top = [
                Pos2::new(c.x, c.y - 5.0_f32),
                Pos2::new(c.x + 5.0_f32, c.y - 2.2_f32),
                Pos2::new(c.x, c.y + 0.6_f32),
                Pos2::new(c.x - 5.0_f32, c.y - 2.2_f32),
            ];
            p.add(egui::Shape::closed_line(
                top.to_vec(),
                Stroke::new(1.05_f32, col),
            ));
            p.line_segment(
                [top[1], Pos2::new(top[1].x, c.y + 3.0_f32)],
                Stroke::new(1.05_f32, col),
            );
            p.line_segment(
                [top[2], Pos2::new(top[2].x, c.y + 5.4_f32)],
                Stroke::new(1.05_f32, col),
            );
            p.line_segment(
                [top[3], Pos2::new(top[3].x, c.y + 3.0_f32)],
                Stroke::new(1.05_f32, col),
            );
            p.line_segment(
                [
                    Pos2::new(top[3].x, c.y + 3.0_f32),
                    Pos2::new(top[2].x, c.y + 5.4_f32),
                ],
                Stroke::new(1.05_f32, col),
            );
            p.line_segment(
                [
                    Pos2::new(top[1].x, c.y + 3.0_f32),
                    Pos2::new(top[2].x, c.y + 5.4_f32),
                ],
                Stroke::new(1.05_f32, col),
            );
        }
        "xform3d" => {
            // 3D RGB gizmo axes (X, Y, Z)
            p.line_segment(
                [c, Pos2::new(c.x + 5.5_f32, c.y + 1.5_f32)],
                Stroke::new(1.3_f32, theme::ACCENT_RED),
            );
            p.line_segment(
                [c, Pos2::new(c.x, c.y - 5.5_f32)],
                Stroke::new(1.3_f32, theme::ACCENT_GREEN),
            );
            p.line_segment(
                [c, Pos2::new(c.x - 4.5_f32, c.y + 3.5_f32)],
                Stroke::new(1.3_f32, theme::ACCENT_CYAN),
            );
            p.circle_filled(c, 1.5_f32, Color32::WHITE);
        }
        "spot3d" => {
            // Spotlight cone
            let apex = Pos2::new(c.x - 4.5_f32, c.y - 3.5_f32);
            p.circle_filled(apex, 2.0_f32, theme::ACCENT_AMBER);
            p.line_segment(
                [apex, Pos2::new(c.x + 5.0_f32, c.y + 0.5_f32)],
                Stroke::new(1.1_f32, theme::ACCENT_AMBER),
            );
            p.line_segment(
                [apex, Pos2::new(c.x - 0.5_f32, c.y + 5.0_f32)],
                Stroke::new(1.1_f32, theme::ACCENT_AMBER),
            );
            p.line_segment(
                [
                    Pos2::new(c.x + 5.0_f32, c.y + 0.5_f32),
                    Pos2::new(c.x - 0.5_f32, c.y + 5.0_f32),
                ],
                Stroke::new(0.9_f32, col),
            );
        }
        "cam3d" => {
            // Camera body + lens cone
            p.rect_stroke(
                Rect::from_min_size(
                    Pos2::new(c.x - 6.0_f32, c.y - 3.0_f32),
                    Vec2::new(7.5_f32, 6.0_f32),
                ),
                CornerRadius::same(1),
                Stroke::new(1.1_f32, col),
                StrokeKind::Inside,
            );
            p.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(c.x + 1.5_f32, c.y),
                    Pos2::new(c.x + 6.0_f32, c.y - 3.2_f32),
                    Pos2::new(c.x + 6.0_f32, c.y + 3.2_f32),
                ],
                col,
                Stroke::NONE,
            ));
        }
        "merge3d" => {
            // Two intersecting 3D diamond nodes
            let a = Pos2::new(c.x - 2.2_f32, c.y);
            let b = Pos2::new(c.x + 2.2_f32, c.y);
            for pt in [a, b] {
                p.add(egui::Shape::closed_line(
                    vec![
                        Pos2::new(pt.x, pt.y - 4.0_f32),
                        Pos2::new(pt.x + 3.6_f32, pt.y),
                        Pos2::new(pt.x, pt.y + 4.0_f32),
                        Pos2::new(pt.x - 3.6_f32, pt.y),
                    ],
                    Stroke::new(1.1_f32, theme::ACCENT_CYAN),
                ));
            }
        }
        "render3d" => {
            // Render output frame with play/triangle core
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::new(11.0_f32, 8.5_f32)),
                CornerRadius::same(1),
                Stroke::new(1.1_f32, theme::ACCENT_GREEN),
                StrokeKind::Inside,
            );
            p.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - 2.0_f32, c.y - 2.5_f32),
                    Pos2::new(c.x + 3.0_f32, c.y),
                    Pos2::new(c.x - 2.0_f32, c.y + 2.5_f32),
                ],
                theme::ACCENT_GREEN,
                Stroke::NONE,
            ));
        }
        "bypass" => {
            p.circle_stroke(c, 4.6_f32, Stroke::new(1.15_f32, theme::ACCENT_AMBER));
            p.line_segment(
                [
                    Pos2::new(c.x - 3.6_f32, c.y + 3.6_f32),
                    Pos2::new(c.x + 3.6_f32, c.y - 3.6_f32),
                ],
                Stroke::new(1.2_f32, theme::ACCENT_AMBER),
            );
        }
        _ => {
            p.line_segment(
                [
                    Pos2::new(c.x - 4.0_f32, c.y - 4.0_f32),
                    Pos2::new(c.x + 4.0_f32, c.y + 4.0_f32),
                ],
                Stroke::new(1.3_f32, theme::ACCENT_RED),
            );
            p.line_segment(
                [
                    Pos2::new(c.x + 4.0_f32, c.y - 4.0_f32),
                    Pos2::new(c.x - 4.0_f32, c.y + 4.0_f32),
                ],
                Stroke::new(1.3_f32, theme::ACCENT_RED),
            );
        }
    }
    resp.on_hover_text(tip).clicked()
}

fn draw_spline_panel(
    ui: &mut egui::Ui,
    state: &mut FusionPageState,
    engine: &mut EditorEngine,
    size: Vec2,
    frame: i64,
    total_f: i64,
) {
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(r), |ui| {
        egui::Frame::NONE
            .fill(Color32::from_rgb(20, 21, 26))
            .stroke(Stroke::new(1.0_f32, theme::BORDER))
            .inner_margin(egui::Margin::same(0))
            .show(ui, |ui| {
                ui.set_min_size(size);
                let hdr_h = 20.0_f32;
                let foot_h = 24.0_f32;
                let body_h = (size.y - hdr_h - foot_h).max(36.0_f32);
                let left_w = 112.0_f32;
                let grid_w = (size.x - left_w).max(60.0_f32);

                // Top Header Bar (matches f_062.jpg)
                let (hr, _) = ui.allocate_exact_size(Vec2::new(size.x, hdr_h), Sense::hover());
                let hp = ui.painter_at(hr);
                hp.rect_filled(hr, CornerRadius::ZERO, theme::BG_BAR);
                hp.line_segment(
                    [
                        Pos2::new(hr.left(), hr.bottom()),
                        Pos2::new(hr.right(), hr.bottom()),
                    ],
                    Stroke::new(0.8_f32, theme::BORDER),
                );
                hp.text(
                    Pos2::new(hr.left() + 8.0_f32, hr.center().y),
                    Align2::LEFT_CENTER,
                    "Spline",
                    FontId::proportional(10.0_f32),
                    theme::TEXT_PRIMARY,
                );
                hp.text(
                    Pos2::new(hr.right() - 10.0_f32, hr.center().y),
                    Align2::RIGHT_CENTER,
                    "↕ ──   ↔ ──   [ ]   ⌕   ⋯",
                    FontId::monospace(8.5_f32),
                    theme::TEXT_MUTED,
                );

                // Body: Channel List | Y-Axis + X-Axis Ruler + Coordinate Grid
                let t_now = (frame as f32 / total_f.max(1) as f32).clamp(0.0_f32, 1.0_f32);
                let eval = |t: f32| -> f32 {
                    match state.spline_mode {
                        1 => t,
                        2 => {
                            if t < 0.5_f32 {
                                0.15_f32
                            } else {
                                0.85_f32
                            }
                        }
                        _ => 0.5_f32 + (t * std::f32::consts::PI).sin() * 0.38_f32,
                    }
                };
                let cur_val = eval(t_now);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0_f32;
                    ui.allocate_ui_with_layout(
                        Vec2::new(left_w, body_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::Frame::NONE
                                .fill(Color32::from_rgb(24, 25, 30))
                                .inner_margin(egui::Margin::symmetric(6, 4))
                                .show(ui, |ui| {
                                    ui.set_min_size(Vec2::new(left_w - 12.0_f32, body_h - 8.0_f32));
                                    for (i, lbl) in
                                        ["Zoom", "Angle", "Blend", "Pre-gain"].iter().enumerate()
                                    {
                                        ui.checkbox(
                                            &mut state.spline_channels[i],
                                            egui::RichText::new(*lbl).size(8.8_f32),
                                        );
                                    }
                                });
                        },
                    );
                    let (plot, p_resp) =
                        ui.allocate_exact_size(Vec2::new(grid_w, body_h), Sense::click_and_drag());
                    let p = ui.painter_at(plot);
                    p.rect_filled(plot, CornerRadius::ZERO, Color32::from_rgb(16, 17, 21));
                    let ruler_h = 16.0_f32;
                    let inner = Rect::from_min_max(
                        Pos2::new(plot.left(), plot.top() + ruler_h),
                        Pos2::new(plot.right(), plot.bottom() - 6.0_f32),
                    );
                    p.rect_filled(
                        Rect::from_min_size(plot.min, Vec2::new(grid_w, ruler_h)),
                        CornerRadius::ZERO,
                        Color32::from_rgb(22, 23, 28),
                    );
                    p.line_segment(
                        [
                            Pos2::new(plot.left(), plot.top()),
                            Pos2::new(plot.left(), plot.bottom()),
                        ],
                        Stroke::new(1.0_f32, theme::BORDER_STRONG),
                    );
                    p.line_segment(
                        [
                            Pos2::new(plot.left(), inner.top()),
                            Pos2::new(plot.right(), inner.top()),
                        ],
                        Stroke::new(0.8_f32, theme::BORDER),
                    );

                    // Y-axis ticks & horizontal gridlines (-0.9..-1.8 style)
                    for i in 0..=6 {
                        let frac = i as f32 / 6.0_f32;
                        let gy = inner.top() + inner.height() * frac;
                        p.line_segment(
                            [Pos2::new(inner.left(), gy), Pos2::new(inner.right(), gy)],
                            Stroke::new(0.5_f32, Color32::from_rgba_unmultiplied(80, 86, 100, 75)),
                        );
                        if i > 0 && i < 6 {
                            p.text(
                                Pos2::new(inner.left() + 4.0_f32, gy),
                                Align2::LEFT_CENTER,
                                format!("{:.1}", 1.0 - frac),
                                FontId::monospace(7.2_f32),
                                theme::TEXT_MUTED,
                            );
                        }
                    }
                    // X-axis numbered ticks & vertical gridlines
                    let cols = 8_usize;
                    for i in 0..=cols {
                        let frac = i as f32 / cols as f32;
                        let gx = inner.left() + inner.width() * frac;
                        p.line_segment(
                            [Pos2::new(gx, inner.top()), Pos2::new(gx, inner.bottom())],
                            Stroke::new(0.5_f32, Color32::from_rgba_unmultiplied(80, 86, 100, 75)),
                        );
                        if i < cols {
                            let fnum = (frac * total_f as f32).round() as i64;
                            p.text(
                                Pos2::new(gx + 3.0_f32, plot.top() + 8.0_f32),
                                Align2::LEFT_CENTER,
                                format!("{fnum}"),
                                FontId::monospace(7.2_f32),
                                theme::TEXT_MUTED,
                            );
                        }
                    }
                    // Active curves
                    let colors = [
                        theme::ACCENT_CYAN,
                        theme::ACCENT_AMBER,
                        theme::ACCENT_GREEN,
                        theme::ACCENT_RED,
                    ];
                    for (ci, col) in colors.iter().enumerate() {
                        if !state.spline_channels[ci] {
                            continue;
                        }
                        let off = (ci as f32 - 1.0_f32) * 0.08_f32;
                        let curve: Vec<Pos2> = (0..=28)
                            .map(|i| {
                                let t = i as f32 / 28.0_f32;
                                let v = (eval(t) + off).clamp(0.05_f32, 0.95_f32);
                                Pos2::new(
                                    inner.left() + t * inner.width(),
                                    inner.bottom() - v * inner.height(),
                                )
                            })
                            .collect();
                        p.add(egui::Shape::line(curve, Stroke::new(1.5_f32, *col)));
                    }
                    // Red shield-cap playhead
                    let ph_x = inner.left() + t_now * inner.width();
                    p.line_segment(
                        [
                            Pos2::new(ph_x, plot.top() + 8.0_f32),
                            Pos2::new(ph_x, inner.bottom()),
                        ],
                        Stroke::new(1.4_f32, theme::ACCENT_RED),
                    );
                    p.add(egui::Shape::convex_polygon(
                        vec![
                            Pos2::new(ph_x - 4.0_f32, plot.top() + 2.0_f32),
                            Pos2::new(ph_x + 4.0_f32, plot.top() + 2.0_f32),
                            Pos2::new(ph_x + 4.0_f32, plot.top() + 7.0_f32),
                            Pos2::new(ph_x, plot.top() + 11.0_f32),
                            Pos2::new(ph_x - 4.0_f32, plot.top() + 7.0_f32),
                        ],
                        theme::ACCENT_RED,
                        Stroke::NONE,
                    ));
                    // Bottom scrollbar rail
                    p.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(plot.left() + 4.0_f32, plot.bottom() - 4.0_f32),
                            Vec2::new((grid_w * 0.55_f32).max(20.0_f32), 3.0_f32),
                        ),
                        CornerRadius::same(2),
                        Color32::from_rgb(76, 80, 92),
                    );
                    if (p_resp.clicked() || p_resp.dragged())
                        && let Some(pos) = p_resp.interact_pointer_pos()
                    {
                        let ratio = ((pos.x - inner.left()) / inner.width().max(1.0_f32))
                            .clamp(0.0_f32, 1.0_f32);
                        engine.set_playhead((ratio * total_f as f32).round() as i64);
                    }
                });

                // Bottom Footer Bar (curve tool icons + Time/Value readout boxes, matches f_062.jpg)
                let (fr, _) = ui.allocate_exact_size(Vec2::new(size.x, foot_h), Sense::hover());
                let fp = ui.painter_at(fr);
                fp.rect_filled(fr, CornerRadius::ZERO, theme::BG_BAR);
                fp.line_segment(
                    [
                        Pos2::new(fr.left(), fr.top()),
                        Pos2::new(fr.right(), fr.top()),
                    ],
                    Stroke::new(0.8_f32, theme::BORDER),
                );
                ui.allocate_new_ui(
                    egui::UiBuilder::new().max_rect(fr.shrink2(Vec2::new(6.0_f32, 2.0_f32))),
                    |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0_f32;
                            for (i, (sym, tip)) in [
                                ("⌒", "Smooth (S)"),
                                ("／", "Linear (L)"),
                                ("┐", "Step In"),
                                ("└", "Step Out"),
                                ("✕", "Flatten"),
                                ("⟲", "Set Loop"),
                                ("⇄", "Ping-Pong"),
                                ("↺", "Reverse"),
                            ]
                            .iter()
                            .enumerate()
                            {
                                let active = (i == 0 && state.spline_mode == 0)
                                    || (i == 1 && state.spline_mode == 1)
                                    || (i == 2 && state.spline_mode == 2);
                                if ui
                                    .selectable_label(
                                        active,
                                        egui::RichText::new(*sym).monospace().size(9.5_f32),
                                    )
                                    .on_hover_text(*tip)
                                    .clicked()
                                    && i <= 2
                                {
                                    state.spline_mode = i;
                                }
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0_f32;
                                    egui::Frame::NONE
                                        .fill(Color32::from_rgb(16, 17, 21))
                                        .stroke(Stroke::new(0.8_f32, theme::BORDER))
                                        .inner_margin(egui::Margin::symmetric(5, 1))
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new(format!("{cur_val:.3}"))
                                                    .monospace()
                                                    .size(8.5_f32)
                                                    .color(theme::TEXT_PRIMARY),
                                            );
                                        });
                                    ui.label(
                                        egui::RichText::new("Value v")
                                            .size(8.5_f32)
                                            .color(theme::TEXT_SECONDARY),
                                    );
                                    egui::Frame::NONE
                                        .fill(Color32::from_rgb(16, 17, 21))
                                        .stroke(Stroke::new(0.8_f32, theme::BORDER))
                                        .inner_margin(egui::Margin::symmetric(5, 1))
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new(format!("{frame}.0"))
                                                    .monospace()
                                                    .size(8.5_f32)
                                                    .color(theme::TEXT_PRIMARY),
                                            );
                                        });
                                    ui.label(
                                        egui::RichText::new("Time v")
                                            .size(8.5_f32)
                                            .color(theme::TEXT_SECONDARY),
                                    );
                                },
                            );
                        });
                    },
                );
            });
    });
}

fn draw_keyframes_timeline(
    ui: &mut egui::Ui,
    graph: &NodeGraph,
    engine: &mut EditorEngine,
    size: Vec2,
    frame: i64,
    total_f: i64,
) {
    let (r, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let p = ui.painter_at(r);
    let hdr_h = 20.0_f32;
    let foot_h = 24.0_f32;
    let ruler_h = 16.0_f32;
    let left_w = 112.0_f32;
    let lane_x = r.left() + left_w;
    let lane_w = (r.width() - left_w).max(50.0_f32);
    let body_top = r.top() + hdr_h;
    let body_bot = r.bottom() - foot_h;

    p.rect_filled(r, CornerRadius::ZERO, Color32::from_rgb(20, 21, 26));
    p.rect_stroke(
        r,
        CornerRadius::ZERO,
        Stroke::new(1.0_f32, theme::BORDER),
        StrokeKind::Inside,
    );

    // Header Bar (matches f_027.jpg)
    p.rect_filled(
        Rect::from_min_size(r.min, Vec2::new(r.width(), hdr_h)),
        CornerRadius::ZERO,
        theme::BG_BAR,
    );
    p.line_segment(
        [
            Pos2::new(r.left(), body_top),
            Pos2::new(r.right(), body_top),
        ],
        Stroke::new(0.8_f32, theme::BORDER),
    );
    p.text(
        Pos2::new(r.left() + 8.0_f32, r.top() + hdr_h * 0.5_f32),
        Align2::LEFT_CENTER,
        "Keyframes",
        FontId::proportional(10.0_f32),
        theme::TEXT_PRIMARY,
    );
    p.text(
        Pos2::new(r.right() - 10.0_f32, r.top() + hdr_h * 0.5_f32),
        Align2::RIGHT_CENTER,
        "↔ ──   [ ]   ⌕   ↕   ⋯",
        FontId::monospace(8.5_f32),
        theme::TEXT_MUTED,
    );

    // Left Tree Column + Numbered Frame Ruler
    p.rect_filled(
        Rect::from_min_max(Pos2::new(r.left(), body_top), Pos2::new(lane_x, body_bot)),
        CornerRadius::ZERO,
        Color32::from_rgb(24, 25, 30),
    );
    p.rect_filled(
        Rect::from_min_size(Pos2::new(lane_x, body_top), Vec2::new(lane_w, ruler_h)),
        CornerRadius::ZERO,
        Color32::from_rgb(22, 23, 28),
    );
    p.line_segment(
        [Pos2::new(lane_x, body_top), Pos2::new(lane_x, body_bot)],
        Stroke::new(1.0_f32, theme::BORDER_STRONG),
    );
    p.line_segment(
        [
            Pos2::new(r.left(), body_top + ruler_h),
            Pos2::new(r.right(), body_top + ruler_h),
        ],
        Stroke::new(0.8_f32, theme::BORDER),
    );

    let cols = 8_usize;
    for i in 0..=cols {
        let frac = i as f32 / cols as f32;
        let gx = lane_x + lane_w * frac;
        p.line_segment(
            [
                Pos2::new(gx, body_top + ruler_h),
                Pos2::new(gx, body_bot - 6.0_f32),
            ],
            Stroke::new(0.5_f32, Color32::from_rgba_unmultiplied(80, 86, 100, 75)),
        );
        if i < cols {
            let fnum = (frac * total_f as f32).round() as i64;
            p.text(
                Pos2::new(gx + 3.0_f32, body_top + ruler_h * 0.5_f32),
                Align2::LEFT_CENTER,
                format!("{fnum}"),
                FontId::monospace(7.2_f32),
                theme::TEXT_MUTED,
            );
        }
    }

    // Node Rows with Lock icon, chevron, name & keyframe bars (matches f_027.jpg)
    let row_h = 18.0_f32;
    for (i, node) in graph.nodes.iter().enumerate() {
        let ry = body_top + ruler_h + 2.0_f32 + i as f32 * row_h;
        if ry + row_h > body_bot - 6.0_f32 {
            break;
        }
        // Padlock icon
        let lx = r.left() + 8.0_f32;
        let ly = ry + row_h * 0.5_f32;
        p.rect_stroke(
            Rect::from_center_size(Pos2::new(lx, ly + 1.0_f32), Vec2::new(6.0_f32, 4.8_f32)),
            CornerRadius::same(1),
            Stroke::new(0.8_f32, theme::TEXT_MUTED),
            StrokeKind::Inside,
        );
        let short: String = node.name.chars().take(12).collect();
        p.text(
            Pos2::new(r.left() + 18.0_f32, ly),
            Align2::LEFT_CENTER,
            format!("> {short}"),
            FontId::proportional(8.8_f32),
            theme::TEXT_SECONDARY,
        );
        p.rect_filled(
            Rect::from_min_size(
                Pos2::new(lane_x + 2.0_f32, ry + 4.0_f32),
                Vec2::new((lane_w - 4.0_f32).max(8.0_f32), row_h - 8.0_f32),
            ),
            CornerRadius::same(2),
            Color32::from_rgb(38, 44, 56),
        );
        // Diamond markers at key points
        for frac in [0.02_f32, 0.5_f32, 0.96_f32] {
            let kx = lane_x + lane_w * frac;
            p.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(kx, ly - 3.0_f32),
                    Pos2::new(kx + 3.0_f32, ly),
                    Pos2::new(kx, ly + 3.0_f32),
                    Pos2::new(kx - 3.0_f32, ly),
                ],
                theme::ACCENT_AMBER,
                Stroke::NONE,
            ));
        }
    }

    // Bottom horizontal scrollbar rail inside timeline area
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(lane_x + 4.0_f32, body_bot - 4.0_f32),
            Vec2::new((lane_w * 0.65_f32).max(20.0_f32), 3.0_f32),
        ),
        CornerRadius::same(2),
        Color32::from_rgb(76, 80, 92),
    );

    // Red shield-cap playhead
    let ph_x = lane_x + (frame as f32 / total_f.max(1) as f32).clamp(0.0_f32, 1.0_f32) * lane_w;
    p.line_segment(
        [
            Pos2::new(ph_x, body_top + 8.0_f32),
            Pos2::new(ph_x, body_bot - 5.0_f32),
        ],
        Stroke::new(1.4_f32, theme::ACCENT_RED),
    );
    p.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(ph_x - 4.0_f32, body_top + 2.0_f32),
            Pos2::new(ph_x + 4.0_f32, body_top + 2.0_f32),
            Pos2::new(ph_x + 4.0_f32, body_top + 7.0_f32),
            Pos2::new(ph_x, body_top + 11.0_f32),
            Pos2::new(ph_x - 4.0_f32, body_top + 7.0_f32),
        ],
        theme::ACCENT_RED,
        Stroke::NONE,
    ));

    // Footer Bar (matches f_027.jpg: left stretch/table icons, right Time dropdown + box)
    p.rect_filled(
        Rect::from_min_size(Pos2::new(r.left(), body_bot), Vec2::new(r.width(), foot_h)),
        CornerRadius::ZERO,
        theme::BG_BAR,
    );
    p.line_segment(
        [
            Pos2::new(r.left(), body_bot),
            Pos2::new(r.right(), body_bot),
        ],
        Stroke::new(0.8_f32, theme::BORDER),
    );
    p.text(
        Pos2::new(r.left() + 8.0_f32, body_bot + foot_h * 0.5_f32),
        Align2::LEFT_CENTER,
        "→|←   ⊞",
        FontId::monospace(9.0_f32),
        theme::TEXT_MUTED,
    );
    let box_r = Rect::from_min_size(
        Pos2::new(r.right() - 48.0_f32, body_bot + 4.0_f32),
        Vec2::new(40.0_f32, 16.0_f32),
    );
    p.rect_filled(box_r, CornerRadius::same(2), Color32::from_rgb(16, 17, 21));
    p.rect_stroke(
        box_r,
        CornerRadius::same(2),
        Stroke::new(0.8_f32, theme::BORDER),
        StrokeKind::Inside,
    );
    p.text(
        box_r.center(),
        Align2::CENTER_CENTER,
        format!("{frame}.0"),
        FontId::monospace(8.2_f32),
        theme::TEXT_PRIMARY,
    );
    p.text(
        Pos2::new(box_r.left() - 6.0_f32, body_bot + foot_h * 0.5_f32),
        Align2::RIGHT_CENTER,
        "Time v",
        FontId::proportional(8.5_f32),
        theme::TEXT_SECONDARY,
    );

    if (resp.clicked() || resp.dragged())
        && let Some(pos) = resp.interact_pointer_pos()
        && pos.x >= lane_x
        && pos.y >= body_top
        && pos.y <= body_bot
    {
        let ratio = ((pos.x - lane_x) / lane_w.max(1.0_f32)).clamp(0.0_f32, 1.0_f32);
        engine.set_playhead((ratio * total_f as f32).round() as i64);
    }
}

fn draw_fx_capsule_card(ui: &mut egui::Ui, label: &str, badge_color: Color32, tip: &str) -> bool {
    let w = (ui.available_width() - 4.0_f32).max(100.0_f32);
    let h = 24.0_f32;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let p = ui.painter_at(rect);
    let fill = if resp.hovered() {
        Color32::from_rgb(52, 54, 64)
    } else {
        Color32::from_rgb(40, 42, 49)
    };
    let border = if resp.hovered() {
        Color32::from_rgb(92, 96, 108)
    } else {
        Color32::from_rgb(60, 62, 70)
    };
    p.rect_filled(rect, CornerRadius::same(4), fill);
    p.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    let badge_center = Pos2::new(rect.left() + 13.0_f32, rect.center().y);
    p.circle_filled(badge_center, 7.0_f32, badge_color.gamma_multiply(0.28_f32));
    p.circle_stroke(badge_center, 7.0_f32, Stroke::new(1.0_f32, badge_color));
    icons::draw_badge_fx(&p, badge_center, 6.5_f32, badge_color);
    let short: String = label.chars().take(22).collect();
    p.text(
        Pos2::new(rect.left() + 26.0_f32, rect.center().y),
        Align2::LEFT_CENTER,
        short,
        FontId::proportional(9.5_f32),
        if resp.hovered() {
            Color32::WHITE
        } else {
            theme::TEXT_PRIMARY
        },
    );
    resp.on_hover_text(tip).clicked()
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
