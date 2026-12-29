//! Vector and motion title rendering without unsafe native dependencies:
//! - Safe SVG subset rasterizer (`rect`, `circle`, `ellipse`, `line`, `polygon`, simple `text`).
//! - Lottie JSON subset rasterizer (solid layers, rectangle/ellipse shape layers, transforms, opacity).
//! - SFNT (TTF/OTF) `name` table license metadata reader with explicit license-review warnings.

use crate::color::RgbaImage;
use quick_xml::Reader;
use quick_xml::events::Event;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::Path;

pub const MAX_TITLE_FILE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_TITLE_DIMENSION: u32 = 4096;
pub const MAX_FONT_FILE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TitleError {
    Io(String),
    TooLarge(String),
    InvalidDimensions(u32, u32),
    Xml(String),
    Json(String),
    Unsupported(String),
    Font(String),
}

impl fmt::Display for TitleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "title I/O error: {msg}"),
            Self::TooLarge(msg) => write!(f, "title payload too large: {msg}"),
            Self::InvalidDimensions(w, h) => write!(f, "title dimensions {w}x{h} are invalid"),
            Self::Xml(msg) => write!(f, "SVG parse error: {msg}"),
            Self::Json(msg) => write!(f, "Lottie JSON error: {msg}"),
            Self::Unsupported(msg) => write!(f, "unsupported title feature: {msg}"),
            Self::Font(msg) => write!(f, "font metadata error: {msg}"),
        }
    }
}

impl std::error::Error for TitleError {}

fn check_dims(width: u32, height: u32) -> Result<(), TitleError> {
    if width == 0 || height == 0 || width > MAX_TITLE_DIMENSION || height > MAX_TITLE_DIMENSION {
        return Err(TitleError::InvalidDimensions(width, height));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Rgba([u8; 4]);

fn parse_color(value: &str) -> Option<Rgba> {
    let v = value.trim();
    if v.eq_ignore_ascii_case("none") || v.eq_ignore_ascii_case("transparent") {
        return Some(Rgba([0, 0, 0, 0]));
    }
    let lower = v.to_ascii_lowercase();
    let named = match lower.as_str() {
        "white" => Some([255, 255, 255, 255]),
        "black" => Some([0, 0, 0, 255]),
        "red" => Some([255, 0, 0, 255]),
        "green" => Some([0, 128, 0, 255]),
        "blue" => Some([0, 0, 255, 255]),
        "yellow" => Some([255, 255, 0, 255]),
        "cyan" | "aqua" => Some([0, 255, 255, 255]),
        "magenta" | "fuchsia" => Some([255, 0, 255, 255]),
        "gray" | "grey" => Some([128, 128, 128, 255]),
        _ => None,
    };
    if let Some(rgba) = named {
        return Some(Rgba(rgba));
    }
    let hex = v.strip_prefix('#')?;
    let parse_hex = |s: &str| u8::from_str_radix(s, 16).ok();
    match hex.len() {
        3 => {
            let r = parse_hex(&hex[0..1])?;
            let g = parse_hex(&hex[1..2])?;
            let b = parse_hex(&hex[2..3])?;
            Some(Rgba([r * 17, g * 17, b * 17, 255]))
        }
        4 => {
            let r = parse_hex(&hex[0..1])?;
            let g = parse_hex(&hex[1..2])?;
            let b = parse_hex(&hex[2..3])?;
            let a = parse_hex(&hex[3..4])?;
            Some(Rgba([r * 17, g * 17, b * 17, a * 17]))
        }
        6 => Some(Rgba([
            parse_hex(&hex[0..2])?,
            parse_hex(&hex[2..4])?,
            parse_hex(&hex[4..6])?,
            255,
        ])),
        8 => Some(Rgba([
            parse_hex(&hex[0..2])?,
            parse_hex(&hex[2..4])?,
            parse_hex(&hex[4..6])?,
            parse_hex(&hex[6..8])?,
        ])),
        _ => None,
    }
}

fn parse_number(value: &str) -> Option<f32> {
    let trimmed = value.trim().trim_end_matches("px");
    if let Some(pct) = trimmed.strip_suffix('%') {
        return pct.trim().parse::<f32>().ok().map(|v| v / 100.0);
    }
    trimmed.parse::<f32>().ok()
}

fn blend_pixel(image: &mut RgbaImage, x: i32, y: i32, color: Rgba) {
    if x < 0 || y < 0 || x >= image.width as i32 || y >= image.height as i32 {
        return;
    }
    let a = f32::from(color.0[3]) / 255.0;
    if a <= 0.0 {
        return;
    }
    let dst = image.pixel(x as u32, y as u32);
    let mut out = [0_u8; 4];
    for c in 0..3 {
        out[c] = (f32::from(color.0[c]) * a + f32::from(dst[c]) * (1.0 - a))
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    out[3] = ((a + f32::from(dst[3]) / 255.0 * (1.0 - a)) * 255.0)
        .round()
        .clamp(0.0, 255.0) as u8;
    image.set_pixel(x as u32, y as u32, out);
}

fn fill_rect(image: &mut RgbaImage, x: f32, y: f32, w: f32, h: f32, color: Rgba) {
    let x0 = x.min(x + w).floor() as i32;
    let x1 = x.max(x + w).ceil() as i32;
    let y0 = y.min(y + h).floor() as i32;
    let y1 = y.max(y + h).ceil() as i32;
    for py in y0..y1 {
        for px in x0..x1 {
            blend_pixel(image, px, py, color);
        }
    }
}

fn fill_circle(image: &mut RgbaImage, cx: f32, cy: f32, rx: f32, ry: f32, color: Rgba) {
    if rx <= 0.0 || ry <= 0.0 {
        return;
    }
    let x0 = (cx - rx).floor() as i32;
    let x1 = (cx + rx).ceil() as i32;
    let y0 = (cy - ry).floor() as i32;
    let y1 = (cy + ry).ceil() as i32;
    for py in y0..=y1 {
        for px in x0..=x1 {
            let dx = (px as f32 + 0.5 - cx) / rx;
            let dy = (py as f32 + 0.5 - cy) / ry;
            if dx * dx + dy * dy <= 1.0 {
                blend_pixel(image, px, py, color);
            }
        }
    }
}

fn stroke_line(image: &mut RgbaImage, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, color: Rgba) {
    let radius = (width * 0.5).max(0.5);
    let steps = ((x2 - x1).abs().max((y2 - y1).abs()) * 2.0).ceil().max(1.0) as i32;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x = x1 + (x2 - x1) * t;
        let y = y1 + (y2 - y1) * t;
        fill_circle(image, x, y, radius, radius, color);
    }
}

fn parse_points(value: &str) -> Vec<(f32, f32)> {
    value
        .split_whitespace()
        .filter_map(|pair| {
            let (x, y) = pair.split_once(',')?;
            Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))
        })
        .collect()
}

