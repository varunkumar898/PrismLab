use crate::theme::{
    ACCENT_AMBER, ACCENT_BLUE, ACCENT_GREEN, ACCENT_RED, BORDER, BORDER_STRONG, TEXT_MUTED,
    TEXT_PRIMARY,
};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2,
};
use nle_core::{ExecGraph, ExecLink, ExecNode, GraphNodeKind, NodeParams};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    MediaIn,
    Transform,
    ColorCorrect,
    Blur,
    Merge,
    MediaOut,
}

impl NodeKind {
    pub const fn accent(self) -> Color32 {
        match self {
            Self::MediaIn | Self::MediaOut => ACCENT_GREEN,
            Self::Transform | Self::Merge => ACCENT_BLUE,
            Self::ColorCorrect => ACCENT_AMBER,
            Self::Blur => ACCENT_RED,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::MediaIn => "MediaIn",
            Self::Transform => "Transform",
            Self::ColorCorrect => "Color",
            Self::Blur => "Blur",
            Self::Merge => "Merge",
            Self::MediaOut => "MediaOut",
        }
    }
}

#[derive(Debug, Clone)]
pub struct GraphNode {
    pub id: u64,
    pub name: String,
    pub kind: NodeKind,
    pub pos: Pos2,
    pub bypassed: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct NodeLink {
    pub from: u64,
    pub to: u64,
}

#[derive(Debug)]
pub struct NodeGraph {
    pub nodes: Vec<GraphNode>,
    pub links: Vec<NodeLink>,
    pub selected: Option<u64>,
    next_id: u64,
}

impl NodeGraph {
    pub fn fusion_default() -> Self {
        Self {
            nodes: vec![
                GraphNode {
                    id: 1,
                    name: "MediaIn1".to_owned(),
                    kind: NodeKind::MediaIn,
                    pos: Pos2::new(60.0_f32, 120.0_f32),
                    bypassed: false,
                },
                GraphNode {
                    id: 2,
                    name: "Transform1".to_owned(),
                    kind: NodeKind::Transform,
                    pos: Pos2::new(230.0_f32, 120.0_f32),
                    bypassed: false,
                },
                GraphNode {
                    id: 3,
                    name: "ColorCorrect1".to_owned(),
                    kind: NodeKind::ColorCorrect,
                    pos: Pos2::new(400.0_f32, 120.0_f32),
                    bypassed: false,
                },
                GraphNode {
                    id: 4,
                    name: "Merge1".to_owned(),
                    kind: NodeKind::Merge,
                    pos: Pos2::new(570.0_f32, 120.0_f32),
                    bypassed: false,
                },
                GraphNode {
                    id: 5,
                    name: "MediaOut1".to_owned(),
                    kind: NodeKind::MediaOut,
                    pos: Pos2::new(740.0_f32, 120.0_f32),
                    bypassed: false,
                },
            ],
            links: vec![
                NodeLink { from: 1, to: 2 },
                NodeLink { from: 2, to: 3 },
                NodeLink { from: 3, to: 4 },
                NodeLink { from: 4, to: 5 },
            ],
            selected: Some(3),
            next_id: 6,
        }
    }

    pub fn color_default() -> Self {
        Self {
            nodes: vec![
                GraphNode {
                    id: 1,
                    name: "In".to_owned(),
                    kind: NodeKind::MediaIn,
                    pos: Pos2::new(24.0_f32, 64.0_f32),
                    bypassed: false,
                },
                GraphNode {
                    id: 2,
                    name: "01 Balance".to_owned(),
                    kind: NodeKind::ColorCorrect,
                    pos: Pos2::new(150.0_f32, 64.0_f32),
                    bypassed: false,
                },
                GraphNode {
                    id: 3,
                    name: "02 Look".to_owned(),
                    kind: NodeKind::ColorCorrect,
                    pos: Pos2::new(280.0_f32, 64.0_f32),
                    bypassed: false,
                },
                GraphNode {
                    id: 4,
                    name: "Out".to_owned(),
                    kind: NodeKind::MediaOut,
                    pos: Pos2::new(410.0_f32, 64.0_f32),
                    bypassed: false,
                },
            ],
            links: vec![
                NodeLink { from: 1, to: 2 },
                NodeLink { from: 2, to: 3 },
                NodeLink { from: 3, to: 4 },
            ],
            selected: Some(2),
            next_id: 5,
        }
    }

    pub fn add_node(&mut self, kind: NodeKind) {
        let id = self.next_id;
        self.next_id += 1;
        let offset_x = 120.0_f32 + ((id % 5) as f32) * 52.0_f32;
        let offset_y = 60.0_f32 + ((id % 3) as f32) * 58.0_f32;
        let name = format!("{}{id}", kind.label());
        let prev_selected = self.selected;
        self.nodes.push(GraphNode {
            id,
            name,
            kind,
            pos: Pos2::new(offset_x, offset_y),
            bypassed: false,
        });
        if let Some(prev) = prev_selected {
            self.links.push(NodeLink { from: prev, to: id });
        }
        self.selected = Some(id);
    }

