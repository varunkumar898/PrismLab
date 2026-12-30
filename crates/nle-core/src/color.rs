//! CPU color pipeline: working-space conversion, lift/gamma/gain/offset/contrast/saturation,
//! `.cube` / `.3dl` LUT parsing and trilinear application, and real-pixel scope analysis.

use crate::model::ColorGrade;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::Path;

pub const MAX_LUT_FILE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_LUT_SIZE: usize = 129;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColorError {
    InvalidBuffer { expected: usize, actual: usize },
    InvalidImage(String),
    LutTooLarge { bytes: usize, limit: usize },
    LutParse(String),
    Io(String),
}

impl fmt::Display for ColorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBuffer { expected, actual } => {
                write!(
                    f,
                    "RGBA buffer mismatch: expected {expected} bytes, got {actual}"
                )
            }
            Self::InvalidImage(msg) => write!(f, "invalid image: {msg}"),
            Self::LutTooLarge { bytes, limit } => {
                write!(f, "LUT file is {bytes} bytes (limit {limit})")
            }
            Self::LutParse(msg) => write!(f, "LUT parse error: {msg}"),
            Self::Io(msg) => write!(f, "color I/O error: {msg}"),
        }
    }
}

impl std::error::Error for ColorError {}

/// Tightly packed RGBA8 image used by preview, grading, graph evaluation and export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl RgbaImage {
    #[must_use]
    pub fn new(width: u32, height: u32, fill: [u8; 4]) -> Self {
        let mut data = Vec::with_capacity(
            (width as usize)
                .saturating_mul(height as usize)
                .saturating_mul(4),
        );
        for _ in 0..width as usize * height as usize {
            data.extend_from_slice(&fill);
        }
        Self {
            width,
            height,
            data,
        }
    }

    /// Builds a deterministic color-bars test pattern (used when a project has no online media yet).
    #[must_use]
    pub fn test_pattern(width: u32, height: u32) -> Self {
        let bars: [[u8; 3]; 8] = [
            [235, 235, 235],
            [235, 235, 16],
            [16, 235, 235],
            [16, 235, 16],
            [235, 16, 235],
            [235, 16, 16],
            [16, 16, 235],
            [16, 16, 16],
        ];
        let w = width.max(1) as usize;
        let h = height.max(1) as usize;
        let mut data = vec![255_u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let idx = (x * bars.len() / w).min(bars.len() - 1);
                let shade = if y > h * 3 / 4 { 0.55_f32 } else { 1.0_f32 };
                let o = (y * w + x) * 4;
                data[o] = (f32::from(bars[idx][0]) * shade) as u8;
                data[o + 1] = (f32::from(bars[idx][1]) * shade) as u8;
                data[o + 2] = (f32::from(bars[idx][2]) * shade) as u8;
            }
        }
        Self {
            width: w as u32,
            height: h as u32,
            data,
        }
    }

    /// Creates an image from raw bytes, validating size and overflow.
    pub fn from_rgba(width: u32, height: u32, data: Vec<u8>) -> Result<Self, ColorError> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| ColorError::InvalidImage("dimension overflow".to_owned()))?;
        if data.len() != expected {
            return Err(ColorError::InvalidBuffer {
                expected,
                actual: data.len(),
            });
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    #[must_use]
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        if x >= self.width || y >= self.height {
            return [0, 0, 0, 0];
        }
        let o = ((y as usize) * (self.width as usize) + x as usize) * 4;
        match self.data.get(o..o + 4) {
            Some(s) => [s[0], s[1], s[2], s[3]],
            None => [0, 0, 0, 0],
        }
    }

    pub fn set_pixel(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        if x >= self.width || y >= self.height {
            return;
        }
        let o = ((y as usize) * (self.width as usize) + x as usize) * 4;
        if let Some(s) = self.data.get_mut(o..o + 4) {
            s.copy_from_slice(&rgba);
        }
    }

    /// Bilinear sample with normalized UV coordinates; returns transparent black outside `[0,1]`.
    #[must_use]
    pub fn sample_bilinear(&self, u: f32, v: f32) -> [u8; 4] {
        if !(0.0..=1.0).contains(&u)
            || !(0.0..=1.0).contains(&v)
            || self.width == 0
            || self.height == 0
        {
            return [0, 0, 0, 0];
        }
        let fx = u * (self.width.saturating_sub(1)) as f32;
        let fy = v * (self.height.saturating_sub(1)) as f32;
        let x0 = fx.floor() as u32;
        let y0 = fy.floor() as u32;
        let x1 = (x0 + 1).min(self.width - 1);
        let y1 = (y0 + 1).min(self.height - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let p00 = self.pixel(x0, y0);
        let p10 = self.pixel(x1, y0);
        let p01 = self.pixel(x0, y1);
        let p11 = self.pixel(x1, y1);
        let mut out = [0_u8; 4];
        for c in 0..4 {
            let top = f32::from(p00[c]) * (1.0 - tx) + f32::from(p10[c]) * tx;
            let bot = f32::from(p01[c]) * (1.0 - tx) + f32::from(p11[c]) * tx;
            out[c] = (top * (1.0 - ty) + bot * ty).round().clamp(0.0, 255.0) as u8;
        }
        out
    }
}

/// Color-managed working space for grading and LUT application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WorkingSpace {
    /// Linear Rec.709 primaries (default working space for SDR timelines).
    #[default]
    LinearRec709,
    /// ACEScg (AP1 primaries, linear).
    AcesCg,
}

impl WorkingSpace {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::LinearRec709 => "Linear Rec.709",
            Self::AcesCg => "ACEScg (AP1 linear)",
        }
    }
}