fn fill_polygon(image: &mut RgbaImage, points: &[(f32, f32)], color: Rgba) {
    if points.len() < 3 {
        return;
    }
    let min_y = points
        .iter()
        .map(|p| p.1)
        .fold(f32::INFINITY, f32::min)
        .floor() as i32;
    let max_y = points
        .iter()
        .map(|p| p.1)
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil() as i32;
    let min_x = points
        .iter()
        .map(|p| p.0)
        .fold(f32::INFINITY, f32::min)
        .floor() as i32;
    let max_x = points
        .iter()
        .map(|p| p.0)
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil() as i32;
    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let (fx, fy) = (px as f32 + 0.5, py as f32 + 0.5);
            let mut inside = false;
            let mut j = points.len() - 1;
            for i in 0..points.len() {
                let (xi, yi) = points[i];
                let (xj, yj) = points[j];
                if ((yi > fy) != (yj > fy)) && (fx < (xj - xi) * (fy - yi) / (yj - yi) + xi) {
                    inside = !inside;
                }
                j = i;
            }
            if inside {
                blend_pixel(image, px, py, color);
            }
        }
    }
}

/// Minimal 5x7 glyph table for the SVG/Lottie text subset (uppercase ASCII + digits + basic punctuation).
fn glyph_rows(c: char) -> Option<[u8; 7]> {
    let rows: [u8; 7] = match c.to_ascii_uppercase() {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        ' ' => [0x00; 7],
        _ => return None,
    };
    Some(rows)
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    image: &mut RgbaImage,
    text: &str,
    x: f32,
    y: f32,
    size: f32,
    color: Rgba,
    scale_x: f32,
    scale_y: f32,
    off_x: f32,
    off_y: f32,
) {
    let scale = (size / 7.0).max(1.0);
    let glyph_w = 6.0 * scale;
    for (ci, ch) in text.chars().enumerate() {
        if ch == '\n' {
            continue;
        }
        let Some(rows) = glyph_rows(ch) else {
            continue;
        };
        let gx = x + ci as f32 * glyph_w;
        for (ry, row) in rows.iter().enumerate() {
            for cx in 0..5_u8 {
                if row & (0x10 >> cx) != 0 {
                    let px = (gx + f32::from(cx) * scale) * scale_x + off_x;
                    let py = (y + ry as f32 * scale) * scale_y + off_y;
                    let w = (scale * scale_x).ceil().max(1.0) as i32;
                    let h = (scale * scale_y).ceil().max(1.0) as i32;
                    fill_rect(image, px, py, w as f32, h as f32, color);
                }
            }
        }
    }
}

