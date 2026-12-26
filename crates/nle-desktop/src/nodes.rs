use crate::theme::{
    ACCENT_AMBER, ACCENT_BLUE, ACCENT_GREEN, ACCENT_RED, BG_PANEL_RAISED, BG_VIEWER, BORDER,
    BORDER_STRONG, TEXT_MUTED, TEXT_PRIMARY,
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
                GraphNode { id: 1, name: "MediaIn1".to_owned(), kind: NodeKind::MediaIn, pos: Pos2::new(60.0_f32, 120.0_f32), bypassed: false },
                GraphNode { id: 2, name: "Transform1".to_owned(), kind: NodeKind::Transform, pos: Pos2::new(230.0_f32, 120.0_f32), bypassed: false },
                GraphNode { id: 3, name: "ColorCorrect1".to_owned(), kind: NodeKind::ColorCorrect, pos: Pos2::new(400.0_f32, 120.0_f32), bypassed: false },
                GraphNode { id: 4, name: "Merge1".to_owned(), kind: NodeKind::Merge, pos: Pos2::new(570.0_f32, 120.0_f32), bypassed: false },
                GraphNode { id: 5, name: "MediaOut1".to_owned(), kind: NodeKind::MediaOut, pos: Pos2::new(740.0_f32, 120.0_f32), bypassed: false },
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
                GraphNode { id: 1, name: "In".to_owned(), kind: NodeKind::MediaIn, pos: Pos2::new(24.0_f32, 64.0_f32), bypassed: false },
                GraphNode { id: 2, name: "01 Balance".to_owned(), kind: NodeKind::ColorCorrect, pos: Pos2::new(150.0_f32, 64.0_f32), bypassed: false },
                GraphNode { id: 3, name: "02 Look".to_owned(), kind: NodeKind::ColorCorrect, pos: Pos2::new(280.0_f32, 64.0_f32), bypassed: false },
                GraphNode { id: 4, name: "Out".to_owned(), kind: NodeKind::MediaOut, pos: Pos2::new(410.0_f32, 64.0_f32), bypassed: false },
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
        if self.nodes.iter().any(|n| n.id == id && matches!(n.kind, NodeKind::MediaIn | NodeKind::MediaOut)) {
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

    painter.rect_filled(rect, CornerRadius::same(2), BG_VIEWER);
    painter.rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0_f32, BORDER), StrokeKind::Inside);

    // Subtle studio dot grid
    let step = 28.0_f32;
    let mut gx = rect.left() + step;
    while gx < rect.right() {
        let mut gy = rect.top() + step;
        while gy < rect.bottom() {
            painter.circle_filled(Pos2::new(gx, gy), 0.9_f32, Color32::from_rgb(34, 34, 40));
            gy += step;
        }
        gx += step;
    }

    let node_w = 104.0_f32;
    let node_h = 38.0_f32;

    // Draw Bezier links first
    for link in &graph.links {
        let from = graph.nodes.iter().find(|n| n.id == link.from);
        let to = graph.nodes.iter().find(|n| n.id == link.to);
        if let (Some(a), Some(b)) = (from, to) {
            let p0 = Pos2::new(rect.left() + a.pos.x + node_w, rect.top() + a.pos.y + node_h * 0.5_f32);
            let p3 = Pos2::new(rect.left() + b.pos.x, rect.top() + b.pos.y + node_h * 0.5_f32);
            let dx = ((p3.x - p0.x).abs() * 0.45_f32).max(24.0_f32);
            let p1 = Pos2::new(p0.x + dx, p0.y);
            let p2 = Pos2::new(p3.x - dx, p3.y);
            let curve = egui::epaint::CubicBezierShape::from_points_stroke(
                [p0, p1, p2, p3],
                false,
                Color32::TRANSPARENT,
                Stroke::new(1.8_f32, if a.bypassed { BORDER_STRONG } else { ACCENT_BLUE }),
            );
            painter.add(curve);
        }
    }

    // Draw draggable nodes
    let mut clicked_id: Option<u64> = None;
    let mut dragged_delta: Option<(u64, Vec2)> = None;

    for node in &graph.nodes {
        let n_rect = Rect::from_min_size(
            Pos2::new(rect.left() + node.pos.x, rect.top() + node.pos.y),
            Vec2::new(node_w, node_h),
        );
        let fill = if node.bypassed {
            Color32::from_rgb(26, 26, 30)
        } else {
            BG_PANEL_RAISED
        };
        painter.rect_filled(n_rect, CornerRadius::same(3), fill);

        // Top accent bar per node kind
        let bar_rect = Rect::from_min_size(n_rect.left_top(), Vec2::new(node_w, 4.0_f32));
        let bar_col = if node.bypassed { BORDER_STRONG } else { node.kind.accent() };
        painter.rect_filled(bar_rect, CornerRadius::same(2), bar_col);

        let selected = graph.selected == Some(node.id);
        let border = if selected {
            Stroke::new(1.6_f32, ACCENT_AMBER)
        } else {
            Stroke::new(1.0_f32, BORDER_STRONG)
        };
        painter.rect_stroke(n_rect, CornerRadius::same(3), border, StrokeKind::Inside);

        // Input/Output port dots
        painter.circle_filled(Pos2::new(n_rect.left(), n_rect.center().y), 3.0_f32, ACCENT_BLUE);
        painter.circle_filled(Pos2::new(n_rect.right(), n_rect.center().y), 3.0_f32, ACCENT_GREEN);

        painter.text(
            Pos2::new(n_rect.center().x, n_rect.center().y + 2.0_f32),
            Align2::CENTER_CENTER,
            if node.bypassed { format!("{} (OFF)", node.name) } else { node.name.clone() },
            FontId::proportional(10.5_f32),
            if node.bypassed { TEXT_MUTED } else { TEXT_PRIMARY },
        );

        let resp = ui.interact(n_rect, ui.id().with((id_salt, node.id)), Sense::click_and_drag());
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
        node.pos.x = (node.pos.x + delta.x).clamp(6.0_f32, (rect.width() - node_w - 6.0_f32).max(6.0_f32));
        node.pos.y = (node.pos.y + delta.y).clamp(6.0_f32, (rect.height() - node_h - 6.0_f32).max(6.0_f32));
    }
}
