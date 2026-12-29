//! Executable image-processing node graph: deterministic topological ordering, cycle detection,
//! frame-evaluated animated parameters, bypass, and real RGBA frame evaluation.

use crate::color::{RgbaImage, apply_grade_rgba};
use crate::model::ColorGrade;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphNodeKind {
    MediaIn,
    Transform,
    ColorCorrect,
    Blur,
    Merge,
    MediaOut,
}

/// Complete catalog of video FX filter families.
pub const RESOLVE_FX_FAMILIES: [&str; 19] = [
    "Blur",
    "Color",
    "False Color (Camera)",
    "False Color (Thermal)",
    "Film Emulation",
    "Generate",
    "Key",
    "Light",
    "OpenColorIO",
    "Overview",
    "Refine",
    "Revival",
    "Sharpen",
    "Stylize",
    "Temporal",
    "Texture",
    "Transform",
    "Transform (Interactive Canvas)",
    "Warp",
];

/// Complete catalog of node compositor categories.
pub const FUSION_NODE_CATEGORIES: [&str; 25] = [
    "Blur Nodes",
    "Color Nodes",
    "Common Settings (Deep Pixel)",
    "Composite Nodes",
    "Deep Image Nodes",
    "Deep Pixel Nodes",
    "Effect Nodes",
    "Film Nodes",
    "Filter Nodes",
    "Flow Nodes",
    "Generator Nodes",
    "Krokodove Nodes",
    "LUT Nodes",
    "Layer Nodes",
    "Mask Nodes",
    "Matte Nodes",
    "Metadata Nodes",
    "Particle Nodes",
    "Position Nodes",
    "Shape Nodes",
    "Stereo Nodes",
    "Tracking Nodes",
    "Transform Nodes",
    "USD Nodes",
    "Warp Nodes",
];

/// Animated scalar parameter: a static value or piecewise-linear keyframes `(frame, value)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Param {
    pub value: f32,
    #[serde(default)]
    pub keyframes: Vec<(i64, f32)>,
}

impl Param {
    #[must_use]
    pub const fn constant(value: f32) -> Self {
        Self {
            value,
            keyframes: Vec::new(),
        }
    }

    /// Evaluates at `frame`: clamps to endpoints, linearly interpolates between surrounding keys.
    #[must_use]
    pub fn eval(&self, frame: i64) -> f32 {
        if self.keyframes.is_empty() {
            return self.value;
        }
        let mut keys: Vec<(i64, f32)> = self.keyframes.clone();
        keys.sort_by_key(|(f, _)| *f);
        if frame <= keys[0].0 {
            return keys[0].1;
        }
        let Some(&(last_f, last_v)) = keys.last() else {
            return self.value;
        };
        if frame >= last_f {
            return last_v;
        }
        for pair in keys.windows(2) {
            let (f0, v0) = pair[0];
            let (f1, v1) = pair[1];
            if frame >= f0 && frame <= f1 {
                if f1 == f0 {
                    return v1;
                }
                let t = (frame - f0) as f32 / (f1 - f0) as f32;
                return v0 + (v1 - v0) * t;
            }
        }
        self.value
    }
}

/// Per-node parameters. Unused fields are ignored by node kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeParams {
    pub color: ColorGrade,
    pub opacity: Param,
    pub tx: Param,
    pub ty: Param,
    pub scale: Param,
    pub blur_radius: u32,
}