fn local_name(name: &[u8]) -> String {
    let text = String::from_utf8_lossy(name);
    text.rsplit(':').next().unwrap_or("").to_ascii_lowercase()
}

fn collect_svg_attrs(e: &quick_xml::events::BytesStart<'_>) -> BTreeMap<String, String> {
    let mut attrs = BTreeMap::new();
    for attr in e.attributes().flatten() {
        let key = local_name(attr.key.as_ref());
        let value = String::from_utf8_lossy(attr.value.as_ref()).into_owned();
        attrs.insert(key, value);
    }
    attrs
}

#[allow(clippy::too_many_arguments)]
fn handle_svg_start(
    e: &quick_xml::events::BytesStart<'_>,
    is_empty: bool,
    width: &mut f32,
    height: &mut f32,
    view_box: &mut Option<[f32; 4]>,
    shapes: &mut Vec<(String, BTreeMap<String, String>)>,
    depth: &mut usize,
    saw_root: &mut bool,
) -> Result<(), TitleError> {
    let name = local_name(e.name().as_ref());
    let attrs = collect_svg_attrs(e);
    match name.as_str() {
        "svg" => {
            if let Some(w) = attrs.get("width").and_then(|v| parse_number(v))
                && w > 1.0
            {
                *width = w;
            }
            if let Some(h) = attrs.get("height").and_then(|v| parse_number(v))
                && h > 1.0
            {
                *height = h;
            }
            if let Some(vb) = attrs.get("viewbox") {
                let nums: Vec<f32> = vb
                    .split_whitespace()
                    .filter_map(|s| s.parse::<f32>().ok())
                    .collect();
                if nums.len() == 4 && nums[2] > 0.0 && nums[3] > 0.0 {
                    *view_box = Some([nums[0], nums[1], nums[2], nums[3]]);
                }
            }
            *saw_root = true;
            if !is_empty {
                *depth += 1;
            }
        }
        "script" | "foreignobject" | "iframe" | "image" | "use" => {
            return Err(TitleError::Unsupported(format!(
                "SVG element <{name}> is not allowed in the safe rasterizer"
            )));
        }
        "rect" | "circle" | "ellipse" | "line" | "polygon" | "text" => {
            shapes.push((name, attrs));
            if !is_empty {
                *depth += 1;
            }
        }
        _ => {
            if !is_empty {
                *depth += 1;
            }
        }
    }
    Ok(())
}

