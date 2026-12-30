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

/// Core effect families covered by [`FX_REGISTRY`].
pub const FX_CORE_FAMILIES: [&str; 10] = [
    "Blur",
    "Color",
    "Sharpen",
    "Stylize",
    "Transform",
    "Warp",
    "Light",
    "Generate",
    "Key",
    "Texture",
];

/// Specification for a single numeric effect parameter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FxParamSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub default: f32,
    pub min: f32,
    pub max: f32,
    pub unit: &'static str,
}

/// Clean-room descriptor for a built-in image-processing effect and its parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FxDescriptor {
    pub id: &'static str,
    pub family: &'static str,
    pub params: &'static [FxParamSpec],
}

const fn param(
    key: &'static str,
    label: &'static str,
    default: f32,
    min: f32,
    max: f32,
    unit: &'static str,
) -> FxParamSpec {
    FxParamSpec {
        key,
        label,
        default,
        min,
        max,
        unit,
    }
}

const BLEND_PARAM: FxParamSpec = param("blend", "Blend", 1.0, 0.0, 1.0, "norm");

const BOX_BLUR_PARAMS: &[FxParamSpec] = &[
    param(
        "horizontal_strength",
        "Horizontal Strength",
        0.5,
        0.0,
        1.0,
        "norm",
    ),
    param(
        "vertical_strength",
        "Vertical Strength",
        0.5,
        0.0,
        1.0,
        "norm",
    ),
    param("iterations", "Number of Iterations", 2.0, 1.0, 6.0, "steps"),
    param("red_scale", "Red Channel Scale", 1.0, 0.0, 2.0, "x"),
    param("green_scale", "Green Channel Scale", 1.0, 0.0, 2.0, "x"),
    param("blue_scale", "Blue Channel Scale", 1.0, 0.0, 2.0, "x"),
    param("alpha_scale", "Alpha Channel Scale", 1.0, 0.0, 2.0, "x"),
    BLEND_PARAM,
];

const GAUSSIAN_BLUR_PARAMS: &[FxParamSpec] = &[
    param("strength", "Strength", 0.25, 0.0, 1.0, "norm"),
    param(
        "horizontal_strength",
        "Horizontal Strength",
        0.25,
        0.0,
        1.0,
        "norm",
    ),
    param(
        "vertical_strength",
        "Vertical Strength",
        0.25,
        0.0,
        1.0,
        "norm",
    ),
    param("red_scale", "Red Channel Scale", 1.0, 0.0, 2.0, "x"),
    param("green_scale", "Green Channel Scale", 1.0, 0.0, 2.0, "x"),
    param("blue_scale", "Blue Channel Scale", 1.0, 0.0, 2.0, "x"),
    param("alpha_scale", "Alpha Channel Scale", 1.0, 0.0, 2.0, "x"),
    BLEND_PARAM,
];

const DIRECTIONAL_BLUR_PARAMS: &[FxParamSpec] = &[
    param("strength", "Blur Strength", 0.25, 0.0, 1.0, "norm"),
    param("angle", "Blur Angle", 0.0, -180.0, 180.0, "deg"),
    param("red_scale", "Red Channel Scale", 1.0, 0.0, 2.0, "x"),
    param("green_scale", "Green Channel Scale", 1.0, 0.0, 2.0, "x"),
    param("blue_scale", "Blue Channel Scale", 1.0, 0.0, 2.0, "x"),
    param("alpha_scale", "Alpha Channel Scale", 1.0, 0.0, 2.0, "x"),
    BLEND_PARAM,
];

