use crate::nodes::{self, NodeGraph, NodeKind};
use crate::preview::PreviewTexture;
use crate::theme;
use eframe::egui::{self, Color32, CornerRadius, CursorIcon, Pos2, Sense, Stroke, Vec2};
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
    pub show_effects: bool,
    pub show_inspector: bool,
    pub inspector_tab: usize, // 0=Tools, 1=Modifiers
    pub fx_category: usize,   // 0=Tools, 1=Templates, 2=LUTs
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
            show_effects: true,
            show_inspector: true,
            inspector_tab: 0,
            fx_category: 0,
            fx_ratio: 0.17_f32,
            insp_ratio: 0.22_f32,
            viewer_ratio: 0.50_f32,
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
        if fresh {
            if let Some(cache) = &self.eval_cache {
                return cache.output.clone();
            }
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
                    format!("ExecGraph OK · {order} nodes evaluated · frame {frame}"),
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

pub fn draw_fusion_toolbar(ui: &mut egui::Ui, state: &mut FusionPageState, snap: &EditorSnapshot) {
    ui.horizontal_centered(|ui| {
        for (lbl, active, tip) in [
            ("Media Pool", false, "Toggle Media Pool bin"),
            (
                "Effects",
                state.show_effects,
                "Toggle Fusion Effects library",
            ),
            ("Clips", false, "Toggle timeline clips strip"),
            ("Nodes", true, "Focus compositor node flow"),
        ] {
            let resp = ui
                .selectable_label(
                    active,
                    egui::RichText::new(lbl).size(11.0_f32).color(if active {
                        Color32::WHITE
                    } else {
                        theme::TEXT_SECONDARY
                    }),
                )
                .on_hover_text(tip);
            if lbl == "Effects" && resp.clicked() {
                state.show_effects = !state.show_effects;
            }
            if active {
                ui.painter().line_segment(
                    [
                        Pos2::new(resp.rect.left(), resp.rect.bottom() + 1.0_f32),
                        Pos2::new(resp.rect.right(), resp.rect.bottom() + 1.0_f32),
                    ],
                    Stroke::new(2.0_f32, theme::ACCENT_AMBER),
                );
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .selectable_label(state.show_inspector, "Inspector")
                .on_hover_text("Toggle selected node Inspector")
                .clicked()
            {
                state.show_inspector = !state.show_inspector;
            }
            ui.label(
                egui::RichText::new("Metadata")
                    .size(11.0_f32)
                    .color(theme::TEXT_MUTED),
            )
            .on_hover_text("Metadata panel");
            ui.label(
                egui::RichText::new("Keyframes")
                    .size(11.0_f32)
                    .color(theme::TEXT_MUTED),
            )
            .on_hover_text("Keyframes timeline panel");
            ui.label(
                egui::RichText::new("Spline")
                    .size(11.0_f32)
                    .color(theme::TEXT_MUTED),
            )
            .on_hover_text("Spline curve editor");
            ui.separator();
            ui.label(
                egui::RichText::new(&snap.project.name)
                    .size(11.0_f32)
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
    let fx_w = if state.show_effects {
        (avail.x * state.fx_ratio).clamp(130.0_f32, (avail.x * 0.30_f32).max(160.0_f32))
    } else {
        0.0_f32
    };
    let insp_w = if state.show_inspector {
        (avail.x * state.insp_ratio).clamp(160.0_f32, (avail.x * 0.34_f32).max(180.0_f32))
    } else {
        0.0_f32
    };
    let sp_w = (if state.show_effects { 6.0_f32 } else { 0.0_f32 })
        + (if state.show_inspector {
            6.0_f32
        } else {
            0.0_f32
        });
    let center_w = (avail.x - fx_w - insp_w - sp_w).max(260.0_f32);
    let viewer_h =
        (avail.y * state.viewer_ratio).clamp(120.0_f32, (avail.y - 170.0_f32).max(140.0_f32));
    let flow_h = (avail.y - viewer_h - 68.0_f32).max(120.0_f32);

    ui.horizontal(|ui| {
        // Left: Effects / Tools / Templates / LUTs
        if state.show_effects {
            ui.allocate_ui_with_layout(
                Vec2::new(fx_w, avail.y),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::Frame::NONE
                        .fill(theme::BG_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(fx_w - 12.0_f32, avail.y - 12.0_f32));
                            ui.label(
                                egui::RichText::new("Effects")
                                    .strong()
                                    .size(11.0_f32)
                                    .color(theme::TEXT_SECONDARY),
                            );
                            ui.separator();
                            ui.horizontal(|ui| {
                                for (i, grp) in ["Tools", "Templates", "LUTs"].iter().enumerate() {
                                    if ui
                                        .selectable_label(
                                            state.fx_category == i,
                                            egui::RichText::new(*grp).size(10.0_f32),
                                        )
                                        .on_hover_text(format!("Browse {grp}"))
                                        .clicked()
                                    {
                                        state.fx_category = i;
                                    }
                                }
                            });
                            ui.separator();
                            egui::ScrollArea::vertical()
                                .id_salt("fusion_fx_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 3.0_f32;
                                    match state.fx_category {
                                        0 => {
                                            for (lbl, kind, badge_col, tip) in [
                                                (
                                                    "Transform",
                                                    NodeKind::Transform,
                                                    theme::ACCENT_CYAN,
                                                    "Add 2D spatial Transform node",
                                                ),
                                                (
                                                    "ColorCorrector",
                                                    NodeKind::ColorCorrect,
                                                    theme::ACCENT_AMBER,
                                                    "Add ColorCorrector node",
                                                ),
                                                (
                                                    "Blur",
                                                    NodeKind::Blur,
                                                    Color32::from_rgb(138, 122, 214),
                                                    "Add Gaussian Blur node",
                                                ),
                                                (
                                                    "Merge",
                                                    NodeKind::Merge,
                                                    theme::ACCENT_GREEN,
                                                    "Add Merge compositing node",
                                                ),
                                            ] {
                                                if draw_fx_capsule_card(ui, lbl, badge_col, tip) {
                                                    graph.add_node(kind);
                                                }
                                            }
                                            ui.add_space(4.0_f32);
                                            ui.collapsing(
                                                egui::RichText::new(format!(
                                                    "Node Categories ({})",
                                                    nle_core::FUSION_NODE_CATEGORIES.len()
                                                ))
                                                .size(10.0_f32),
                                                |ui| {
                                                    for cat in nle_core::FUSION_NODE_CATEGORIES {
                                                        let (mapped, bcol) = if cat.contains("Blur")
                                                        {
                                                            (
                                                                NodeKind::Blur,
                                                                Color32::from_rgb(138, 122, 214),
                                                            )
                                                        } else if cat.contains("Color")
                                                            || cat.contains("LUT")
                                                            || cat.contains("Film")
                                                        {
                                                            (
                                                                NodeKind::ColorCorrect,
                                                                theme::ACCENT_AMBER,
                                                            )
                                                        } else if cat.contains("Composite")
                                                            || cat.contains("Layer")
                                                            || cat.contains("Mask")
                                                            || cat.contains("Matte")
                                                        {
                                                            (NodeKind::Merge, theme::ACCENT_GREEN)
                                                        } else {
                                                            (
                                                                NodeKind::Transform,
                                                                theme::ACCENT_CYAN,
                                                            )
                                                        };
                                                        if draw_fx_capsule_card(
                                                            ui,
                                                            cat,
                                                            bcol,
                                                            &format!("Insert node from {cat}"),
                                                        ) {
                                                            graph.add_node(mapped);
                                                        }
                                                    }
                                                },
                                            );
                                            ui.collapsing(
                                                egui::RichText::new(format!(
                                                    "FX Filter Families ({})",
                                                    nle_core::RESOLVE_FX_FAMILIES.len()
                                                ))
                                                .size(10.0_f32),
                                                |ui| {
                                                    for fam in nle_core::RESOLVE_FX_FAMILIES {
                                                        let (mapped, bcol) = if fam.contains("Blur")
                                                            || fam.contains("Sharpen")
                                                            || fam.contains("Texture")
                                                        {
                                                            (
                                                                NodeKind::Blur,
                                                                Color32::from_rgb(138, 122, 214),
                                                            )
                                                        } else if fam.contains("Color")
                                                            || fam.contains("Film")
                                                            || fam.contains("Light")
                                                            || fam.contains("OpenColorIO")
                                                            || fam.contains("Stylize")
                                                        {
                                                            (
                                                                NodeKind::ColorCorrect,
                                                                theme::ACCENT_AMBER,
                                                            )
                                                        } else if fam.contains("Key")
                                                            || fam.contains("Refine")
                                                            || fam.contains("Revival")
                                                        {
                                                            (NodeKind::Merge, theme::ACCENT_GREEN)
                                                        } else {
                                                            (
                                                                NodeKind::Transform,
                                                                theme::ACCENT_CYAN,
                                                            )
                                                        };
                                                        if draw_fx_capsule_card(
                                                            ui,
                                                            fam,
                                                            bcol,
                                                            &format!("Insert {fam} filter node"),
                                                        ) {
                                                            graph.add_node(mapped);
                                                        }
                                                    }
                                                },
                                            );
                                        }
                                        1 => {
                                            for tpl in [
                                                "Lower Third",
                                                "Title Reveal",
                                                "Logo Stinger",
                                                "Split Screen",
                                            ] {
                                                ui.label(
                                                    egui::RichText::new(tpl)
                                                        .size(10.5_f32)
                                                        .color(theme::TEXT_SECONDARY),
                                                );
                                            }
                                        }
                                        _ => {
                                            for lut in [
                                                "Rec.709 Linear",
                                                "LogC to Rec.709",
                                                "Film Print 2383",
                                            ] {
                                                ui.label(
                                                    egui::RichText::new(lut)
                                                        .size(10.5_f32)
                                                        .color(theme::TEXT_SECONDARY),
                                                );
                                            }
                                        }
                                    }
                                });
                        });
                },
            );

            draw_v_splitter(ui, avail.y, |dx| {
                state.fx_ratio =
                    (state.fx_ratio + dx / avail.x.max(1.0_f32)).clamp(0.10_f32, 0.30_f32);
            });
        }

        // Center: Dual Viewers + Splitter + Frame Ruler/Toolbar + Nodes Canvas
        ui.allocate_ui_with_layout(
            Vec2::new(center_w, avail.y),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                let vw = (center_w - 6.0_f32) * 0.5_f32;
                let frame_idx = snap.project.timeline.playhead_frame;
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
                            egui::StrokeKind::Inside,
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
                            egui::Align2::LEFT_TOP,
                            title,
                            egui::FontId::monospace(9.5_f32),
                            theme::TEXT_MUTED,
                        );
                        if idx == 0 {
                            p.text(
                                Pos2::new(r.left() + 8.0_f32, r.bottom() - 6.0_f32),
                                egui::Align2::LEFT_BOTTOM,
                                &eval_status,
                                egui::FontId::monospace(9.0_f32),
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
                        (state.viewer_ratio + dy / avail.y.max(1.0_f32)).clamp(0.25_f32, 0.70_f32);
                });

                ui.horizontal(|ui| {
                    if ui
                        .small_button("|<")
                        .on_hover_text("Composition Start")
                        .clicked()
                    {
                        engine.apply_action(Action::JumpBoundary { to_end: false });
                    }
                    if ui
                        .small_button(if snap.playing { "||" } else { ">" })
                        .on_hover_text("Play / Pause (Space)")
                        .clicked()
                    {
                        engine.apply_action(Action::TogglePlayPause);
                    }
                    if ui
                        .small_button(">|")
                        .on_hover_text("Composition End")
                        .clicked()
                    {
                        engine.apply_action(Action::JumpBoundary { to_end: true });
                    }
                    ui.label(
                        egui::RichText::new(format!(
                            "Frame {}",
                            snap.project.timeline.playhead_frame
                        ))
                        .monospace()
                        .size(10.0_f32)
                        .color(theme::TEXT_SECONDARY),
                    );
                    ui.separator();
                    if ui
                        .small_button("+ Merge")
                        .on_hover_text("Insert Merge node")
                        .clicked()
                    {
                        graph.add_node(NodeKind::Merge);
                    }
                    if ui
                        .small_button("+ Blur")
                        .on_hover_text("Insert Blur node")
                        .clicked()
                    {
                        graph.add_node(NodeKind::Blur);
                    }
                    if ui
                        .small_button("Bypass")
                        .on_hover_text("Toggle bypass on selected node")
                        .clicked()
                    {
                        graph.toggle_bypass_selected();
                    }
                    if ui
                        .small_button("Delete")
                        .on_hover_text("Delete selected node (MediaIn/Out protected)")
                        .clicked()
                    {
                        graph.delete_selected();
                    }
                });
                ui.label(
                    egui::RichText::new("Nodes")
                        .strong()
                        .size(10.5_f32)
                        .color(theme::TEXT_SECONDARY),
                );
                nodes::draw_node_graph(ui, graph, "fusion_flow", Vec2::new(center_w, flow_h));
            },
        );

        // Right: Inspector (Tools | Modifiers)
        if state.show_inspector {
            draw_v_splitter(ui, avail.y, |dx| {
                state.insp_ratio =
                    (state.insp_ratio - dx / avail.x.max(1.0_f32)).clamp(0.14_f32, 0.34_f32);
            });
            ui.allocate_ui_with_layout(
                Vec2::new(insp_w, avail.y),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::Frame::NONE
                        .fill(theme::BG_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(insp_w - 12.0_f32, avail.y - 12.0_f32));
                            ui.horizontal(|ui| {
                                if ui
                                    .selectable_label(state.inspector_tab == 0, "Tools")
                                    .on_hover_text("Node parameters")
                                    .clicked()
                                {
                                    state.inspector_tab = 0;
                                }
                                if ui
                                    .selectable_label(state.inspector_tab == 1, "Modifiers")
                                    .on_hover_text("Node expression & animation modifiers")
                                    .clicked()
                                {
                                    state.inspector_tab = 1;
                                }
                            });
                            ui.separator();
                            if let Some(id) = graph.selected
                                && let Some(node) = graph.nodes.iter_mut().find(|n| n.id == id)
                            {
                                ui.label(
                                    egui::RichText::new("Node Name")
                                        .size(10.0_f32)
                                        .color(theme::TEXT_MUTED),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut node.name)
                                        .desired_width((insp_w - 28.0_f32).max(100.0_f32)),
                                );
                                ui.add_space(4.0_f32);
                                ui.label(
                                    egui::RichText::new(if node.bypassed {
                                        "State: Bypassed"
                                    } else {
                                        "State: Active"
                                    })
                                    .size(10.5_f32)
                                    .color(theme::TEXT_MUTED),
                                );
                                ui.add_space(4.0_f32);
                                ui.horizontal(|ui| {
                                    if ui
                                        .small_button("Toggle Bypass")
                                        .on_hover_text("Bypass or enable this node")
                                        .clicked()
                                    {
                                        node.bypassed = !node.bypassed;
                                    }
                                });
                            } else {
                                ui.label(
                                    egui::RichText::new("Select a node")
                                        .size(10.5_f32)
                                        .color(theme::TEXT_MUTED),
                                );
                            }
                        });
                },
            );
        }
    });
}

fn draw_fx_capsule_card(ui: &mut egui::Ui, label: &str, badge_color: Color32, tip: &str) -> bool {
    let w = (ui.available_width() - 4.0_f32).max(100.0_f32);
    let h = 26.0_f32;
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
        eframe::egui::StrokeKind::Inside,
    );
    // Circular colored icon badge on the left (matches studio tool cards)
    let badge_center = Pos2::new(rect.left() + 14.0_f32, rect.center().y);
    p.circle_filled(badge_center, 7.5_f32, badge_color.gamma_multiply(0.28_f32));
    p.circle_stroke(badge_center, 7.5_f32, Stroke::new(1.0_f32, badge_color));
    crate::icons::draw_badge_fx(&p, badge_center, 7.0_f32, badge_color);
    p.text(
        Pos2::new(rect.left() + 28.0_f32, rect.center().y),
        eframe::egui::Align2::LEFT_CENTER,
        label,
        eframe::egui::FontId::proportional(10.0_f32),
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