/// Parses an SVG document into a bounded RGBA raster. External references, scripts and
/// `foreignObject` are rejected; unknown elements are ignored.
pub fn render_svg(svg: &str, out_width: u32, out_height: u32) -> Result<RgbaImage, TitleError> {
    if svg.len() > MAX_TITLE_FILE_BYTES {
        return Err(TitleError::TooLarge(format!(
            "SVG exceeds {MAX_TITLE_FILE_BYTES} bytes"
        )));
    }
    check_dims(out_width, out_height)?;
    let mut reader = Reader::from_str(svg);
    reader.config_mut().trim_text(true);
    let mut width = out_width as f32;
    let mut height = out_height as f32;
    let mut view_box: Option<[f32; 4]> = None;
    let mut shapes: Vec<(String, BTreeMap<String, String>)> = Vec::new();
    let mut depth = 0_usize;
    let mut text_buffer = String::new();
    let mut saw_root = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                handle_svg_start(
                    &e,
                    false,
                    &mut width,
                    &mut height,
                    &mut view_box,
                    &mut shapes,
                    &mut depth,
                    &mut saw_root,
                )?;
            }
            Ok(Event::Empty(e)) => {
                handle_svg_start(
                    &e,
                    true,
                    &mut width,
                    &mut height,
                    &mut view_box,
                    &mut shapes,
                    &mut depth,
                    &mut saw_root,
                )?;
            }
            Ok(Event::Text(t)) => {
                if depth > 0 {
                    let chunk = t.unescape().map(|c| c.into_owned()).unwrap_or_default();
                    if text_buffer.len() + chunk.len() <= 16_384 {
                        text_buffer.push_str(&chunk);
                    }
                }
            }
            Ok(Event::End(e)) => {
                let name = local_name(e.name().as_ref());
                if name == "text" {
                    if let Some((_, attrs)) = shapes.iter_mut().rev().find(|(n, _)| n == "text") {
                        attrs.insert("__text".to_owned(), text_buffer.trim().to_owned());
                    }
                    text_buffer.clear();
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(TitleError::Xml(err.to_string())),
            _ => {}
        }
    }
    if !saw_root {
        return Err(TitleError::Xml("missing <svg> root element".to_owned()));
    }
    let vb = view_box.unwrap_or([0.0, 0.0, width.max(1.0), height.max(1.0)]);
    let sx = out_width as f32 / vb[2];
    let sy = out_height as f32 / vb[3];
    let ox = -vb[0] * sx;
    let oy = -vb[1] * sy;
    let mut image = RgbaImage::new(out_width, out_height, [0, 0, 0, 0]);
    for (kind, attrs) in shapes {
        let num = |key: &str, default: f32| {
            attrs
                .get(key)
                .and_then(|v| parse_number(v))
                .unwrap_or(default)
        };
        let fill_color = || {
            attrs
                .get("fill")
                .and_then(|v| parse_color(v))
                .unwrap_or(Rgba([255, 255, 255, 255]))
        };
        let stroke_color = || {
            attrs
                .get("stroke")
                .and_then(|v| parse_color(v))
                .unwrap_or(Rgba([0, 0, 0, 0]))
        };
        let stroke_width = num("stroke-width", 1.0);
        match kind.as_str() {
            "rect" => {
                let x = num("x", 0.0) * sx + ox;
                let y = num("y", 0.0) * sy + oy;
                let w = num("width", 0.0) * sx;
                let h = num("height", 0.0) * sy;
                fill_rect(&mut image, x, y, w, h, fill_color());
                let sc = stroke_color();
                if sc.0[3] > 0 {
                    let sw = (stroke_width * sx.min(sy)).max(1.0);
                    stroke_line(&mut image, x, y, x + w, y, sw, sc);
                    stroke_line(&mut image, x + w, y, x + w, y + h, sw, sc);
                    stroke_line(&mut image, x + w, y + h, x, y + h, sw, sc);
                    stroke_line(&mut image, x, y + h, x, y, sw, sc);
                }
            }
            "circle" => {
                let cx = num("cx", 0.0) * sx + ox;
                let cy = num("cy", 0.0) * sy + oy;
                let r = num("r", 0.0);
                fill_circle(&mut image, cx, cy, r * sx, r * sy, fill_color());
            }
            "ellipse" => {
                let cx = num("cx", 0.0) * sx + ox;
                let cy = num("cy", 0.0) * sy + oy;
                fill_circle(
                    &mut image,
                    cx,
                    cy,
                    num("rx", 0.0) * sx,
                    num("ry", 0.0) * sy,
                    fill_color(),
                );
            }
            "line" => {
                let color = attrs
                    .get("stroke")
                    .and_then(|v| parse_color(v))
                    .unwrap_or(Rgba([255, 255, 255, 255]));
                let x1 = num("x1", 0.0) * sx + ox;
                let y1 = num("y1", 0.0) * sy + oy;
                let x2 = num("x2", 0.0) * sx + ox;
                let y2 = num("y2", 0.0) * sy + oy;
                stroke_line(
                    &mut image,
                    x1,
                    y1,
                    x2,
                    y2,
                    (stroke_width * sx.min(sy)).max(1.0),
                    color,
                );
            }
            "polygon" => {
                let pts: Vec<(f32, f32)> = attrs
                    .get("points")
                    .map(|v| {
                        parse_points(v)
                            .into_iter()
                            .map(|(x, y)| (x * sx + ox, y * sy + oy))
                            .collect()
                    })
                    .unwrap_or_default();
                if attrs
                    .get("fill")
                    .is_some_and(|v| v.eq_ignore_ascii_case("none"))
                {
                    let sc = stroke_color();
                    for pair in pts.windows(2) {
                        stroke_line(
                            &mut image,
                            pair[0].0,
                            pair[0].1,
                            pair[1].0,
                            pair[1].1,
                            stroke_width,
                            sc,
                        );
                    }
                } else {
                    fill_polygon(&mut image, &pts, fill_color());
                }
            }
            "text" => {
                let text = attrs.get("__text").map(String::as_str).unwrap_or("");
                let x = num("x", 0.0) * sx + ox;
                let y = num("y", 0.0) * sy + oy;
                let size = num("font-size", 16.0);
                draw_text(
                    &mut image,
                    text,
                    x,
                    y - size,
                    size,
                    fill_color(),
                    sx,
                    sy,
                    0.0,
                    0.0,
                );
            }
            _ => {}
        }
    }
    Ok(image)
}