const RADIAL_BLUR_PARAMS: &[FxParamSpec] = &[
    param("strength", "Blur Strength", 0.25, 0.0, 1.0, "norm"),
    param("center_x", "Center X", 0.5, 0.0, 1.0, "norm"),
    param("center_y", "Center Y", 0.5, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const ZOOM_BLUR_PARAMS: &[FxParamSpec] = &[
    param("strength", "Blur Strength", 0.25, 0.0, 1.0, "norm"),
    param("center_x", "Center X", 0.5, 0.0, 1.0, "norm"),
    param("center_y", "Center Y", 0.5, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const MOSAIC_BLUR_PARAMS: &[FxParamSpec] = &[
    param(
        "pixel_frequency",
        "Pixel Frequency",
        40.0,
        1.0,
        200.0,
        "cells",
    ),
    param("aspect_ratio", "Cell Aspect Ratio", 1.0, 0.25, 4.0, "ratio"),
    BLEND_PARAM,
];

const LENS_BLUR_PARAMS: &[FxParamSpec] = &[
    param("blur_size", "Blur Size", 0.2, 0.0, 1.0, "norm"),
    param("blade_curvature", "Blade Curvature", 0.0, 0.0, 1.0, "norm"),
    param("rotation", "Rotation", 0.0, -180.0, 180.0, "deg"),
    param("anamorphism", "Anamorphism", 1.0, 0.25, 4.0, "ratio"),
    param("chroma_shift", "Chroma Shift", 0.0, -1.0, 1.0, "norm"),
    BLEND_PARAM,
];

const CHROMATIC_ADAPTATION_PARAMS: &[FxParamSpec] = &[
    param(
        "source_temp",
        "Source Color Temperature",
        6500.0,
        2000.0,
        15000.0,
        "K",
    ),
    param(
        "target_temp",
        "Target Color Temperature",
        6500.0,
        2000.0,
        15000.0,
        "K",
    ),
    BLEND_PARAM,
];

const COLOR_COMPRESSOR_PARAMS: &[FxParamSpec] = &[
    param("compress_hue", "Compress Hue", 0.0, 0.0, 1.0, "norm"),
    param(
        "compress_saturation",
        "Compress Saturation",
        0.0,
        0.0,
        1.0,
        "norm",
    ),
    param(
        "compress_luminance",
        "Compress Luminance",
        0.0,
        0.0,
        1.0,
        "norm",
    ),
    BLEND_PARAM,
];

const CONTRAST_POP_PARAMS: &[FxParamSpec] = &[
    param("detail_amount", "Detail Amount", 0.5, -1.0, 1.0, "norm"),
    param("fine_scale", "Fine Scale", 0.25, 0.0, 1.0, "norm"),
    param("midtone_balance", "Midtone Balance", 0.5, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const DEHAZE_PARAMS: &[FxParamSpec] = &[
    param("strength", "Dehaze Strength", 0.5, -1.0, 1.0, "norm"),
    param("black_level", "Black Level", 0.0, -1.0, 1.0, "norm"),
    param("gamma", "Gamma", 1.0, 0.25, 4.0, "norm"),
    BLEND_PARAM,
];

const DESPILL_PARAMS: &[FxParamSpec] = &[
    param("amount", "Despill Amount", 0.5, 0.0, 1.0, "norm"),
    param("hue_center", "Hue Center", 120.0, 0.0, 360.0, "deg"),
    param(
        "saturation_restore",
        "Saturation Restore",
        0.0,
        0.0,
        1.0,
        "norm",
    ),
    BLEND_PARAM,
];

const GAMUT_LIMITER_PARAMS: &[FxParamSpec] = &[
    param("limit_low", "Low Limit", 0.0, 0.0, 1.0, "norm"),
    param("limit_high", "High Limit", 1.0, 0.0, 1.0, "norm"),
    param("soft_knee", "Soft Knee", 0.1, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const INVERT_COLOR_PARAMS: &[FxParamSpec] = &[BLEND_PARAM];

const SHARPEN_PARAMS: &[FxParamSpec] = &[
    param("sharpen_amount", "Sharpen Amount", 1.8, 0.0, 5.0, "norm"),
    param(
        "fine_detail_size",
        "Fine Detail Size",
        0.05,
        0.0,
        1.0,
        "norm",
    ),
    param("fine_detail", "Fine Detail", 0.5, 0.0, 1.0, "norm"),
    param("medium_details", "Medium Details", 0.5, 0.0, 1.0, "norm"),
    param("large_details", "Large Details", 0.5, 0.0, 1.0, "norm"),
    param("sharpen_chroma", "Sharpen Chroma", 0.0, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const SHARPEN_EDGES_PARAMS: &[FxParamSpec] = &[
    param("sharpen_amount", "Sharpen Amount", 0.5, 0.0, 2.0, "norm"),
    param("sharpen_radius", "Sharpen Radius", 0.5, 0.0, 2.0, "px"),
    param("pre_denoise", "Pre Denoise", 0.2, 0.0, 1.0, "norm"),
    param(
        "edge_threshold",
        "Edge Detect Threshold",
        0.15,
        0.0,
        1.0,
        "norm",
    ),
    param(
        "edge_mask_strength",
        "Edge Mask Strength",
        1.0,
        0.0,
        2.0,
        "x",
    ),
    param("edge_blur", "Edge Blur", 0.1, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const SOFTEN_AND_SHARPEN_PARAMS: &[FxParamSpec] = &[
    param("small_texture", "Small Texture", 0.0, -1.0, 1.0, "norm"),
    param("medium_texture", "Medium Texture", -0.8, -1.0, 1.0, "norm"),
    param("large_texture", "Large Texture", -0.3, -1.0, 1.0, "norm"),
    param(
        "small_texture_size",
        "Small Texture Size",
        0.25,
        0.0,
        1.0,
        "norm",
    ),
    BLEND_PARAM,
];

const DETAIL_SHARPEN_PARAMS: &[FxParamSpec] = &[
    param("sharpen_amount", "Sharpen Amount", 0.5, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const ABSTRACTION_PARAMS: &[FxParamSpec] = &[
    param("pre_blur", "Pre Blur", 0.2, 0.0, 1.0, "norm"),
    param("strength", "Abstraction Strength", 0.5, 0.0, 1.0, "norm"),
    param("iterations", "Iterate Abstraction", 3.0, 1.0, 10.0, "steps"),
    param("quant_steps", "Quantization Steps", 8.0, 2.0, 32.0, "steps"),
    param("edge_strength", "Edge Strength", 0.5, 0.0, 1.0, "norm"),
    param(
        "edge_threshold",
        "Edge Detection Threshold",
        0.25,
        0.0,
        1.0,
        "norm",
    ),
    BLEND_PARAM,
];

const BLANKING_FILL_PARAMS: &[FxParamSpec] = &[
    param("zoom", "Zoom", 1.0, 0.5, 4.0, "x"),
    param("crop_lr", "Crop Left/Right", 0.0, 0.0, 0.5, "norm"),
    param("crop_tb", "Crop Top/Bottom", 0.0, 0.0, 0.5, "norm"),
    param("fill_blur", "Fill Blur", 0.5, 0.0, 1.0, "norm"),
    param("fade", "Fade", 0.0, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const DROP_SHADOW_PARAMS: &[FxParamSpec] = &[
    param("strength", "Shadow Strength", 0.5, 0.0, 1.0, "norm"),
    param("angle", "Drop Angle", 45.0, -180.0, 180.0, "deg"),
    param("distance", "Drop Distance", 0.02, 0.0, 0.5, "norm"),
    param("blur", "Blur", 0.3, 0.0, 1.0, "norm"),
    param("corner_radius", "Corner Radius", 0.0, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const EDGE_DETECT_PARAMS: &[FxParamSpec] = &[
    param("threshold", "Detection Threshold", 0.2, 0.0, 1.0, "norm"),
    param("width", "Edge Width", 1.0, 0.1, 5.0, "px"),
    param("brightness", "Brightness", 1.0, 0.0, 4.0, "x"),
    param("blur", "Blur", 0.0, 0.0, 1.0, "norm"),
    param("half_edge_gain", "Half-Edge Gain", 1.0, 0.0, 4.0, "x"),
    BLEND_PARAM,
];

const EMBOSS_PARAMS: &[FxParamSpec] = &[
    param("power", "Power", 0.5, 0.0, 1.0, "norm"),
    param("angle", "Angle", 45.0, -180.0, 180.0, "deg"),
    BLEND_PARAM,
];

const MIRRORS_PARAMS: &[FxParamSpec] = &[
    param("center_x", "Center X", 0.5, 0.0, 1.0, "norm"),
    param("center_y", "Center Y", 0.5, 0.0, 1.0, "norm"),
    param("angle", "Angle", 0.0, -180.0, 180.0, "deg"),
    param("sides", "Number of Sides", 4.0, 3.0, 16.0, "sides"),
    BLEND_PARAM,
];

const SCANLINES_PARAMS: &[FxParamSpec] = &[
    param(
        "line_frequency",
        "Line Frequency",
        120.0,
        10.0,
        1080.0,
        "lines",
    ),
    param("line_sharpness", "Line Sharpness", 0.5, 0.0, 1.0, "norm"),
    param("brightness", "Brightness", 1.0, 0.0, 2.0, "x"),
    param("saturation", "Saturation", 1.0, 0.0, 2.0, "x"),
    BLEND_PARAM,
];

const TILT_SHIFT_BLUR_PARAMS: &[FxParamSpec] = &[
    param("focus_position", "Focus Position", 0.5, 0.0, 1.0, "norm"),
    param("focus_width", "Focus Width", 0.25, 0.0, 1.0, "norm"),
    param("blur_strength", "Blur Strength", 0.35, 0.0, 1.0, "norm"),
    param("angle", "Angle", 0.0, -180.0, 180.0, "deg"),
    BLEND_PARAM,
];

const TRANSFORM_FX_PARAMS: &[FxParamSpec] = &[
    param("position_x", "Position X", 0.0, -10.0, 10.0, "norm"),
    param("position_y", "Position Y", 0.0, -10.0, 10.0, "norm"),
    param("zoom", "Zoom", 1.0, 0.05, 16.0, "x"),
    param("rotate", "Rotate", 0.0, -360.0, 360.0, "deg"),
    param("width", "Width", 1.0, 0.1, 4.0, "x"),
    param("height", "Height", 1.0, 0.1, 4.0, "x"),
    param("pitch", "Pitch", 0.0, -1.5, 1.5, "rad"),
    param("yaw", "Yaw", 0.0, -1.5, 1.5, "rad"),
    param("edge_softness", "Edge Softness", 0.0, 0.0, 1.0, "norm"),
    param("edge_rounding", "Edge Rounding", 0.0, 0.0, 1.0, "norm"),
    param("motion_blur", "Motion Blur", 0.0, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const PICTURE_IN_PICTURE_PARAMS: &[FxParamSpec] = &[
    param("position_x", "Position X", 0.25, -1.0, 1.0, "norm"),
    param("position_y", "Position Y", 0.25, -1.0, 1.0, "norm"),
    param("zoom", "Zoom", 0.35, 0.05, 2.0, "x"),
    param("rotate", "Rotate", 0.0, -180.0, 180.0, "deg"),
    param("border_width", "Border Width", 0.0, 0.0, 0.1, "norm"),
    param("drop_shadow", "Drop Shadow", 0.0, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const VIDEO_COLLAGE_PARAMS: &[FxParamSpec] = &[
    param("rows", "Rows", 2.0, 1.0, 8.0, "count"),
    param("columns", "Columns", 2.0, 1.0, 8.0, "count"),
    param("margins", "Margins", 0.02, 0.0, 0.25, "norm"),
    param("spacing", "Spacing", 0.02, 0.0, 0.25, "norm"),
    param("corner_radius", "Corner Radius", 0.0, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const DENT_PARAMS: &[FxParamSpec] = &[
    param("center_x", "Center X", 0.5, 0.0, 1.0, "norm"),
    param("center_y", "Center Y", 0.5, 0.0, 1.0, "norm"),
    param("size", "Size", 0.5, 0.01, 2.0, "norm"),
    param("strength", "Strength", 0.0, -1.0, 1.0, "norm"),
    BLEND_PARAM,
];

const LENS_DISTORTION_PARAMS: &[FxParamSpec] = &[
    param("red_distortion", "Red Distortion", 0.0, -1.0, 1.0, "norm"),
    param(
        "green_distortion",
        "Green Distortion",
        0.0,
        -1.0,
        1.0,
        "norm",
    ),
    param("blue_distortion", "Blue Distortion", 0.0, -1.0, 1.0, "norm"),
    param("center_x", "Center X", 0.5, 0.0, 1.0, "norm"),
    param("center_y", "Center Y", 0.5, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const RIPPLES_PARAMS: &[FxParamSpec] = &[
    param("center_x", "Center X", 0.5, 0.0, 1.0, "norm"),
    param("center_y", "Center Y", 0.5, 0.0, 1.0, "norm"),
    param("amplitude", "Amplitude", 0.1, 0.0, 1.0, "norm"),
    param("frequency", "Frequency", 10.0, 1.0, 100.0, "cycles"),
    param("decay", "Decay", 0.5, 0.0, 1.0, "norm"),
    param("phase", "Phase", 0.0, -360.0, 360.0, "deg"),
    param("speed", "Animation Speed", 1.0, 0.0, 10.0, "x"),
    BLEND_PARAM,
];

const VORTEX_PARAMS: &[FxParamSpec] = &[
    param("center_x", "Center X", 0.5, 0.0, 1.0, "norm"),
    param("center_y", "Center Y", 0.5, 0.0, 1.0, "norm"),
    param("size", "Size", 0.5, 0.01, 2.0, "norm"),
    param("angle", "Angle", 0.0, -360.0, 360.0, "deg"),
    param("power", "Power", 1.0, 0.1, 5.0, "x"),
    param("swirl", "Swirl", 0.0, -1.0, 1.0, "norm"),
    BLEND_PARAM,
];

const WAVINESS_PARAMS: &[FxParamSpec] = &[
    param("amplitude", "Amplitude", 0.1, 0.0, 1.0, "norm"),
    param("frequency", "Frequency", 5.0, 0.5, 50.0, "cycles"),
    param("phase", "Phase", 0.0, -360.0, 360.0, "deg"),
    param("angle", "Angle", 0.0, -180.0, 180.0, "deg"),
    BLEND_PARAM,
];

const GLOW_PARAMS: &[FxParamSpec] = &[
    param("shine_threshold", "Shine Threshold", 0.75, 0.0, 1.0, "norm"),
    param("spread", "Spread", 0.5, 0.0, 1.0, "norm"),
    param("hv_ratio", "H/V Ratio", 1.0, 0.1, 4.0, "ratio"),
    param("gain", "Gain", 1.0, 0.0, 4.0, "x"),
    param("gamma", "Gamma", 1.0, 0.25, 4.0, "norm"),
    param("saturation", "Saturation", 1.0, 0.0, 2.0, "x"),
    param("opacity", "Opacity", 1.0, 0.0, 1.0, "norm"),
    param(
        "bright_recovery",
        "Bright Region Recovery",
        0.0,
        0.0,
        1.0,
        "norm",
    ),
    BLEND_PARAM,
];

const LIGHT_RAYS_PARAMS: &[FxParamSpec] = &[
    param("threshold", "Threshold", 0.75, 0.0, 1.0, "norm"),
    param("length", "Length", 0.5, 0.0, 1.0, "norm"),
    param("softness", "Softness", 0.5, 0.0, 1.0, "norm"),
    param("brightness", "Brightness", 1.0, 0.0, 4.0, "x"),
    param("source_x", "Source X", 0.5, -1.0, 2.0, "norm"),
    param("source_y", "Source Y", 0.5, -1.0, 2.0, "norm"),
    BLEND_PARAM,
];

const LENS_FLARE_PARAMS: &[FxParamSpec] = &[
    param("source_x", "Source X", 0.5, -1.0, 2.0, "norm"),
    param("source_y", "Source Y", 0.5, -1.0, 2.0, "norm"),
    param("brightness", "Brightness", 1.0, 0.0, 4.0, "x"),
    param("scale", "Scale", 1.0, 0.1, 4.0, "x"),
    param("anamorphism", "Anamorphism", 1.0, 0.25, 4.0, "ratio"),
    param("rotation", "Rotation", 0.0, -180.0, 180.0, "deg"),
    BLEND_PARAM,
];

const APERTURE_DIFFRACTION_PARAMS: &[FxParamSpec] = &[
    param("threshold", "Brightness Threshold", 0.8, 0.0, 1.0, "norm"),
    param("aperture_size", "Aperture Size", 0.5, 0.05, 1.0, "norm"),
    param("blade_curvature", "Blade Curvature", 0.0, 0.0, 1.0, "norm"),
    param("rotation", "Rotation", 0.0, -180.0, 180.0, "deg"),
    param("hv_ratio", "H/V Ratio", 1.0, 0.25, 4.0, "ratio"),
    param("chroma_shift", "Chroma Shift", 0.0, -1.0, 1.0, "norm"),
    param("result_gamma", "Result Gamma", 1.0, 0.25, 4.0, "norm"),
    param("result_scale", "Result Scale", 1.0, 0.1, 4.0, "x"),
    param("brightness", "Brightness", 1.0, 0.0, 4.0, "x"),
    BLEND_PARAM,
];

const COLOR_GENERATOR_PARAMS: &[FxParamSpec] = &[
    param("red", "Red", 0.5, 0.0, 1.0, "norm"),
    param("green", "Green", 0.5, 0.0, 1.0, "norm"),
    param("blue", "Blue", 0.5, 0.0, 1.0, "norm"),
    param("alpha", "Alpha", 1.0, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const COLOR_PALETTE_PARAMS: &[FxParamSpec] = &[
    param("color_count", "Number of Colors", 8.0, 8.0, 24.0, "count"),
    param(
        "shadow_threshold",
        "Shadow Threshold",
        0.33,
        0.0,
        1.0,
        "norm",
    ),
    param(
        "highlight_threshold",
        "Highlight Threshold",
        0.67,
        0.0,
        1.0,
        "norm",
    ),
    BLEND_PARAM,
];

const GRID_PARAMS: &[FxParamSpec] = &[
    param("row_cells", "Row Cells", 8.0, 1.0, 64.0, "cells"),
    param("column_cells", "Column Cells", 8.0, 1.0, 64.0, "cells"),
    param(
        "major_line_spacing",
        "Major Line Spacing",
        4.0,
        0.0,
        16.0,
        "cells",
    ),
    param(
        "hor_line_width",
        "Horizontal Line Width",
        1.0,
        0.5,
        16.0,
        "px",
    ),
    param(
        "ver_line_width",
        "Vertical Line Width",
        1.0,
        0.5,
        16.0,
        "px",
    ),
    param("major_line_width", "Major Line Width", 2.0, 0.5, 24.0, "px"),
    param("zoom", "Zoom", 1.0, 0.1, 10.0, "x"),
    param("rotate", "Rotate", 0.0, -180.0, 180.0, "deg"),
    BLEND_PARAM,
];

const KEYER_3D_PARAMS: &[FxParamSpec] = &[
    param("despill", "Despill", 0.0, 0.0, 1.0, "norm"),
    param(
        "chroma_tolerance",
        "Chroma Tolerance",
        0.2,
        0.0,
        1.0,
        "norm",
    ),
    param("chroma_softness", "Chroma Softness", 0.15, 0.0, 1.0, "norm"),
    param("chroma_tilt", "Chroma Tilt", 0.0, -1.0, 1.0, "norm"),
    param("chroma_shift", "Chroma Shift", 0.0, -1.0, 1.0, "norm"),
    param("chroma_rotate", "Chroma Rotate", 0.0, -180.0, 180.0, "deg"),
    param("luma_low", "Luma Low", 0.0, 0.0, 1.0, "norm"),
    param("luma_high", "Luma High", 1.0, 0.0, 1.0, "norm"),
    param("low_softness", "Low Softness", 0.05, 0.0, 1.0, "norm"),
    param("high_softness", "High Softness", 0.05, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const HSL_KEYER_PARAMS: &[FxParamSpec] = &[
    param("hue_center", "Hue Center", 120.0, 0.0, 360.0, "deg"),
    param("hue_width", "Hue Width", 30.0, 0.0, 180.0, "deg"),
    param("hue_softness", "Hue Softness", 15.0, 0.0, 90.0, "deg"),
    param("sat_low", "Saturation Low", 0.1, 0.0, 1.0, "norm"),
    param("sat_high", "Saturation High", 1.0, 0.0, 1.0, "norm"),
    param("luma_low", "Luma Low", 0.0, 0.0, 1.0, "norm"),
    param("luma_high", "Luma High", 1.0, 0.0, 1.0, "norm"),
    param("matte_blur", "Matte Blur", 0.0, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const LUMA_KEYER_PARAMS: &[FxParamSpec] = &[
    param("luma_low", "Luma Low", 0.0, 0.0, 1.0, "norm"),
    param("luma_high", "Luma High", 1.0, 0.0, 1.0, "norm"),
    param("low_softness", "Low Softness", 0.05, 0.0, 1.0, "norm"),
    param("high_softness", "High Softness", 0.05, 0.0, 1.0, "norm"),
    param("matte_blur", "Matte Blur", 0.0, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const ALPHA_MATTE_SHRINK_GROW_PARAMS: &[FxParamSpec] = &[
    param("amount", "Shrink / Grow", 0.0, -1.0, 1.0, "norm"),
    param("smooth", "Smooth", 0.0, 0.0, 1.0, "norm"),
    BLEND_PARAM,
];

const ANALOG_DAMAGE_PARAMS: &[FxParamSpec] = &[
    param("vignetting", "Vignetting", 0.25, 0.0, 1.0, "norm"),
    param("shutter_weave", "Shutter Weave", 0.1, 0.0, 1.0, "norm"),
    param("noise_scale", "Noise Scale", 1.0, 0.1, 4.0, "x"),
    param("signal_noise", "Signal Noise", 0.2, 0.0, 1.0, "norm"),
    param("chroma_noise", "Chroma Noise", 0.2, 0.0, 1.0, "norm"),
    param("detail_loss", "Detail Loss", 0.15, 0.0, 1.0, "norm"),
    param("ghosting", "Ghosting", 0.0, 0.0, 1.0, "norm"),
    param(
        "line_frequency",
        "Line Frequency",
        240.0,
        20.0,
        1080.0,
        "lines",
    ),
    param(
        "screen_curvature",
        "Screen Curvature",
        0.0,
        0.0,
        1.0,
        "norm",
    ),
    BLEND_PARAM,
];

const DETAIL_RECOVERY_PARAMS: &[FxParamSpec] = &[
    param(
        "frequency_cutoff",
        "Frequency Cutoff",
        0.35,
        0.0,
        1.0,
        "norm",
    ),
    param("detail_amount", "Detail Amount", 1.0, 0.0, 2.0, "x"),
    BLEND_PARAM,
];

const FAST_NOISE_PARAMS: &[FxParamSpec] = &[
    param("scale", "Scale", 1.0, 0.05, 16.0, "x"),
    param("hv_ratio", "H/V Ratio", 1.0, 0.1, 4.0, "ratio"),
    param("detail_level", "Detail Level", 4.0, 1.0, 10.0, "levels"),
    param("detail_balance", "Detail Balance", 0.5, 0.0, 1.0, "norm"),
    param("evolution", "Evolution", 0.0, 0.0, 100.0, "steps"),
    param("brightness", "Brightness", 0.0, -1.0, 1.0, "norm"),
    param("contrast", "Contrast", 1.0, 0.0, 4.0, "x"),
    param("saturation", "Saturation", 0.0, 0.0, 1.0, "norm"),
    param("rotation", "Rotation", 0.0, -180.0, 180.0, "deg"),
    BLEND_PARAM,
];

const JPEG_DAMAGE_PARAMS: &[FxParamSpec] = &[
    param("quality", "Quality", 0.5, 0.0, 1.0, "norm"),
    param("resolution", "Resolution", 0.5, 0.05, 1.0, "norm"),
    param(
        "block_aspect_ratio",
        "Block Aspect Ratio",
        1.0,
        0.25,
        4.0,
        "ratio",
    ),
    param("frequency_scale", "Frequency Scale", 1.0, 0.0, 4.0, "x"),
    BLEND_PARAM,
];

const TEXTURE_POP_PARAMS: &[FxParamSpec] = &[
    param("texture_amount", "Texture Amount", 0.0, -1.0, 1.0, "norm"),
    param("detail_size", "Detail Size", 0.5, 0.0, 1.0, "norm"),
    param("shadow_protect", "Shadow Protect", 0.0, 0.0, 1.0, "norm"),
    param(
        "highlight_protect",
        "Highlight Protect",
        0.0,
        0.0,
        1.0,
        "norm",
    ),
    BLEND_PARAM,
];

/// Clean-room registry of typed effect parameter specifications across the 10 core families.
pub const FX_REGISTRY: &[FxDescriptor] = &[
    // Blur
    FxDescriptor {
        id: "box_blur",
        family: "Blur",
        params: BOX_BLUR_PARAMS,
    },
    FxDescriptor {
        id: "gaussian_blur",
        family: "Blur",
        params: GAUSSIAN_BLUR_PARAMS,
    },
    FxDescriptor {
        id: "directional_blur",
        family: "Blur",
        params: DIRECTIONAL_BLUR_PARAMS,
    },
    FxDescriptor {
        id: "radial_blur",
        family: "Blur",
        params: RADIAL_BLUR_PARAMS,
    },
    FxDescriptor {
        id: "zoom_blur",
        family: "Blur",
        params: ZOOM_BLUR_PARAMS,
    },
    FxDescriptor {
        id: "mosaic_blur",
        family: "Blur",
        params: MOSAIC_BLUR_PARAMS,
    },
    FxDescriptor {
        id: "lens_blur",
        family: "Blur",
        params: LENS_BLUR_PARAMS,
    },
    // Color
    FxDescriptor {
        id: "chromatic_adaptation",
        family: "Color",
        params: CHROMATIC_ADAPTATION_PARAMS,
    },
    FxDescriptor {
        id: "color_compressor",
        family: "Color",
        params: COLOR_COMPRESSOR_PARAMS,
    },
    FxDescriptor {
        id: "contrast_pop",
        family: "Color",
        params: CONTRAST_POP_PARAMS,
    },
    FxDescriptor {
        id: "dehaze",
        family: "Color",
        params: DEHAZE_PARAMS,
    },
    FxDescriptor {
        id: "despill",
        family: "Color",
        params: DESPILL_PARAMS,
    },
    FxDescriptor {
        id: "gamut_limiter",
        family: "Color",
        params: GAMUT_LIMITER_PARAMS,
    },
    FxDescriptor {
        id: "invert_color",
        family: "Color",
        params: INVERT_COLOR_PARAMS,
    },
    // Sharpen
    FxDescriptor {
        id: "sharpen",
        family: "Sharpen",
        params: SHARPEN_PARAMS,
    },
    FxDescriptor {
        id: "sharpen_edges",
        family: "Sharpen",
        params: SHARPEN_EDGES_PARAMS,
    },
    FxDescriptor {
        id: "soften_and_sharpen",
        family: "Sharpen",
        params: SOFTEN_AND_SHARPEN_PARAMS,
    },
    FxDescriptor {
        id: "detail_sharpen",
        family: "Sharpen",
        params: DETAIL_SHARPEN_PARAMS,
    },
    // Stylize
    FxDescriptor {
        id: "abstraction",
        family: "Stylize",
        params: ABSTRACTION_PARAMS,
    },
    FxDescriptor {
        id: "blanking_fill",
        family: "Stylize",
        params: BLANKING_FILL_PARAMS,
    },
    FxDescriptor {
        id: "drop_shadow",
        family: "Stylize",
        params: DROP_SHADOW_PARAMS,
    },
    FxDescriptor {
        id: "edge_detect",
        family: "Stylize",
        params: EDGE_DETECT_PARAMS,
    },
    FxDescriptor {
        id: "emboss",
        family: "Stylize",
        params: EMBOSS_PARAMS,
    },
    FxDescriptor {
        id: "mirrors",
        family: "Stylize",
        params: MIRRORS_PARAMS,
    },
    FxDescriptor {
        id: "scanlines",
        family: "Stylize",
        params: SCANLINES_PARAMS,
    },
    FxDescriptor {
        id: "tilt_shift_blur",
        family: "Stylize",
        params: TILT_SHIFT_BLUR_PARAMS,
    },
    // Transform
    FxDescriptor {
        id: "transform",
        family: "Transform",
        params: TRANSFORM_FX_PARAMS,
    },
    FxDescriptor {
        id: "picture_in_picture",
        family: "Transform",
        params: PICTURE_IN_PICTURE_PARAMS,
    },
    FxDescriptor {
        id: "video_collage",
        family: "Transform",
        params: VIDEO_COLLAGE_PARAMS,
    },
    // Warp
    FxDescriptor {
        id: "dent",
        family: "Warp",
        params: DENT_PARAMS,
    },
    FxDescriptor {
        id: "lens_distortion",
        family: "Warp",
        params: LENS_DISTORTION_PARAMS,
    },
    FxDescriptor {
        id: "ripples",
        family: "Warp",
        params: RIPPLES_PARAMS,
    },
    FxDescriptor {
        id: "vortex",
        family: "Warp",
        params: VORTEX_PARAMS,
    },
    FxDescriptor {
        id: "waviness",
        family: "Warp",
        params: WAVINESS_PARAMS,
    },
    // Light
    FxDescriptor {
        id: "glow",
        family: "Light",
        params: GLOW_PARAMS,
    },
    FxDescriptor {
        id: "light_rays",
        family: "Light",
        params: LIGHT_RAYS_PARAMS,
    },
    FxDescriptor {
        id: "lens_flare",
        family: "Light",
        params: LENS_FLARE_PARAMS,
    },
    FxDescriptor {
        id: "aperture_diffraction",
        family: "Light",
        params: APERTURE_DIFFRACTION_PARAMS,
    },
    // Generate
    FxDescriptor {
        id: "color_generator",
        family: "Generate",
        params: COLOR_GENERATOR_PARAMS,
    },
    FxDescriptor {
        id: "color_palette",
        family: "Generate",
        params: COLOR_PALETTE_PARAMS,
    },
    FxDescriptor {
        id: "grid",
        family: "Generate",
        params: GRID_PARAMS,
    },
    // Key
    FxDescriptor {
        id: "keyer_3d",
        family: "Key",
        params: KEYER_3D_PARAMS,
    },
    FxDescriptor {
        id: "hsl_keyer",
        family: "Key",
        params: HSL_KEYER_PARAMS,
    },
    FxDescriptor {
        id: "luma_keyer",
        family: "Key",
        params: LUMA_KEYER_PARAMS,
    },
    FxDescriptor {
        id: "alpha_matte_shrink_grow",
        family: "Key",
        params: ALPHA_MATTE_SHRINK_GROW_PARAMS,
    },
    // Texture
    FxDescriptor {
        id: "analog_damage",
        family: "Texture",
        params: ANALOG_DAMAGE_PARAMS,
    },
    FxDescriptor {
        id: "detail_recovery",
        family: "Texture",
        params: DETAIL_RECOVERY_PARAMS,
    },
    FxDescriptor {
        id: "fast_noise",
        family: "Texture",
        params: FAST_NOISE_PARAMS,
    },
    FxDescriptor {
        id: "jpeg_damage",
        family: "Texture",
        params: JPEG_DAMAGE_PARAMS,
    },
    FxDescriptor {
        id: "texture_pop",
        family: "Texture",
        params: TEXTURE_POP_PARAMS,
    },
];

/// Looks up an effect descriptor by its stable identifier.
#[must_use]
pub fn fx_descriptor(id: &str) -> Option<&'static FxDescriptor> {
    FX_REGISTRY.iter().find(|desc| desc.id == id)
}

/// Returns all effect descriptors belonging to `family`.
#[must_use]
pub fn fx_descriptors_in_family(family: &str) -> Vec<&'static FxDescriptor> {
    FX_REGISTRY
        .iter()
        .filter(|desc| desc.family == family)
        .collect()
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fx_registry_covers_all_core_families_with_valid_specs() {
        let mut seen_ids = BTreeSet::new();

        for family in FX_CORE_FAMILIES {
            assert!(
                RESOLVE_FX_FAMILIES.contains(&family),
                "core family {family} missing from RESOLVE_FX_FAMILIES"
            );
            let members = fx_descriptors_in_family(family);
            assert!(
                !members.is_empty(),
                "core family {family} has no registered effect descriptors"
            );
        }

        for desc in FX_REGISTRY {
            assert!(!desc.id.is_empty(), "effect id must not be empty");
            assert!(!desc.family.is_empty(), "effect family must not be empty");
            assert!(
                RESOLVE_FX_FAMILIES.contains(&desc.family),
                "effect {} references unknown family {}",
                desc.id,
                desc.family
            );
            assert!(
                seen_ids.insert(desc.id),
                "duplicate effect id in FX_REGISTRY: {}",
                desc.id
            );
            assert!(
                !desc.params.is_empty(),
                "effect {} must declare at least one parameter",
                desc.id
            );

            let mut seen_keys = BTreeSet::new();
            for spec in desc.params {
                assert!(
                    !spec.key.is_empty(),
                    "effect {} has parameter with empty key",
                    desc.id
                );
                assert!(
                    !spec.label.is_empty(),
                    "effect {} param {} has empty label",
                    desc.id,
                    spec.key
                );
                assert!(
                    !spec.unit.is_empty(),
                    "effect {} param {} has empty unit",
                    desc.id,
                    spec.key
                );
                assert!(
                    seen_keys.insert(spec.key),
                    "effect {} has duplicate parameter key {}",
                    desc.id,
                    spec.key
                );
                assert!(
                    spec.min.is_finite() && spec.default.is_finite() && spec.max.is_finite(),
                    "effect {} param {} has non-finite range/default",
                    desc.id,
                    spec.key
                );
                assert!(
                    spec.min < spec.max,
                    "effect {} param {} must have min < max ({} < {})",
                    desc.id,
                    spec.key,
                    spec.min,
                    spec.max
                );
                assert!(
                    spec.min <= spec.default && spec.default <= spec.max,
                    "effect {} param {} default {} outside [{}..={}]",
                    desc.id,
                    spec.key,
                    spec.default,
                    spec.min,
                    spec.max
                );
            }
        }
    }

    #[test]
    fn fx_descriptor_lookup_and_manual_defaults() -> Result<(), String> {
        let sharpen = fx_descriptor("sharpen").ok_or("missing sharpen descriptor")?;
        let amount = sharpen
            .params
            .iter()
            .find(|p| p.key == "sharpen_amount")
            .ok_or("missing sharpen_amount param")?;
        assert!((amount.default - 1.8).abs() < 1e-5);
        assert!((amount.min - 0.0).abs() < 1e-5);
        assert!((amount.max - 5.0).abs() < 1e-5);

        let fine_size = sharpen
            .params
            .iter()
            .find(|p| p.key == "fine_detail_size")
            .ok_or("missing fine_detail_size param")?;
        assert!((fine_size.default - 0.05).abs() < 1e-5);

        let soften =
            fx_descriptor("soften_and_sharpen").ok_or("missing soften_and_sharpen descriptor")?;
        let medium = soften
            .params
            .iter()
            .find(|p| p.key == "medium_texture")
            .ok_or("missing medium_texture param")?;
        let large = soften
            .params
            .iter()
            .find(|p| p.key == "large_texture")
            .ok_or("missing large_texture param")?;
        assert!((medium.default - (-0.8)).abs() < 1e-5);
        assert!((large.default - (-0.3)).abs() < 1e-5);

        let palette = fx_descriptor("color_palette").ok_or("missing color_palette descriptor")?;
        let count = palette
            .params
            .iter()
            .find(|p| p.key == "color_count")
            .ok_or("missing color_count param")?;
        assert!((count.min - 8.0).abs() < 1e-5);
        assert!((count.max - 24.0).abs() < 1e-5);
        assert!((count.default - 8.0).abs() < 1e-5);

        assert!(fx_descriptor("does_not_exist").is_none());
        Ok(())
    }
}