#[must_use]
pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[must_use]
pub fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Transfer function for scene-referred log and HDR camera encoding/decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LogTransfer {
    /// Linear light (no transfer curve).
    #[default]
    Linear,
    /// Broadcast SDR transfer (ITU-R BT.709 / BT.2020 continuous breakpoint).
    Rec709,
    /// 10-bit normalized cinema log curve (log-3, 18% grey at 420/1023).
    Log3,
    /// EI-800 cinema log curve with linear shadow toe.
    CineLog,
    /// Scene-referred log curve with linear toe (base-2 stops over 17.52 range).
    SceneLog,
    /// Perceptual quantizer HDR transfer (SMPTE ST 2084, normalized `[0, 1]`).
    PqHdr,
    /// Hybrid log-gamma HDR transfer (ITU-R BT.2100 OETF, normalized `[0, 1]`).
    HlgHdr,
}

impl LogTransfer {
    pub const ALL: [Self; 7] = [
        Self::Linear,
        Self::Rec709,
        Self::Log3,
        Self::CineLog,
        Self::SceneLog,
        Self::PqHdr,
        Self::HlgHdr,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::Rec709 => "Rec.709",
            Self::Log3 => "Log-3",
            Self::CineLog => "Cine Log",
            Self::SceneLog => "Scene Log",
            Self::PqHdr => "PQ HDR",
            Self::HlgHdr => "HLG HDR",
        }
    }
}

/// Decodes a normalized log/HDR signal value into linear light using the given transfer curve.
#[must_use]
pub fn log_to_linear(v: f32, transfer: LogTransfer) -> f32 {
    if !v.is_finite() {
        return 0.0;
    }
    let v = f64::from(v);
    let out = match transfer {
        LogTransfer::Linear => v,
        LogTransfer::Rec709 => {
            const ALPHA: f64 = 1.099_296_826_809_44;
            const BETA: f64 = 0.018_053_968_510_807;
            const CUT: f64 = 4.5 * BETA;
            if v < CUT {
                v / 4.5
            } else {
                ((v + (ALPHA - 1.0)) / ALPHA).powf(1.0 / 0.45)
            }
        }
        LogTransfer::Log3 => {
            const CUT_CODE: f64 = 171.210_294_692_9;
            const LIN_BREAK: f64 = 0.011_25;
            let x = v * 1023.0;
            if x >= CUT_CODE {
                10.0_f64.powf((x - 420.0) / 261.5) * (0.18 + 0.01) - 0.01
            } else {
                (x - 95.0) * LIN_BREAK / (CUT_CODE - 95.0)
            }
        }
        LogTransfer::CineLog => {
            const CUT: f64 = 0.010_591;
            const A: f64 = 5.555_556;
            const B: f64 = 0.052_272;
            const C: f64 = 0.247_190;
            const D: f64 = 0.385_537;
            const E: f64 = 5.367_655;
            const F: f64 = 0.092_809;
            let v_cut = E * CUT + F;
            if v > v_cut {
                (10.0_f64.powf((v - D) / C) - B) / A
            } else {
                (v - F) / E
            }
        }
        LogTransfer::SceneLog => {
            const Y_BRK: f64 = 0.155_251_141_552_511;
            const A: f64 = 10.540_237_741_654_5;
            const B: f64 = 0.072_905_534_195_835_5;
            if v <= Y_BRK {
                (v - B) / A
            } else {
                2.0_f64.powf(v * 17.52 - 9.72)
            }
        }
        LogTransfer::PqHdr => {
            const M1: f64 = 2610.0 / 16384.0;
            const M2: f64 = (2523.0 / 4096.0) * 128.0;
            const C1: f64 = 3424.0 / 4096.0;
            const C2: f64 = (2413.0 / 4096.0) * 32.0;
            const C3: f64 = (2392.0 / 4096.0) * 32.0;
            let vp = v.clamp(0.0, 1.0).powf(1.0 / M2);
            let num = (vp - C1).max(0.0);
            let den = (C2 - C3 * vp).max(f64::EPSILON);
            (num / den).powf(1.0 / M1)
        }
        LogTransfer::HlgHdr => {
            const A: f64 = 0.178_832_77;
            const B: f64 = 1.0 - 4.0 * A;
            let c = 0.5 - A * (4.0 * A).ln();
            let vc = v.max(0.0);
            if vc <= 0.5 {
                (vc * vc) / 3.0
            } else {
                (((vc - c) / A).exp() + B) / 12.0
            }
        }
    };
    if out.is_finite() { out as f32 } else { 0.0 }
}

/// Encodes a linear-light value into a normalized log/HDR signal using the given transfer curve.
#[must_use]
pub fn linear_to_log(l: f32, transfer: LogTransfer) -> f32 {
    if !l.is_finite() {
        return 0.0;
    }
    let l = f64::from(l);
    let out = match transfer {
        LogTransfer::Linear => l,
        LogTransfer::Rec709 => {
            const ALPHA: f64 = 1.099_296_826_809_44;
            const BETA: f64 = 0.018_053_968_510_807;
            if l < BETA {
                4.5 * l
            } else {
                ALPHA * l.powf(0.45) - (ALPHA - 1.0)
            }
        }
        LogTransfer::Log3 => {
            const CUT_CODE: f64 = 171.210_294_692_9;
            const LIN_BREAK: f64 = 0.011_25;
            if l >= LIN_BREAK {
                (420.0 + ((l + 0.01) / (0.18 + 0.01)).log10() * 261.5) / 1023.0
            } else {
                (l * (CUT_CODE - 95.0) / LIN_BREAK + 95.0) / 1023.0
            }
        }
        LogTransfer::CineLog => {
            const CUT: f64 = 0.010_591;
            const A: f64 = 5.555_556;
            const B: f64 = 0.052_272;
            const C: f64 = 0.247_190;
            const D: f64 = 0.385_537;
            const E: f64 = 5.367_655;
            const F: f64 = 0.092_809;
            if l > CUT {
                C * (A * l + B).log10() + D
            } else {
                E * l + F
            }
        }
        LogTransfer::SceneLog => {
            const X_BRK: f64 = 0.007_812_5;
            const A: f64 = 10.540_237_741_654_5;
            const B: f64 = 0.072_905_534_195_835_5;
            if l <= X_BRK {
                A * l + B
            } else {
                (l.log2() + 9.72) / 17.52
            }
        }
        LogTransfer::PqHdr => {
            const M1: f64 = 2610.0 / 16384.0;
            const M2: f64 = (2523.0 / 4096.0) * 128.0;
            const C1: f64 = 3424.0 / 4096.0;
            const C2: f64 = (2413.0 / 4096.0) * 32.0;
            const C3: f64 = (2392.0 / 4096.0) * 32.0;
            let lm1 = l.clamp(0.0, 1.0).powf(M1);
            ((C1 + C2 * lm1) / (1.0 + C3 * lm1)).powf(M2)
        }
        LogTransfer::HlgHdr => {
            const A: f64 = 0.178_832_77;
            const B: f64 = 1.0 - 4.0 * A;
            let c = 0.5 - A * (4.0 * A).ln();
            let lc = l.max(0.0);
            if lc <= 1.0 / 12.0 {
                (3.0 * lc).sqrt()
            } else {
                A * (12.0 * lc - B).ln() + c
            }
        }
    };
    if out.is_finite() { out as f32 } else { 0.0 }
}