/// Parses a `.svg` file (4 MiB limit) and rasterizes it.
pub fn load_svg_file(path: &Path, width: u32, height: u32) -> Result<RgbaImage, TitleError> {
    let meta = fs::metadata(path).map_err(|e| TitleError::Io(e.to_string()))?;
    if meta.len() as usize > MAX_TITLE_FILE_BYTES {
        return Err(TitleError::TooLarge(format!(
            "SVG file is {} bytes",
            meta.len()
        )));
    }
    let text = fs::read_to_string(path).map_err(|e| TitleError::Io(e.to_string()))?;
    render_svg(&text, width, height)
}

fn lottie_static(value: &Value) -> Option<f32> {
    if let Some(n) = value.as_f64() {
        return Some(n as f32);
    }
    let k = value.get("k")?;
    if let Some(arr) = k.as_array() {
        if let Some(first) = arr.first() {
            if let Some(n) = first.as_f64() {
                return Some(n as f32);
            }
            if let Some(s) = first.get("s") {
                if let Some(n) = s.as_f64() {
                    return Some(n as f32);
                }
                if let Some(arr) = s.as_array() {
                    return arr.first().and_then(Value::as_f64).map(|v| v as f32);
                }
            }
        }
        return None;
    }
    k.as_f64().map(|v| v as f32)
}

fn lottie_vec(value: &Value, default: [f32; 2]) -> [f32; 2] {
    let k = value.get("k").unwrap_or(value);
    if let Some(arr) = k.as_array() {
        if let (Some(x), Some(y)) = (
            arr.first().and_then(Value::as_f64),
            arr.get(1).and_then(Value::as_f64),
        ) {
            return [x as f32, y as f32];
        }
        if let Some(first) = arr.first() {
            if let Some(s) = first.get("s").and_then(Value::as_array) {
                if let (Some(x), Some(y)) = (
                    s.first().and_then(Value::as_f64),
                    s.get(1).and_then(Value::as_f64),
                ) {
                    return [x as f32, y as f32];
                }
            }
        }
    }
    default
}

fn lottie_color(value: &Value) -> Rgba {
    if let Some(hex) = value.as_str() {
        return parse_color(hex).unwrap_or(Rgba([255, 255, 255, 255]));
    }
    let k = value.get("k").unwrap_or(value);
    if let Some(arr) = k.as_array() {
        let r = arr
            .first()
            .and_then(Value::as_f64)
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        let g = arr
            .get(1)
            .and_then(Value::as_f64)
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        let b = arr
            .get(2)
            .and_then(Value::as_f64)
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        let a = arr
            .get(3)
            .and_then(Value::as_f64)
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        return Rgba([
            (r * 255.0).round() as u8,
            (g * 255.0).round() as u8,
            (b * 255.0).round() as u8,
            (a * 255.0).round() as u8,
        ]);
    }
    Rgba([255, 255, 255, 255])
}