impl Default for NodeParams {
    fn default() -> Self {
        Self {
            color: ColorGrade::default(),
            opacity: Param::constant(1.0),
            tx: Param::constant(0.0),
            ty: Param::constant(0.0),
            scale: Param::constant(1.0),
            blur_radius: 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecNode {
    pub id: u64,
    pub name: String,
    pub kind: GraphNodeKind,
    pub bypassed: bool,
    pub params: NodeParams,
}

impl ExecNode {
    #[must_use]
    pub fn new(id: u64, name: impl Into<String>, kind: GraphNodeKind) -> Self {
        Self {
            id,
            name: name.into(),
            kind,
            bypassed: false,
            params: NodeParams::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecLink {
    pub from: u64,
    pub to: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphError {
    EmptyGraph,
    DuplicateNode(u64),
    MissingNode(u64),
    Cycle(Vec<u64>),
    InvalidParameter(String),
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyGraph => write!(f, "node graph is empty"),
            Self::DuplicateNode(id) => write!(f, "duplicate node id {id}"),
            Self::MissingNode(id) => write!(f, "link references missing node {id}"),
            Self::Cycle(ids) => write!(f, "node graph contains a cycle: {ids:?}"),
            Self::InvalidParameter(msg) => write!(f, "invalid node parameter: {msg}"),
        }
    }
}

impl std::error::Error for GraphError {}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ExecGraph {
    pub nodes: Vec<ExecNode>,
    pub links: Vec<ExecLink>,
}

impl ExecGraph {
    /// Validates endpoints/duplicates and returns a deterministic Kahn topological order.
    /// Nodes with in-degree zero are visited in ascending node-id order; cycles are reported.
    pub fn topological_order(&self) -> Result<Vec<u64>, GraphError> {
        if self.nodes.is_empty() {
            return Err(GraphError::EmptyGraph);
        }
        let mut ids = BTreeSet::new();
        for node in &self.nodes {
            if !ids.insert(node.id) {
                return Err(GraphError::DuplicateNode(node.id));
            }
        }
        let mut indegree: BTreeMap<u64, usize> = ids.iter().map(|&id| (id, 0)).collect();
        let mut adjacency: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for link in &self.links {
            if !ids.contains(&link.from) {
                return Err(GraphError::MissingNode(link.from));
            }
            if !ids.contains(&link.to) {
                return Err(GraphError::MissingNode(link.to));
            }
            if link.from == link.to {
                return Err(GraphError::Cycle(vec![link.from]));
            }
            adjacency.entry(link.from).or_default().push(link.to);
            if let Some(deg) = indegree.get_mut(&link.to) {
                *deg += 1;
            }
        }
        let mut ready: VecDeque<u64> = indegree
            .iter()
            .filter_map(|(&id, &deg)| (deg == 0).then_some(id))
            .collect();
        let mut order = Vec::with_capacity(self.nodes.len());
        while let Some(id) = ready.pop_front() {
            order.push(id);
            if let Some(next) = adjacency.get(&id) {
                let mut sorted = next.clone();
                sorted.sort_unstable();
                for to in sorted {
                    if let Some(deg) = indegree.get_mut(&to) {
                        *deg = deg.saturating_sub(1);
                        if *deg == 0 {
                            ready.push_back(to);
                        }
                    }
                }
            }
        }
        if order.len() != self.nodes.len() {
            let cyclic: Vec<u64> = indegree
                .iter()
                .filter_map(|(&id, &deg)| (deg > 0).then_some(id))
                .collect();
            return Err(GraphError::Cycle(cyclic));
        }
        Ok(order)
    }

    /// Evaluates the graph at `frame` on a real RGBA input image.
    pub fn evaluate(&self, input: &RgbaImage, frame: i64) -> Result<RgbaImage, GraphError> {
        let order = self.topological_order()?;
        let mut by_id: BTreeMap<u64, &ExecNode> = BTreeMap::new();
        for node in &self.nodes {
            by_id.insert(node.id, node);
        }
        let mut incoming: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for link in &self.links {
            incoming.entry(link.to).or_default().push(link.from);
        }
        let mut outputs: BTreeMap<u64, RgbaImage> = BTreeMap::new();
        let mut last_output: Option<u64> = None;
        for id in &order {
            let id = *id;
            let Some(node) = by_id.get(&id).copied() else {
                continue;
            };
            let upstream: Option<&RgbaImage> = incoming
                .get(&id)
                .and_then(|srcs| srcs.iter().filter_map(|src| outputs.get(src)).next());
            let result = match node.kind {
                GraphNodeKind::MediaIn => input.clone(),
                GraphNodeKind::MediaOut => upstream.unwrap_or(input).clone(),
                _ => {
                    let base = upstream.unwrap_or(input);
                    if node.bypassed {
                        base.clone()
                    } else {
                        evaluate_effect(node, base, input, frame)?
                    }
                }
            };
            if node.kind == GraphNodeKind::MediaOut && last_output.is_none() {
                last_output = Some(id);
            }
            outputs.insert(id, result);
        }
        let output_id = last_output.or_else(|| order.last().copied());
        output_id
            .and_then(|id| outputs.remove(&id))
            .ok_or(GraphError::EmptyGraph)
    }
}

fn validate_finite(value: f32, name: &str) -> Result<f32, GraphError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(GraphError::InvalidParameter(format!(
            "{name} must be finite"
        )))
    }
}

fn evaluate_effect(
    node: &ExecNode,
    base: &RgbaImage,
    original: &RgbaImage,
    frame: i64,
) -> Result<RgbaImage, GraphError> {
    match node.kind {
        GraphNodeKind::ColorCorrect => Ok(apply_grade_rgba(base, &node.params.color)),
        GraphNodeKind::Transform => {
            let scale = validate_finite(node.params.scale.eval(frame), "scale")?;
            if scale <= 0.000_1 {
                return Err(GraphError::InvalidParameter("scale must be > 0".to_owned()));
            }
            let tx = validate_finite(node.params.tx.eval(frame), "tx")?;
            let ty = validate_finite(node.params.ty.eval(frame), "ty")?;
            Ok(transform_image(base, tx, ty, scale))
        }
        GraphNodeKind::Blur => Ok(blur_image(base, node.params.blur_radius)),
        GraphNodeKind::Merge => {
            let opacity =
                validate_finite(node.params.opacity.eval(frame), "opacity")?.clamp(0.0, 1.0);
            Ok(merge_over(base, original, opacity))
        }
        GraphNodeKind::MediaIn | GraphNodeKind::MediaOut => Ok(base.clone()),
    }
}

/// Translates (pixels) and scales around the image center with bilinear sampling.
#[must_use]
pub fn transform_image(src: &RgbaImage, tx: f32, ty: f32, scale: f32) -> RgbaImage {
    let w = src.width;
    let h = src.height;
    if w == 0 || h == 0 || scale <= 0.0 {
        return RgbaImage::new(w, h, [0, 0, 0, 0]);
    }
    let mut out = RgbaImage::new(w, h, [0, 0, 0, 0]);
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    for y in 0..h {
        for x in 0..w {
            // Inverse mapping from destination pixel to source pixel.
            let dx = x as f32 + 0.5 - cx - tx;
            let dy = y as f32 + 0.5 - cy - ty;
            let sx = dx / scale + cx;
            let sy = dy / scale + cy;
            let u = sx / w as f32;
            let v = sy / h as f32;
            let px = if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
                src.sample_bilinear(u.clamp(0.000_1, 0.999_9), v.clamp(0.000_1, 0.999_9))
            } else {
                [0, 0, 0, 0]
            };
            out.set_pixel(x, y, px);
        }
    }
    out
}

/// Three-pass separable box blur approximating a Gaussian; radius is clamped to 1..=64.
#[must_use]
pub fn blur_image(src: &RgbaImage, radius: u32) -> RgbaImage {
    let r = radius.min(64) as i64;
    if r == 0 || src.width == 0 || src.height == 0 {
        return src.clone();
    }
    let w = src.width as i64;
    let h = src.height as i64;
    let mut current = src.clone();
    for _ in 0..3 {
        let mut horizontal = RgbaImage::new(src.width, src.height, [0, 0, 0, 0]);
        for y in 0..h {
            for x in 0..w {
                let mut acc = [0_u32; 4];
                let mut count = 0_u32;
                for k in -r..=r {
                    let sx = (x + k).clamp(0, w - 1) as u32;
                    let p = current.pixel(sx, y as u32);
                    for c in 0..4 {
                        acc[c] += u32::from(p[c]);
                    }
                    count += 1;
                }
                horizontal.set_pixel(
                    x as u32,
                    y as u32,
                    [
                        (acc[0] / count) as u8,
                        (acc[1] / count) as u8,
                        (acc[2] / count) as u8,
                        (acc[3] / count) as u8,
                    ],
                );
            }
        }
        let mut vertical = RgbaImage::new(src.width, src.height, [0, 0, 0, 0]);
        for y in 0..h {
            for x in 0..w {
                let mut acc = [0_u32; 4];
                let mut count = 0_u32;
                for k in -r..=r {
                    let sy = (y + k).clamp(0, h - 1) as u32;
                    let p = horizontal.pixel(x as u32, sy);
                    for c in 0..4 {
                        acc[c] += u32::from(p[c]);
                    }
                    count += 1;
                }
                vertical.set_pixel(
                    x as u32,
                    y as u32,
                    [
                        (acc[0] / count) as u8,
                        (acc[1] / count) as u8,
                        (acc[2] / count) as u8,
                        (acc[3] / count) as u8,
                    ],
                );
            }
        }
        current = vertical;
    }
    current
}

/// Composites `fg` over `bg` with `opacity` (0 = background, 1 = foreground).
#[must_use]
pub fn merge_over(fg: &RgbaImage, bg: &RgbaImage, opacity: f32) -> RgbaImage {
    let w = fg.width.min(bg.width);
    let h = fg.height.min(bg.height);
    let a = opacity.clamp(0.0, 1.0);
    let mut out = RgbaImage::new(w, h, [0, 0, 0, 0]);
    for y in 0..h {
        for x in 0..w {
            let f = fg.pixel(x, y);
            let b = bg.pixel(x, y);
            let mut px = [0_u8; 4];
            for c in 0..4 {
                px[c] = (f32::from(f[c]) * a + f32::from(b[c]) * (1.0 - a))
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
            out.set_pixel(x, y, px);
        }
    }
    out
}