    pub fn toggle_bypass_selected(&mut self) {
        if let Some(id) = self.selected
            && let Some(node) = self.nodes.iter_mut().find(|n| n.id == id)
        {
            node.bypassed = !node.bypassed;
        }
    }

    pub fn delete_selected(&mut self) {
        let Some(id) = self.selected else {
            return;
        };
        if self
            .nodes
            .iter()
            .any(|n| n.id == id && matches!(n.kind, NodeKind::MediaIn | NodeKind::MediaOut))
        {
            return;
        }
        self.nodes.retain(|n| n.id != id);
        self.links.retain(|l| l.from != id && l.to != id);
        self.selected = self.nodes.first().map(|n| n.id);
    }

    /// Converts the UI graph into the executable `nle-core` graph (topological order, cycle
    /// detection, frame-evaluated parameters and bypass are all enforced by [`ExecGraph`]).
    #[must_use]
    pub fn to_exec_graph(&self) -> ExecGraph {
        let exec_nodes = self
            .nodes
            .iter()
            .map(|node| {
                let kind = match node.kind {
                    NodeKind::MediaIn => GraphNodeKind::MediaIn,
                    NodeKind::Transform => GraphNodeKind::Transform,
                    NodeKind::ColorCorrect => GraphNodeKind::ColorCorrect,
                    NodeKind::Blur => GraphNodeKind::Blur,
                    NodeKind::Merge => GraphNodeKind::Merge,
                    NodeKind::MediaOut => GraphNodeKind::MediaOut,
                };
                let mut exec = ExecNode::new(node.id, node.name.clone(), kind);
                exec.bypassed = node.bypassed;
                exec.params = NodeParams::default();
                exec
            })
            .collect();
        let exec_links = self
            .links
            .iter()
            .map(|link| ExecLink {
                from: link.from,
                to: link.to,
            })
            .collect();
        ExecGraph {
            nodes: exec_nodes,
            links: exec_links,
        }
    }