/// Rasterizes a Lottie JSON subset: solid layers (`ty: 1`) and shape layers (`ty: 4`) containing
/// rectangle/ellipse shapes with solid fills, honoring static position/scale/opacity and layer order.
pub fn render_lottie(json: &str, out_width: u32, out_height: u32) -> Result<RgbaImage, TitleError> {
    if json.len() > MAX_TITLE_FILE_BYTES {
        return Err(TitleError::TooLarge(format!(
            "Lottie JSON exceeds {MAX_TITLE_FILE_BYTES} bytes"
        )));
    }
    check_dims(out_width, out_height)?;
    let root: Value = serde_json::from_str(json).map_err(|e| TitleError::Json(e.to_string()))?;
    let width = lottie_static(root.get("w").unwrap_or(&Value::Null))
        .unwrap_or(out_width as f32)
        .max(1.0);
    let height = lottie_static(root.get("h").unwrap_or(&Value::Null))
        .unwrap_or(out_height as f32)
        .max(1.0);
    let sx = out_width as f32 / width;
    let sy = out_height as f32 / height;
    let layers = root
        .get("layers")
        .and_then(Value::as_array)
        .ok_or_else(|| TitleError::Json("Lottie document has no layers array".to_owned()))?;
    if layers.len() > 2048 {
        return Err(TitleError::TooLarge(
            "Lottie document has more than 2048 layers".to_owned(),
        ));
    }
    let mut image = RgbaImage::new(out_width, out_height, [0, 0, 0, 0]);
    // Lottie renders layers in reverse array order (first layer is on top).
    for layer in layers.iter().rev() {
        let ty = layer.get("ty").and_then(Value::as_u64).unwrap_or(0);
        let ks = layer.get("ks");
        let pos = ks
            .and_then(|k| k.get("p"))
            .map(|p| lottie_vec(p, [width * 0.5, height * 0.5]))
            .unwrap_or([0.0, 0.0]);
        let anchor = ks
            .and_then(|k| k.get("a"))
            .map(|a| lottie_vec(a, [0.0, 0.0]))
            .unwrap_or([0.0, 0.0]);
        let scale = ks
            .and_then(|k| k.get("s"))
            .map(|s| lottie_vec(s, [100.0, 100.0]))
            .unwrap_or([100.0, 100.0]);
        let opacity = ks
            .and_then(|k| k.get("o"))
            .and_then(|o| lottie_static(if o.is_object() { o } else { &Value::Null }))
            .unwrap_or(100.0)
            .clamp(0.0, 100.0)
            / 100.0;
        if opacity <= 0.0 {
            continue;
        }
        let base_x = (pos[0] - anchor[0]) * sx;
        let base_y = (pos[1] - anchor[1]) * sy;
        let scale_x = (scale[0] / 100.0) * sx;
        let scale_y = (scale[1] / 100.0) * sy;
        match ty {
            1 => {
                // Solid layer: `sc` holds "#rrggbb"; `sw`/`sh` are the solid's pixel size.
                let color = layer
                    .get("sc")
                    .and_then(Value::as_str)
                    .and_then(parse_color)
                    .unwrap_or(Rgba([255, 255, 255, 255]));
                let color = Rgba([
                    color.0[0],
                    color.0[1],
                    color.0[2],
                    (f32::from(color.0[3]) * opacity) as u8,
                ]);
                let sw = lottie_static(layer.get("sw").unwrap_or(&Value::Null)).unwrap_or(width)
                    * scale_x;
                let sh = lottie_static(layer.get("sh").unwrap_or(&Value::Null)).unwrap_or(height)
                    * scale_y;
                fill_rect(&mut image, base_x, base_y, sw, sh, color);
            }
            4 => {
                let shapes = layer
                    .get("shapes")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for shape in shapes {
                    let sty = shape.get("ty").and_then(Value::as_str).unwrap_or("");
                    if !matches!(sty, "rc" | "el" | "gr") {
                        continue;
                    }
                    let (fill, items): (Option<Rgba>, Vec<&Value>) = if sty == "gr" {
                        let items: Vec<&Value> = shape
                            .get("it")
                            .and_then(Value::as_array)
                            .map(|arr| arr.iter().collect())
                            .unwrap_or_default();
                        let fill = items
                            .iter()
                            .find(|it| it.get("ty").and_then(Value::as_str) == Some("fl"))
                            .and_then(|it| it.get("c"))
                            .map(lottie_color)
                            .map(|c| {
                                Rgba([c.0[0], c.0[1], c.0[2], (f32::from(c.0[3]) * opacity) as u8])
                            });
                        (fill, items)
                    } else {
                        let fill = shape
                            .get("fill")
                            .or_else(|| shape.get("c"))
                            .map(lottie_color)
                            .map(|c| {
                                Rgba([c.0[0], c.0[1], c.0[2], (f32::from(c.0[3]) * opacity) as u8])
                            });
                        (fill, vec![&shape])
                    };
                    let Some(fill) = fill else {
                        continue;
                    };
                    for item in items {
                        let ity = item.get("ty").and_then(Value::as_str).unwrap_or("");
                        let ipos = item
                            .get("p")
                            .map(|p| lottie_vec(p, [0.0, 0.0]))
                            .unwrap_or([0.0, 0.0]);
                        let cxp = base_x + ipos[0] * scale_x;
                        let cyp = base_y + ipos[1] * scale_y;
                        if ity == "rc" {
                            let size = item
                                .get("s")
                                .map(|s| lottie_vec(s, [0.0, 0.0]))
                                .unwrap_or([0.0, 0.0]);
                            let r = item
                                .get("r")
                                .and_then(lottie_static)
                                .unwrap_or(0.0)
                                .to_radians();
                            let half_w = 0.5 * size[0] * scale_x;
                            let half_h = 0.5 * size[1] * scale_y;
                            (if r.abs() < 1.0e-4 {
                                fill_rect(
                                    &mut image,
                                    cxp - half_w,
                                    cyp - half_h,
                                    half_w * 2.0,
                                    half_h * 2.0,
                                    fill,
                                );
                            } else {
                                let (s, c) = r.sin_cos();
                                let corners = [
                                    (-half_w, -half_h),
                                    (half_w, -half_h),
                                    (half_w, half_h),
                                    (-half_w, half_h),
                                ];
                                let pts: Vec<(f32, f32)> = corners
                                    .iter()
                                    .map(|(x, y)| (cxp + x * c - y * s, cyp + x * s + y * c))
                                    .collect();
                                fill_polygon(&mut image, &pts, fill);
                            });
                        } else if ity == "el" {
                            let size = item
                                .get("s")
                                .map(|s| lottie_vec(s, [0.0, 0.0]))
                                .unwrap_or([0.0, 0.0]);
                            fill_circle(
                                &mut image,
                                cxp,
                                cyp,
                                0.5 * size[0] * scale_x,
                                0.5 * size[1] * scale_y,
                                fill,
                            );
                        }
                    }
                }
            }
            2 => {
                // Image layers need an external decoder; flag instead of silently drawing a placeholder.
                return Err(TitleError::Unsupported(
                    "Lottie image layers (ty=2) are not supported; use vector or solid layers"
                        .to_owned(),
                ));
            }
            _ => {}
        }
    }
    Ok(image)
}

