use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Margin, Stroke, Style,
    Visuals,
};
use std::sync::Arc;

// PrismLab neutral deep-charcoal studio palette
pub const BG_BAR: Color32 = Color32::from_rgb(27, 28, 32);
pub const BG_CANVAS: Color32 = Color32::from_rgb(22, 22, 25);
pub const BG_PANEL: Color32 = Color32::from_rgb(33, 34, 38);
pub const BG_PANEL_RAISED: Color32 = Color32::from_rgb(42, 43, 49);
pub const BG_HEADER: Color32 = Color32::from_rgb(27, 28, 32);
pub const BG_LANE: Color32 = Color32::from_rgb(26, 26, 30);
pub const BG_VIEWER: Color32 = Color32::from_rgb(17, 17, 19);
pub const BG_TAB_ACTIVE: Color32 = Color32::from_rgb(15, 15, 18);
pub const BORDER: Color32 = Color32::from_rgb(18, 18, 21);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(58, 60, 68);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(222, 222, 226);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(160, 162, 170);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(108, 110, 118);

pub const ACCENT_RED: Color32 = Color32::from_rgb(214, 75, 60);
#[allow(dead_code)]
pub const ACCENT_ORANGE: Color32 = Color32::from_rgb(232, 118, 54);
pub const ACCENT_BLUE: Color32 = Color32::from_rgb(122, 134, 150);
#[allow(dead_code)]
pub const ACCENT_CYAN: Color32 = Color32::from_rgb(86, 174, 212);
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(216, 138, 52);
pub const ACCENT_GREEN: Color32 = Color32::from_rgb(76, 168, 122);
#[allow(dead_code)]
pub const CLIP_VIDEO_BLUE: Color32 = Color32::from_rgb(64, 112, 152);
#[allow(dead_code)]
pub const CLIP_AUDIO_GREEN: Color32 = Color32::from_rgb(62, 128, 92);

/// Loads Windows native crisp UI fonts (`Segoe UI` + `Consolas`) with safe fallback.
pub fn install_studio_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts.font_data.insert(
            "segoe_ui".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
            fam.insert(0, "segoe_ui".to_owned());
        }
    }
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\consola.ttf") {
        fonts.font_data.insert(
            "consolas".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
            fam.insert(0, "consolas".to_owned());
        }
    }
    ctx.set_fonts(fonts);
}

#[must_use]
pub fn studio_style() -> Style {
    let mut style = Style::default();
    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG_PANEL;
    visuals.window_fill = BG_PANEL;
    visuals.extreme_bg_color = BG_VIEWER;
    visuals.faint_bg_color = BG_BAR;
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.window_corner_radius = CornerRadius::same(2);

    visuals.widgets.noninteractive.bg_fill = BG_BAR;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(2);

    visuals.widgets.inactive.bg_fill = Color32::from_rgb(50, 50, 58);
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(44, 44, 51);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_SECONDARY);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(62, 62, 70));
    visuals.widgets.inactive.corner_radius = CornerRadius::same(2);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(62, 62, 72);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(56, 56, 65);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(2);

    visuals.widgets.active.bg_fill = Color32::from_rgb(72, 72, 84);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.widgets.active.corner_radius = CornerRadius::same(2);

    visuals.selection.bg_fill = Color32::from_rgb(58, 58, 68);
    visuals.selection.stroke = Stroke::new(1.0_f32, Color32::from_rgb(120, 120, 134));

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(5.0_f32, 3.0_f32);
    style.spacing.button_padding = egui::vec2(6.0_f32, 2.5_f32);
    style.spacing.window_margin = Margin::same(8);
    style.spacing.slider_width = 104.0_f32;
    style
}

#[must_use]
pub fn parse_hex_color(hex: &str, fallback: Color32) -> Color32 {
    let trimmed = hex.trim_start_matches('#');
    if trimmed.len() != 6 {
        return fallback;
    }
    let Ok(r) = u8::from_str_radix(&trimmed[0..2], 16) else {
        return fallback;
    };
    let Ok(g) = u8::from_str_radix(&trimmed[2..4], 16) else {
        return fallback;
    };
    let Ok(b) = u8::from_str_radix(&trimmed[4..6], 16) else {
        return fallback;
    };
    Color32::from_rgb(r, g, b)
}