    /// Cheap structural hash used by pages to cache graph evaluation results.
    #[must_use]
    pub fn fingerprint(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.selected.hash(&mut hasher);
        for node in &self.nodes {
            node.id.hash(&mut hasher);
            node.name.hash(&mut hasher);
            (node.kind as u8).hash(&mut hasher);
            node.bypassed.hash(&mut hasher);
            node.pos.x.to_bits().hash(&mut hasher);
            node.pos.y.to_bits().hash(&mut hasher);
        }
        for link in &self.links {
            link.from.hash(&mut hasher);
            link.to.hash(&mut hasher);
        }
        hasher.finish()
    }
}

pub fn draw_node_graph(ui: &mut Ui, graph: &mut NodeGraph, id_salt: &str, size: Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, CornerRadius::same(2), Color32::from_rgb(20, 21, 24));
    painter.rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(1.0_f32, BORDER),
        StrokeKind::Inside,
    );

    // Subtle blueprint line grid (minor 24px, major 120px)
    let step = 24.0_f32;
    let minor = Stroke::new(1.0_f32, Color32::from_rgb(26, 27, 31));
    let major = Stroke::new(1.0_f32, Color32::from_rgb(34, 36, 42));
    let mut gx = rect.left() + step;
    let mut idx = 1_usize;
    while gx < rect.right() {
        let s = if idx % 5 == 0 { major } else { minor };
        painter.line_segment([Pos2::new(gx, rect.top()), Pos2::new(gx, rect.bottom())], s);
        gx += step;
        idx += 1;
    }
    let mut gy = rect.top() + step;
    let mut idy = 1_usize;
    while gy < rect.bottom() {
        let s = if idy % 5 == 0 { major } else { minor };
        painter.line_segment([Pos2::new(rect.left(), gy), Pos2::new(rect.right(), gy)], s);
        gy += step;
        idy += 1;
    }

    let node_w = 108.0_f32;
    let node_h = 26.0_f32;
    let wire_yellow = Color32::from_rgb(232, 206, 54);

    // Draw Bezier links first with subtle shadow
    for link in &graph.links {
        let from = graph.nodes.iter().find(|n| n.id == link.from);
        let to = graph.nodes.iter().find(|n| n.id == link.to);
        if let (Some(a), Some(b)) = (from, to) {
            let p0 = Pos2::new(
                rect.left() + a.pos.x + node_w,
                rect.top() + a.pos.y + node_h * 0.5_f32,
            );
            let p3 = Pos2::new(
                rect.left() + b.pos.x,
                rect.top() + b.pos.y + node_h * 0.5_f32,
            );
            let dx = ((p3.x - p0.x).abs() * 0.42_f32).max(20.0_f32);
            let p1 = Pos2::new(p0.x + dx, p0.y);
            let p2 = Pos2::new(p3.x - dx, p3.y);
            let shadow = egui::epaint::CubicBezierShape::from_points_stroke(
                [
                    Pos2::new(p0.x, p0.y + 1.5_f32),
                    Pos2::new(p1.x, p1.y + 1.5_f32),
                    Pos2::new(p2.x, p2.y + 1.5_f32),
                    Pos2::new(p3.x, p3.y + 1.5_f32),
                ],
                false,
                Color32::TRANSPARENT,
                Stroke::new(3.0_f32, Color32::from_rgba_unmultiplied(0, 0, 0, 120)),
            );
            painter.add(shadow);
            let curve = egui::epaint::CubicBezierShape::from_points_stroke(
                [p0, p1, p2, p3],
                false,
                Color32::TRANSPARENT,
                Stroke::new(
                    1.8_f32,
                    if a.bypassed {
                        BORDER_STRONG
                    } else {
                        wire_yellow
                    },
                ),
            );
            painter.add(curve);
        }
    }

    // Draw compact rounded draggable node pills
    let mut clicked_id: Option<u64> = None;
    let mut dragged_delta: Option<(u64, Vec2)> = None;

    for node in &graph.nodes {
        let n_rect = Rect::from_min_size(
            Pos2::new(rect.left() + node.pos.x, rect.top() + node.pos.y),
            Vec2::new(node_w, node_h),
        );
        // Drop shadow for crisp panel depth
        let sh_rect = n_rect.translate(Vec2::new(0.0_f32, 2.0_f32));
        painter.rect_filled(
            sh_rect,
            CornerRadius::same(4),
            Color32::from_rgba_unmultiplied(0, 0, 0, 110),
        );

        let fill = if node.bypassed {
            Color32::from_rgb(24, 24, 28)
        } else {
            Color32::from_rgb(38, 40, 46)
        };
        painter.rect_filled(n_rect, CornerRadius::same(3), fill);

        // Subtle left kind accent bar
        let bar_rect = Rect::from_min_size(
            Pos2::new(n_rect.left() + 1.0_f32, n_rect.top() + 3.0_f32),
            Vec2::new(3.0_f32, node_h - 6.0_f32),
        );
        let bar_col = if node.bypassed {
            BORDER_STRONG
        } else {
            node.kind.accent()
        };
        painter.rect_filled(bar_rect, CornerRadius::same(1), bar_col);

        let selected = graph.selected == Some(node.id);
        let border = if selected {
            Stroke::new(1.5_f32, ACCENT_RED)
        } else {
            Stroke::new(1.0_f32, Color32::from_rgb(66, 68, 76))
        };
        painter.rect_stroke(n_rect, CornerRadius::same(3), border, StrokeKind::Inside);

        // Input triangle (cyan) & Output square (light slate)
        let in_pt = Pos2::new(n_rect.left() - 1.0_f32, n_rect.center().y);
        painter.add(egui::Shape::convex_polygon(
            vec![
                Pos2::new(in_pt.x - 4.0_f32, in_pt.y - 3.5_f32),
                Pos2::new(in_pt.x + 2.5_f32, in_pt.y),
                Pos2::new(in_pt.x - 4.0_f32, in_pt.y + 3.5_f32),
            ],
            Color32::from_rgb(76, 178, 224),
            Stroke::NONE,
        ));
        painter.rect_filled(
            Rect::from_center_size(
                Pos2::new(n_rect.right() + 1.0_f32, n_rect.center().y),
                Vec2::splat(6.0_f32),
            ),
            CornerRadius::same(1),
            Color32::from_rgb(176, 180, 190),
        );

        painter.text(
            Pos2::new(n_rect.center().x + 2.0_f32, n_rect.center().y),
            Align2::CENTER_CENTER,
            if node.bypassed {
                format!("{} (OFF)", node.name)
            } else {
                node.name.clone()
            },
            FontId::proportional(10.0_f32),
            if node.bypassed {
                TEXT_MUTED
            } else {
                TEXT_PRIMARY
            },
        );

        let resp = ui.interact(
            n_rect,
            ui.id().with((id_salt, node.id)),
            Sense::click_and_drag(),
        );
        if resp.clicked() {
            clicked_id = Some(node.id);
        }
        if resp.dragged() {
            dragged_delta = Some((node.id, resp.drag_delta()));
        }
    }

    if let Some(id) = clicked_id {
        graph.selected = Some(id);
    }
    if let Some((id, delta)) = dragged_delta
        && let Some(node) = graph.nodes.iter_mut().find(|n| n.id == id)
    {
        node.pos.x =
            (node.pos.x + delta.x).clamp(6.0_f32, (rect.width() - node_w - 6.0_f32).max(6.0_f32));
        node.pos.y =
            (node.pos.y + delta.y).clamp(6.0_f32, (rect.height() - node_h - 6.0_f32).max(6.0_f32));
    }
}