/// Parses a Lottie `.json` file with a 4 MiB limit.
pub fn load_lottie_file(path: &Path, width: u32, height: u32) -> Result<RgbaImage, TitleError> {
    let meta = fs::metadata(path).map_err(|e| TitleError::Io(e.to_string()))?;
    if meta.len() as usize > MAX_TITLE_FILE_BYTES {
        return Err(TitleError::TooLarge(format!(
            "Lottie file is {} bytes",
            meta.len()
        )));
    }
    let text = fs::read_to_string(path).map_err(|e| TitleError::Io(e.to_string()))?;
    render_lottie(&text, width, height)
}

/// License/attribution metadata extracted from a TTF/OTF `name` table.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct FontMetadata {
    pub family: String,
    pub full_name: String,
    pub copyright: String,
    pub license: String,
    pub license_url: String,
    /// True when the font does not embed a usable license string and must be reviewed before distribution.
    pub requires_license_review: bool,
}

impl FontMetadata {
    /// Human-readable warning suitable for the Plugins/Fonts UI.
    #[must_use]
    pub fn license_warning(&self) -> Option<String> {
        if self.license.trim().is_empty() {
            Some(format!(
                "Font '{}' has no embedded license metadata; verify distribution rights before exporting.",
                self.family
            ))
        } else if self.requires_license_review {
            Some(format!(
                "Font '{}' license '{}' is not confirmed open; review the font's license before use.",
                self.family, self.license
            ))
        } else {
            None
        }
    }
}

fn decode_utf16be(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&units)
        .trim_matches('\0')
        .trim()
        .to_owned()
}