/// Converts 8-bit sRGB-encoded RGB into linear working-space RGB.
#[must_use]
pub fn decode_to_working(rgb8: [u8; 3], space: WorkingSpace) -> [f32; 3] {
    let r = srgb_to_linear(f32::from(rgb8[0]) / 255.0);
    let g = srgb_to_linear(f32::from(rgb8[1]) / 255.0);
    let b = srgb_to_linear(f32::from(rgb8[2]) / 255.0);
    match space {
        WorkingSpace::LinearRec709 => [r, g, b],
        WorkingSpace::AcesCg => rec709_to_acescg([r, g, b]),
    }
}

/// Converts working-space RGB back into 8-bit sRGB-encoded RGB.
#[must_use]
pub fn encode_from_working(rgb: [f32; 3], space: WorkingSpace) -> [u8; 3] {
    let rec = match space {
        WorkingSpace::LinearRec709 => rgb,
        WorkingSpace::AcesCg => acescg_to_rec709(rgb),
    };
    [
        (linear_to_srgb(rec[0]) * 255.0).round().clamp(0.0, 255.0) as u8,
        (linear_to_srgb(rec[1]) * 255.0).round().clamp(0.0, 255.0) as u8,
        (linear_to_srgb(rec[2]) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

fn rec709_to_acescg(c: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = c;
    [
        0.613_1 * r + 0.339_5 * g + 0.047_4 * b,
        0.070_2 * r + 0.916_4 * g + 0.013_4 * b,
        0.020_6 * r + 0.109_6 * g + 0.869_8 * b,
    ]
}

fn acescg_to_rec709(c: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = c;
    [
        1.705_1 * r - 0.621_5 * g - 0.083_6 * b,
        -0.130_2 * r + 1.140_8 * g - 0.010_6 * b,
        -0.024_0 * r - 0.129_0 * g + 1.153_0 * b,
    ]
}

/// Grades one working-space RGB triple (linear light) with lift, gamma, gain, offset, contrast, saturation.
#[must_use]
pub fn grade_working_rgb(mut c: [f32; 3], grade: &ColorGrade, space: WorkingSpace) -> [f32; 3] {
    // Gain in linear light.
    let gain = if grade.gain.is_finite() {
        grade.gain.max(0.0)
    } else {
        1.0
    };
    for v in &mut c {
        *v *= gain;
    }
    // Lift scales the toe toward white (positive) or toward black (negative).
    let lift = if grade.lift.is_finite() {
        grade.lift.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    for v in &mut c {
        *v += lift * (1.0 - *v).max(0.0);
    }
    // Offset is a linear-light pedestal.
    let offset = if grade.offset.is_finite() {
        grade.offset.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    for v in &mut c {
        *v += offset;
    }
    // Contrast pivots around 18% linear grey so mid-grey remains stable.
    let contrast = if grade.contrast.is_finite() {
        grade.contrast.max(0.0)
    } else {
        1.0
    };
    for v in &mut c {
        *v = (*v - 0.18) * contrast + 0.18;
    }
    // Gamma adjustment: +1 brightens, -1 darkens; applied to clamped normalized signal.
    let gamma = if grade.gamma.is_finite() {
        grade.gamma.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let exponent = 2.0_f32.powf(-gamma);
    for v in &mut c {
        *v = v.clamp(0.0, 1.0).powf(exponent);
    }
    // Saturation around working-space luma.
    let saturation = if grade.saturation.is_finite() {
        grade.saturation.max(0.0)
    } else {
        1.0
    };
    let luma_weights = match space {
        WorkingSpace::LinearRec709 => [0.212_6_f32, 0.715_2, 0.072_2],
        WorkingSpace::AcesCg => [0.272_2_f32, 0.674_1, 0.053_7],
    };
    let luma = c[0] * luma_weights[0] + c[1] * luma_weights[1] + c[2] * luma_weights[2];
    for v in &mut c {
        *v = (luma + (*v - luma) * saturation).clamp(0.0, 1.0);
    }
    c
}

/// Standard 3D LUT with per-channel domain bounds. Data is ordered R-fastest, then G, then B (`.cube` order).
#[derive(Debug, Clone, PartialEq)]
pub struct Lut3d {
    pub title: String,
    pub size: usize,
    pub data: Vec<[f32; 3]>,
    pub domain_min: [f32; 3],
    pub domain_max: [f32; 3],
}

impl Lut3d {
    /// Identity LUT of a given cube size.
    #[must_use]
    pub fn identity(size: usize) -> Self {
        let n = size.clamp(2, MAX_LUT_SIZE);
        let mut data = Vec::with_capacity(n * n * n);
        let d = (n - 1) as f32;
        for bi in 0..n {
            for gi in 0..n {
                for ri in 0..n {
                    data.push([ri as f32 / d, gi as f32 / d, bi as f32 / d]);
                }
            }
        }
        Self {
            title: "Identity".to_owned(),
            size: n,
            data,
            domain_min: [0.0; 3],
            domain_max: [1.0; 3],
        }
    }

    /// Parses a standard `.cube` file (1D or 3D), enforcing size and numeric limits.
    pub fn parse_cube(text: &str) -> Result<Self, ColorError> {
        if text.len() > MAX_LUT_FILE_BYTES {
            return Err(ColorError::LutTooLarge {
                bytes: text.len(),
                limit: MAX_LUT_FILE_BYTES,
            });
        }
        let mut title = String::from("Untitled");
        let mut size_3d: Option<usize> = None;
        let mut size_1d: Option<usize> = None;
        let mut domain_min = [0.0_f32; 3];
        let mut domain_max = [1.0_f32; 3];
        let mut raw_rows: Vec<[f32; 3]> = Vec::new();
        for (line_no, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let upper = line.to_ascii_uppercase();
            if upper.starts_with("TITLE") {
                if let Some((_, rest)) = line.split_once('"') {
                    title = rest.trim_end_matches('"').trim().to_owned();
                }
                continue;
            }
            if upper.starts_with("LUT_3D_SIZE") {
                let n = line
                    .split_whitespace()
                    .nth(1)
                    .and_then(|s| s.parse::<usize>().ok())
                    .ok_or_else(|| {
                        ColorError::LutParse(format!("line {}: bad LUT_3D_SIZE", line_no + 1))
                    })?;
                if !(2..=MAX_LUT_SIZE).contains(&n) {
                    return Err(ColorError::LutParse(format!(
                        "line {}: LUT_3D_SIZE {n} outside 2..={MAX_LUT_SIZE}",
                        line_no + 1
                    )));
                }
                size_3d = Some(n);
                continue;
            }
            if upper.starts_with("LUT_1D_SIZE") {
                let n = line
                    .split_whitespace()
                    .nth(1)
                    .and_then(|s| s.parse::<usize>().ok())
                    .ok_or_else(|| {
                        ColorError::LutParse(format!("line {}: bad LUT_1D_SIZE", line_no + 1))
                    })?;
                if !(2..=65_536).contains(&n) {
                    return Err(ColorError::LutParse(format!(
                        "line {}: LUT_1D_SIZE {n} outside bounds",
                        line_no + 1
                    )));
                }
                size_1d = Some(n);
                continue;
            }
            if upper.starts_with("DOMAIN_MIN") {
                domain_min = parse_cube_triplet_tokens(line.split_whitespace().skip(1), line_no)?;
                continue;
            }
            if upper.starts_with("DOMAIN_MAX") {
                domain_max = parse_cube_triplet_tokens(line.split_whitespace().skip(1), line_no)?;
                continue;
            }
            if upper.starts_with("LUT_3D_INPUT_RANGE") || upper.starts_with("LUT_1D_INPUT_RANGE") {
                let nums: Vec<f32> = line
                    .split_whitespace()
                    .skip(1)
                    .filter_map(|s| s.parse::<f32>().ok())
                    .collect();
                if nums.len() == 2
                    && nums[0].is_finite()
                    && nums[1].is_finite()
                    && nums[1] > nums[0]
                {
                    domain_min = [nums[0]; 3];
                    domain_max = [nums[1]; 3];
                }
                continue;
            }
            let triplet = parse_cube_triplet(line, line_no)?;
            raw_rows.push(triplet);
            if raw_rows.len() > MAX_LUT_SIZE * MAX_LUT_SIZE * MAX_LUT_SIZE + 65_536 {
                return Err(ColorError::LutParse("too many LUT entries".to_owned()));
            }
        }
        for c in 0..3 {
            if domain_max[c] <= domain_min[c] {
                return Err(ColorError::LutParse(
                    "DOMAIN_MAX must exceed DOMAIN_MIN".to_owned(),
                ));
            }
        }
        if let Some(n) = size_3d {
            if raw_rows.len() != n * n * n {
                return Err(ColorError::LutParse(format!(
                    "3D LUT declares size {n} ({} entries) but has {} rows",
                    n * n * n,
                    raw_rows.len()
                )));
            }
            return Ok(Self {
                title,
                size: n,
                data: raw_rows,
                domain_min,
                domain_max,
            });
        }
        if let Some(n) = size_1d {
            if raw_rows.len() != n {
                return Err(ColorError::LutParse(format!(
                    "1D LUT declares size {n} but has {} rows",
                    raw_rows.len()
                )));
            }
            // Resample 1D LUT into a 3D cube of size 33 for a single application path.
            let side = 33_usize;
            let d = (side - 1) as f32;
            let mut data = Vec::with_capacity(side * side * side);
            for bi in 0..side {
                for gi in 0..side {
                    for ri in 0..side {
                        let out = [
                            sample_1d(&raw_rows, 0, ri as f32 / d),
                            sample_1d(&raw_rows, 1, gi as f32 / d),
                            sample_1d(&raw_rows, 2, bi as f32 / d),
                        ];
                        data.push(out);
                    }
                }
            }
            return Ok(Self {
                title,
                size: side,
                data,
                domain_min,
                domain_max,
            });
        }
        Err(ColorError::LutParse(
            "missing LUT_3D_SIZE or LUT_1D_SIZE".to_owned(),
        ))
    }

    /// Parses a `.3dl` LUT: optional `3DMESH` header followed by integer RGB rows in blue-plane order.
    pub fn parse_3dl(text: &str) -> Result<Self, ColorError> {
        if text.len() > MAX_LUT_FILE_BYTES {
            return Err(ColorError::LutTooLarge {
                bytes: text.len(),
                limit: MAX_LUT_FILE_BYTES,
            });
        }
        let mut rows_discrete: Vec<[i64; 3]> = Vec::new();
        for (line_no, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let upper = line.to_ascii_uppercase();
            if upper.starts_with("3DLUTCONFIG") || upper.starts_with("3DMESH") {
                continue;
            }
            let vals: Vec<i64> = line
                .split_whitespace()
                .map(|s| {
                    s.parse::<i64>().map_err(|_| {
                        ColorError::LutParse(format!("line {}: non-integer 3dl value", line_no + 1))
                    })
                })
                .collect::<Result<_, _>>()?;
            if vals.len() != 3 {
                return Err(ColorError::LutParse(format!(
                    "line {}: expected 3 values, got {}",
                    line_no + 1,
                    vals.len()
                )));
            }
            if vals.iter().any(|&v| !(0..=65_535).contains(&v)) {
                return Err(ColorError::LutParse(format!(
                    "line {}: 3dl value out of range",
                    line_no + 1
                )));
            }
            rows_discrete.push([vals[0], vals[1], vals[2]]);
            if rows_discrete.len() > MAX_LUT_SIZE * MAX_LUT_SIZE * MAX_LUT_SIZE {
                return Err(ColorError::LutParse("too many 3dl entries".to_owned()));
            }
        }
        let count = rows_discrete.len();
        if count < 8 {
            return Err(ColorError::LutParse(
                "3dl LUT has too few entries".to_owned(),
            ));
        }
        let mut size = 2_usize;
        while size * size * size < count && size <= MAX_LUT_SIZE {
            size += 1;
        }
        if size * size * size != count {
            return Err(ColorError::LutParse(format!(
                "3dl entry count {count} is not a perfect cube"
            )));
        }
        // 3dl grids are 12-bit nominal (0..4095), sometimes 16-bit (0..65535); infer the peak.
        let max_val = rows_discrete
            .iter()
            .flatten()
            .copied()
            .max()
            .unwrap_or(0)
            .max(1) as f32;
        let data = rows_discrete
            .iter()
            .map(|row| {
                [
                    row[0] as f32 / max_val,
                    row[1] as f32 / max_val,
                    row[2] as f32 / max_val,
                ]
            })
            .collect();
        Ok(Self {
            title: "3DL".to_owned(),
            size,
            data,
            domain_min: [0.0; 3],
            domain_max: [1.0; 3],
        })
    }

    /// Loads a LUT by extension (`.cube`, `.3dl`), enforcing a byte limit before reading.
    pub fn load(path: &Path) -> Result<Self, ColorError> {
        let meta = std::fs::metadata(path).map_err(|e| ColorError::Io(e.to_string()))?;
        if meta.len() as usize > MAX_LUT_FILE_BYTES {
            return Err(ColorError::LutTooLarge {
                bytes: meta.len() as usize,
                limit: MAX_LUT_FILE_BYTES,
            });
        }
        let text = std::fs::read_to_string(path).map_err(|e| ColorError::Io(e.to_string()))?;
        match path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("cube") => Self::parse_cube(&text),
            Some("3dl") => Self::parse_3dl(&text),
            _ => Err(ColorError::LutParse(
                "unsupported LUT extension (expected .cube or .3dl)".to_owned(),
            )),
        }
    }

    /// Applies the LUT via trilinear interpolation. Input/output are normalized `[0,1]` RGB.
    #[must_use]
    pub fn apply_rgb(&self, rgb: [f32; 3]) -> [f32; 3] {
        let n = self.size;
        if n < 2 || self.data.len() != n * n * n {
            return rgb;
        }
        let mut pos = [0.0_f32; 3];
        for c in 0..3 {
            let span = self.domain_max[c] - self.domain_min[c];
            pos[c] = ((rgb[c] - self.domain_min[c]) / span).clamp(0.0, 1.0) * (n - 1) as f32;
        }
        let i0 = [
            pos[0].floor() as usize,
            pos[1].floor() as usize,
            pos[2].floor() as usize,
        ];
        let i1 = [
            (i0[0] + 1).min(n - 1),
            (i0[1] + 1).min(n - 1),
            (i0[2] + 1).min(n - 1),
        ];
        let f = [
            pos[0] - i0[0] as f32,
            pos[1] - i0[1] as f32,
            pos[2] - i0[2] as f32,
        ];
        let at = |r: usize, g: usize, b: usize| -> [f32; 3] {
            self.data
                .get((b * n + g) * n + r)
                .copied()
                .unwrap_or([0.0; 3])
        };
        let mut out = [0.0_f32; 3];
        for (c, slot) in out.iter_mut().enumerate() {
            let c00 = at(i0[0], i0[1], i0[2])[c] * (1.0 - f[0]) + at(i1[0], i0[1], i0[2])[c] * f[0];
            let c10 = at(i0[0], i1[1], i0[2])[c] * (1.0 - f[0]) + at(i1[0], i1[1], i0[2])[c] * f[0];
            let c01 = at(i0[0], i0[1], i1[2])[c] * (1.0 - f[0]) + at(i1[0], i0[1], i1[2])[c] * f[0];
            let c11 = at(i0[0], i1[1], i1[2])[c] * (1.0 - f[0]) + at(i1[0], i1[1], i1[2])[c] * f[0];
            let c0 = c00 * (1.0 - f[1]) + c10 * f[1];
            let c1 = c01 * (1.0 - f[1]) + c11 * f[1];
            *slot = (c0 * (1.0 - f[2]) + c1 * f[2]).clamp(0.0, 1.0);
        }
        out
    }
}

fn parse_cube_triplet(line: &str, line_no: usize) -> Result<[f32; 3], ColorError> {
    parse_cube_triplet_tokens(line.split_whitespace(), line_no)
}

fn parse_cube_triplet_tokens<'a>(
    tokens: impl Iterator<Item = &'a str>,
    line_no: usize,
) -> Result<[f32; 3], ColorError> {
    let values: Vec<f32> = tokens
        .map(|s| s.parse::<f32>())
        .collect::<Result<_, _>>()
        .map_err(|_| ColorError::LutParse(format!("line {}: invalid float", line_no + 1)))?;
    if values.len() != 3 || values.iter().any(|v| !v.is_finite()) {
        return Err(ColorError::LutParse(format!(
            "line {}: expected 3 finite floats",
            line_no + 1
        )));
    }
    Ok([values[0], values[1], values[2]])
}

fn sample_1d(rows: &[[f32; 3]], channel: usize, t: f32) -> f32 {
    if rows.is_empty() {
        return t;
    }
    let pos = t.clamp(0.0, 1.0) * (rows.len() - 1) as f32;
    let i0 = pos.floor() as usize;
    let i1 = (i0 + 1).min(rows.len() - 1);
    let f = pos - i0 as f32;
    rows[i0][channel] * (1.0 - f) + rows[i1][channel] * f
}

/// Complete CPU color pipeline: sRGB decode → working space → grade → LUT → sRGB encode.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ColorPipeline {
    pub working_space: WorkingSpace,
    pub grade: ColorGrade,
    pub lut: Option<Lut3d>,
}

impl ColorPipeline {
    #[must_use]
    pub fn is_identity(&self) -> bool {
        self.working_space == WorkingSpace::LinearRec709
            && self.lut.is_none()
            && (self.grade.lift.abs() < f32::EPSILON
                && self.grade.gamma.abs() < f32::EPSILON
                && (self.grade.gain - 1.0).abs() < f32::EPSILON
                && self.grade.offset.abs() < f32::EPSILON
                && (self.grade.contrast - 1.0).abs() < f32::EPSILON
                && (self.grade.saturation - 1.0).abs() < f32::EPSILON)
    }

    /// Grades one 8-bit RGBA pixel.
    #[must_use]
    pub fn process_pixel(&self, rgba: [u8; 4]) -> [u8; 4] {
        if self.is_identity() {
            return rgba;
        }
        let mut working = decode_to_working([rgba[0], rgba[1], rgba[2]], self.working_space);
        working = grade_working_rgb(working, &self.grade, self.working_space);
        if let Some(lut) = &self.lut {
            let rec = match self.working_space {
                WorkingSpace::LinearRec709 => working,
                WorkingSpace::AcesCg => acescg_to_rec709(working),
            };
            // LUTs operate on display-referred sRGB-encoded values.
            let encoded = [
                linear_to_srgb(rec[0]),
                linear_to_srgb(rec[1]),
                linear_to_srgb(rec[2]),
            ];
            let mapped = lut.apply_rgb(encoded);
            working = decode_to_working(
                [
                    (mapped[0] * 255.0).round() as u8,
                    (mapped[1] * 255.0).round() as u8,
                    (mapped[2] * 255.0).round() as u8,
                ],
                self.working_space,
            );
        }
        let out = encode_from_working(working, self.working_space);
        [out[0], out[1], out[2], rgba[3]]
    }

    /// Applies the pipeline to an entire RGBA image using parallel workers.
    pub fn process_image(&self, image: &RgbaImage) -> RgbaImage {
        if self.is_identity() {
            return image.clone();
        }
        use rayon::prelude::*;
        let mut out = image.clone();
        out.data.par_chunks_exact_mut(4).for_each(|px| {
            let mapped = self.process_pixel([px[0], px[1], px[2], px[3]]);
            px.copy_from_slice(&mapped);
        });
        out
    }
}

/// Applies only a grade (linear Rec.709 working space).
#[must_use]
pub fn apply_grade_rgba(image: &RgbaImage, grade: &ColorGrade) -> RgbaImage {
    ColorPipeline {
        working_space: WorkingSpace::LinearRec709,
        grade: grade.clone(),
        lut: None,
    }
    .process_image(image)
}

/// Real-pixel scope analysis for RGB parade, luma histogram and waveform.
#[derive(Debug, Clone, PartialEq)]
pub struct ScopeData {
    pub columns: usize,
    pub red: Vec<f32>,
    pub green: Vec<f32>,
    pub blue: Vec<f32>,
    pub luma_waveform: Vec<f32>,
    pub luma_histogram: [u32; 256],
    pub min_rgb: [u8; 3],
    pub max_rgb: [u8; 3],
    pub average_rgb: [u8; 3],
}

impl ScopeData {
    /// Computes scopes by sampling real image pixels into `columns` horizontal bins (max per bin).
    #[must_use]
    pub fn from_image(image: &RgbaImage, columns: usize) -> Self {
        let cols = columns.clamp(1, 2048);
        let mut red = vec![0.0_f32; cols];
        let mut green = vec![0.0_f32; cols];
        let mut blue = vec![0.0_f32; cols];
        let mut luma_waveform = vec![0.0_f32; cols];
        let mut luma_histogram = [0_u32; 256];
        let mut min_rgb = [255_u8; 3];
        let mut max_rgb = [0_u8; 3];
        let mut sum = [0_u64; 3];
        let w = image.width as usize;
        let pixel_count = w.saturating_mul(image.height as usize);
        if pixel_count == 0 || image.data.len() < pixel_count * 4 {
            return Self {
                columns: cols,
                red,
                green,
                blue,
                luma_waveform,
                luma_histogram,
                min_rgb: [0; 3],
                max_rgb: [0; 3],
                average_rgb: [0; 3],
            };
        }
        let x_step = (w / cols).max(1);
        let y_step = ((image.height as usize) / 256).max(1);
        for y in (0..image.height as usize).step_by(y_step) {
            for x in (0..w).step_by(x_step) {
                let o = (y * w + x) * 4;
                let r = image.data[o];
                let g = image.data[o + 1];
                let b = image.data[o + 2];
                let col = (x / x_step).min(cols - 1);
                red[col] = red[col].max(f32::from(r) / 255.0);
                green[col] = green[col].max(f32::from(g) / 255.0);
                blue[col] = blue[col].max(f32::from(b) / 255.0);
                let luma = (0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b))
                    .round()
                    .clamp(0.0, 255.0) as usize;
                luma_waveform[col] = luma_waveform[col].max(luma as f32 / 255.0);
                luma_histogram[luma] = luma_histogram[luma].saturating_add(1);
                let channels = [r, g, b];
                let sums = [
                    sum[0] + u64::from(r),
                    sum[1] + u64::from(g),
                    sum[2] + u64::from(b),
                ];
                sum = sums;
                for c in 0..3 {
                    min_rgb[c] = min_rgb[c].min(channels[c]);
                    max_rgb[c] = max_rgb[c].max(channels[c]);
                }
            }
        }
        let sampled = ((image.height as usize).div_ceil(y_step) * w.div_ceil(x_step)).max(1) as u64;
        Self {
            columns: cols,
            red,
            green,
            blue,
            luma_waveform,
            luma_histogram,
            min_rgb,
            max_rgb,
            average_rgb: [
                (sum[0] / sampled).min(255) as u8,
                (sum[1] / sampled).min(255) as u8,
                (sum[2] / sampled).min(255) as u8,
            ],
        }
    }
}

/// Simplified OpenColorIO config metadata (roles, displays, colorspaces) parsed from readable YAML.
/// Full OCIO transform graphs/baking remain a TODO; LUT files referenced by the config can be loaded
/// with [`Lut3d::load`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OcioConfigInfo {
    pub version: String,
    pub roles: Vec<(String, String)>,
    pub displays: Vec<String>,
    pub colorspaces: Vec<String>,
    pub is_aces: bool,
}

/// Parses the top-level structure of an OCIO `config.ocio` text without executing anything.
pub fn parse_ocio_config(text: &str) -> Result<OcioConfigInfo, ColorError> {
    if text.len() > 4 * 1024 * 1024 {
        return Err(ColorError::LutParse(
            "OCIO config exceeds 4 MiB limit".to_owned(),
        ));
    }
    let mut info = OcioConfigInfo::default();
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        None,
        Roles,
        Displays,
        Colorspaces,
        Other,
    }
    let mut section = Section::None;
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("");
        if line.trim().is_empty() {
            continue;
        }
        let indent = line.chars().take_while(|c| *c == ' ').count();
        let trimmed = line.trim();
        if indent == 0 && trimmed.ends_with(':') {
            let key = trimmed.trim_end_matches(':').trim();
            section = match key {
                "roles" => Section::Roles,
                "displays" => Section::Displays,
                "colorspaces" => Section::Colorspaces,
                "ocio_profile_version" => Section::None,
                _ => Section::Other,
            };
            if key == "ocio_profile_version" {
                info.version = "set-below".to_owned();
            }
            continue;
        }
        if indent == 0 {
            if let Some((k, v)) = trimmed.split_once(':') {
                if k.trim() == "ocio_profile_version" {
                    info.version = v.trim().trim_matches('"').to_owned();
                }
                section = Section::None;
            }
            continue;
        }
        match section {
            Section::Roles => {
                if let Some((role, target)) = trimmed.split_once(':') {
                    let role = role.trim().trim_matches('"').to_owned();
                    let target = target
                        .trim()
                        .trim_matches('"')
                        .trim_start_matches('!')
                        .to_owned();
                    if !role.is_empty() && !target.is_empty() {
                        info.roles.push((role, target));
                    }
                }
            }
            Section::Displays => {
                if indent == 2 && trimmed.ends_with(':') {
                    let name = trimmed
                        .trim_end_matches(':')
                        .trim()
                        .trim_matches('"')
                        .to_owned();
                    if !name.is_empty() {
                        info.displays.push(name);
                    }
                }
            }
            Section::Colorspaces => {
                if indent == 2 && trimmed.ends_with(':') {
                    let name = trimmed
                        .trim_end_matches(':')
                        .trim()
                        .trim_matches('"')
                        .to_owned();
                    if !name.is_empty() {
                        info.colorspaces.push(name);
                    }
                }
            }
            Section::None | Section::Other => {
                if let Some((k, _)) = trimmed.split_once(':')
                    && k.trim() == "ocio_profile_version"
                {
                    info.version = trimmed
                        .split_once(':')
                        .map(|(_, v)| v.trim().trim_matches('"').to_owned())
                        .unwrap_or_default();
                }
            }
        }
    }
    let lower = text.to_ascii_lowercase();
    info.is_aces = lower.contains("acescg") || lower.contains("aces_") || lower.contains("aces 1");
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(a: [f32; 3], b: [f32; 3], eps: f32) -> bool {
        (a[0] - b[0]).abs() <= eps && (a[1] - b[1]).abs() <= eps && (a[2] - b[2]).abs() <= eps
    }

    #[test]
    fn cube_identity_lut_preserves_values() -> Result<(), ColorError> {
        let cube = "\
# Identity 2x2x2 cube
TITLE \"Identity 2\"
DOMAIN_MIN 0.0 0.0 0.0
DOMAIN_MAX 1.0 1.0 1.0
LUT_3D_SIZE 2
0.0 0.0 0.0
1.0 0.0 0.0
0.0 1.0 0.0
1.0 1.0 0.0
0.0 0.0 1.0
1.0 0.0 1.0
0.0 1.0 1.0
1.0 1.0 1.0
";
        let lut = Lut3d::parse_cube(cube)?;
        assert_eq!(lut.title, "Identity 2");
        assert_eq!(lut.size, 2);
        assert_eq!(lut.data.len(), 8);

        for sample in [
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.25, 0.5, 0.75],
            [0.5, 0.5, 0.5],
        ] {
            let out = lut.apply_rgb(sample);
            assert!(
                approx_eq(out, sample, 1e-5),
                "expected {sample:?}, got {out:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn cube_inverted_lut_inverts_values() -> Result<(), ColorError> {
        let cube = "\
TITLE \"Invert 2\"
LUT_3D_SIZE 2
1.0 1.0 1.0
0.0 1.0 1.0
1.0 0.0 1.0
0.0 0.0 1.0
1.0 1.0 0.0
0.0 1.0 0.0
1.0 0.0 0.0
0.0 0.0 0.0
";
        let lut = Lut3d::parse_cube(cube)?;
        assert_eq!(lut.title, "Invert 2");
        assert_eq!(lut.size, 2);

        let cases = [
            ([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]),
            ([1.0, 1.0, 1.0], [0.0, 0.0, 0.0]),
            ([1.0, 0.0, 0.0], [0.0, 1.0, 1.0]),
            ([0.2, 0.5, 0.8], [0.8, 0.5, 0.2]),
        ];
        for (input, expected) in cases {
            let out = lut.apply_rgb(input);
            assert!(
                approx_eq(out, expected, 1e-5),
                "input {input:?}: expected {expected:?}, got {out:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn cube_1d_inverted_and_custom_domain() -> Result<(), ColorError> {
        let cube_1d = "\
TITLE \"Invert 1D\"
LUT_1D_SIZE 2
1.0 1.0 1.0
0.0 0.0 0.0
";
        let lut_1d = Lut3d::parse_cube(cube_1d)?;
        assert_eq!(lut_1d.size, 33);
        assert!(approx_eq(
            lut_1d.apply_rgb([0.25, 0.5, 0.75]),
            [0.75, 0.5, 0.25],
            1e-4
        ));

        let custom_domain = "\
LUT_3D_SIZE 2
DOMAIN_MIN 0.5 0.5 0.5
DOMAIN_MAX 1.0 1.0 1.0
0.0 0.0 0.0
1.0 0.0 0.0
0.0 1.0 0.0
1.0 1.0 0.0
0.0 0.0 1.0
1.0 0.0 1.0
0.0 1.0 1.0
1.0 1.0 1.0
";
        let lut_dom = Lut3d::parse_cube(custom_domain)?;
        assert!(approx_eq(
            lut_dom.apply_rgb([0.5, 0.5, 0.5]),
            [0.0, 0.0, 0.0],
            1e-5
        ));
        assert!(approx_eq(
            lut_dom.apply_rgb([0.75, 0.5, 1.0]),
            [0.5, 0.0, 1.0],
            1e-5
        ));
        Ok(())
    }

    #[test]
    fn cube_rejects_malformed_inputs() {
        assert!(Lut3d::parse_cube("0.0 0.0 0.0\n").is_err());
        assert!(Lut3d::parse_cube("LUT_3D_SIZE 2\n0.0 0.0 0.0\n").is_err());
        assert!(
            Lut3d::parse_cube(
                "LUT_3D_SIZE 2\nDOMAIN_MIN 1.0 0.0 0.0\nDOMAIN_MAX 0.5 1.0 1.0\n\
                 0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n"
            )
            .is_err()
        );
    }

    #[test]
    fn three_dl_identity_and_inverted() -> Result<(), ColorError> {
        let id_3dl = "\
3DMESH
# 12-bit identity 2x2x2
0 0 0
4095 0 0
0 4095 0
4095 4095 0
0 0 4095
4095 0 4095
0 4095 4095
4095 4095 4095
";
        let id_lut = Lut3d::parse_3dl(id_3dl)?;
        assert_eq!(id_lut.size, 2);
        assert!(approx_eq(
            id_lut.apply_rgb([0.25, 0.5, 0.75]),
            [0.25, 0.5, 0.75],
            1e-5
        ));

        let inv_3dl = "\
3DLUTCONFIG
4095 4095 4095
0 4095 4095
4095 0 4095
0 0 4095
4095 4095 0
0 4095 0
4095 0 0
0 0 0
";
        let inv_lut = Lut3d::parse_3dl(inv_3dl)?;
        assert_eq!(inv_lut.size, 2);
        assert!(approx_eq(
            inv_lut.apply_rgb([0.0, 0.25, 1.0]),
            [1.0, 0.75, 0.0],
            1e-5
        ));

        assert!(Lut3d::parse_3dl("0 0 0\n1 1 1\n").is_err());
        assert!(Lut3d::parse_3dl("0 0 0\n".repeat(9).as_str()).is_err());
        Ok(())
    }

    #[test]
    fn pipeline_applies_inverted_lut_and_preserves_alpha() -> Result<(), ColorError> {
        let inv_cube = "\
LUT_3D_SIZE 2
1.0 1.0 1.0
0.0 1.0 1.0
1.0 0.0 1.0
0.0 0.0 1.0
1.0 1.0 0.0
0.0 1.0 0.0
1.0 0.0 0.0
0.0 0.0 0.0
";
        let pipeline = ColorPipeline {
            working_space: WorkingSpace::LinearRec709,
            grade: ColorGrade::default(),
            lut: Some(Lut3d::parse_cube(inv_cube)?),
        };
        let out = pipeline.process_pixel([0, 255, 0, 128]);
        assert_eq!(out, [255, 0, 255, 128]);
        Ok(())
    }

    #[test]
    fn log_transfer_round_trip_and_monotonicity() {
        let samples = [
            0.0_f32,
            0.001,
            0.005,
            0.007_812_5,
            0.010_6,
            0.012,
            0.018_1,
            0.05,
            0.1,
            0.18,
            0.35,
            0.5,
            0.75,
            1.0,
        ];
        for transfer in LogTransfer::ALL {
            let mut prev_log = f32::NEG_INFINITY;
            let mut prev_lin = f32::NEG_INFINITY;
            for &x in &samples {
                let encoded = linear_to_log(x, transfer);
                let decoded = log_to_linear(encoded, transfer);
                assert!(
                    encoded.is_finite() && decoded.is_finite(),
                    "{transfer:?} non-finite for input {x}"
                );
                assert!(
                    (decoded - x).abs() < 1e-4,
                    "{transfer:?} round-trip failed for {x}: encoded={encoded}, decoded={decoded}"
                );
                assert!(
                    encoded >= prev_log,
                    "{transfer:?} encode not monotonic at {x}: {encoded} < {prev_log}"
                );
                assert!(
                    decoded >= prev_lin,
                    "{transfer:?} decode not monotonic at {x}: {decoded} < {prev_lin}"
                );
                prev_log = encoded;
                prev_lin = decoded;
            }
            assert_eq!(log_to_linear(f32::NAN, transfer), 0.0);
            assert_eq!(linear_to_log(f32::NAN, transfer), 0.0);
        }
    }

    #[test]
    fn log_transfer_serde_round_trip() -> Result<(), serde_json::Error> {
        for transfer in LogTransfer::ALL {
            let json = serde_json::to_string(&transfer)?;
            let back: LogTransfer = serde_json::from_str(&json)?;
            assert_eq!(back, transfer);
        }
        Ok(())
    }
}