/// Parses TTF/OTF bytes and extracts copyright/family/license fields from the OpenType `name` table.
pub fn parse_font_metadata(bytes: &[u8]) -> Result<FontMetadata, TitleError> {
    if bytes.len() > MAX_FONT_FILE_BYTES {
        return Err(TitleError::TooLarge(format!(
            "font exceeds {MAX_FONT_FILE_BYTES} bytes"
        )));
    }
    if bytes.len() < 12 {
        return Err(TitleError::Font("font file is too short".to_owned()));
    }
    let sfnt = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    if sfnt != 0x0001_0000
        && &bytes[0..4] != b"OTTO"
        && &bytes[0..4] != b"true"
        && &bytes[0..4] != b"ttcf"
    {
        return Err(TitleError::Font("unrecognised SFNT signature".to_owned()));
    }
    let num_tables = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    if num_tables > 512 {
        return Err(TitleError::Font("unreasonable SFNT table count".to_owned()));
    }
    let mut name_table: Option<(usize, usize)> = None;
    for i in 0..num_tables {
        let rec = 12 + i * 16;
        let Some(entry) = bytes.get(rec..rec + 16) else {
            return Err(TitleError::Font(
                "truncated SFNT table directory".to_owned(),
            ));
        };
        if &entry[0..4] == b"name" {
            let offset = u32::from_be_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
            let length = u32::from_be_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
            name_table = Some((offset, length));
            break;
        }
    }
    let Some((offset, length)) = name_table else {
        return Err(TitleError::Font("font has no 'name' table".to_owned()));
    };
    let table = bytes
        .get(offset..offset.saturating_add(length))
        .ok_or_else(|| TitleError::Font("'name' table lies outside the file".to_owned()))?;
    if table.len() < 6 {
        return Err(TitleError::Font("'name' table is truncated".to_owned()));
    }
    let count = u16::from_be_bytes([table[2], table[3]]) as usize;
    let strings_offset = u16::from_be_bytes([table[4], table[5]]) as usize;
    let mut best: BTreeMap<u16, (u8, String)> = BTreeMap::new();
    for i in 0..count {
        let rec = 6 + i * 12;
        let Some(r) = table.get(rec..rec + 12) else {
            break;
        };
        let platform = u16::from_be_bytes([r[0], r[1]]);
        let language = u16::from_be_bytes([r[4], r[5]]);
        let name_id = u16::from_be_bytes([r[6], r[7]]);
        let len = u16::from_be_bytes([r[8], r[9]]) as usize;
        let str_off = u16::from_be_bytes([r[10], r[11]]) as usize;
        if !matches!(name_id, 0 | 1 | 4 | 13 | 14) {
            continue;
        }
        let Some(raw) = table.get(strings_offset + str_off..strings_offset + str_off + len) else {
            continue;
        };
        let text = match platform {
            0 | 3 => decode_utf16be(raw),
            1 | 2 => raw
                .iter()
                .map(|&b| char::from(b))
                .collect::<String>()
                .trim()
                .to_owned(),
            _ => continue,
        };
        if text.is_empty() {
            continue;
        }
        // Prefer Windows English (0x0409), then any Windows/Unicode, then Macintosh.
        let quality = match (platform, language) {
            (3, 0x0409) | (0, 0) => 3_u8,
            (3, _) | (0, _) => 2,
            _ => 1,
        };
        let replace = best.get(&name_id).is_none_or(|(q, _)| quality > *q);
        if replace {
            best.insert(name_id, (quality, text));
        }
    }
    let get = |id: u16| best.get(&id).map(|(_, s)| s.clone()).unwrap_or_default();
    let family = get(1);
    let full_name = get(4);
    let license = get(13);
    let lower = license.to_ascii_lowercase();
    let requires_license_review = license.trim().is_empty()
        || lower.contains("all rights reserved")
        || lower.contains("unknown")
        || lower.contains("not specified");
    Ok(FontMetadata {
        family: if family.is_empty() {
            full_name.clone()
        } else {
            family
        },
        full_name,
        copyright: get(0),
        license,
        license_url: get(14),
        requires_license_review,
    })
}

/// Loads a TTF/OTF file (64 MiB limit) and extracts license metadata.
pub fn load_font_metadata(path: &Path) -> Result<FontMetadata, TitleError> {
    let meta = fs::metadata(path).map_err(|e| TitleError::Io(e.to_string()))?;
    if meta.len() as usize > MAX_FONT_FILE_BYTES {
        return Err(TitleError::TooLarge(format!(
            "font file is {} bytes",
            meta.len()
        )));
    }
    let bytes = fs::read(path).map_err(|e| TitleError::Io(e.to_string()))?;
    parse_font_metadata(&bytes)
}

/// Built-in sample SVG used by tests and the demo library.
#[must_use]
pub fn sample_svg() -> &'static str {
    "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"160\" height=\"90\" viewBox=\"0 0 160 90\"><rect x=\"0\" y=\"0\" width=\"160\" height=\"90\" fill=\"#101820\"/><circle cx=\"80\" cy=\"45\" r=\"26\" fill=\"#e5484d\"/><rect x=\"20\" y=\"20\" width=\"24\" height=\"12\" fill=\"white\"/><text x=\"20\" y=\"80\" font-size=\"14\" fill=\"#f5f5f5\">PRISMLAB</text></svg>"
}

/// Built-in sample Lottie document (solid + rectangle shape layer).
#[must_use]
pub fn sample_lottie() -> &'static str {
    r##"{"v":"5.7.0","w":160,"h":90,"fr":24,"ip":0,"op":48,"layers":[{"ty":4,"nm":"Shape","ks":{"p":{"k":[80,45]},"a":{"k":[0,0]},"s":{"k":[100,100]},"o":{"k":100}},"shapes":[{"ty":"gr","it":[{"ty":"rc","p":{"k":[0,0]},"s":{"k":[60,30]},"r":{"k":4}},{"ty":"fl","c":{"k":[0.24,0.75,0.45,1]}}]}]},{"ty":1,"nm":"BG","sc":"#102030","sw":160,"sh":90,"ks":{"p":{"k":[0,0]},"a":{"k":[0,0]},"s":{"k":[100,100]},"o":{"k":100}}}]}"##
}
