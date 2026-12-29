use eframe::egui::{Color32, CornerRadius, Painter, Pos2, Rect, Stroke, StrokeKind, Vec2};
use nle_core::Page;

/// Crisp monochrome geometric studio icons for bottom page navigation.
pub fn draw_page_icon(painter: &Painter, page: Page, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.44_f32;
    let s = Stroke::new(1.15_f32, color);
    let thin = Stroke::new(0.95_f32, color);
    match page {
        Page::Media => {
            // Layered media frame / bin glyph
            let outer = Rect::from_center_size(
                Pos2::new(center.x, center.y + 0.5_f32),
                Vec2::new(r * 2.1_f32, r * 1.45_f32),
            );
            painter.rect_stroke(outer, CornerRadius::same(1), s, StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(outer.left() + 1.0_f32, outer.top() - 2.0_f32),
                    Pos2::new(outer.right() - 1.0_f32, outer.top() - 2.0_f32),
                ],
                thin,
            );
            painter.line_segment(
                [
                    Pos2::new(outer.left() + 3.0_f32, outer.center().y + 1.0_f32),
                    Pos2::new(outer.right() - 3.0_f32, outer.center().y + 1.0_f32),
                ],
                thin,
            );
        }
        Page::Cut => {
            // Split filmstrip with razor vertical line
            let strip = Rect::from_center_size(center, Vec2::new(r * 2.1_f32, r * 1.35_f32));
            painter.rect_stroke(strip, CornerRadius::same(1), s, StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(center.x, strip.top() - 1.5_f32),
                    Pos2::new(center.x, strip.bottom() + 1.5_f32),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(strip.left() + 2.5_f32, strip.center().y),
                    Pos2::new(center.x - 2.0_f32, strip.center().y),
                ],
                thin,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x + 2.0_f32, strip.center().y),
                    Pos2::new(strip.right() - 2.5_f32, strip.center().y),
                ],
                thin,
            );
        }
        Page::Edit => {
            // Precision dual-track edit timeline glyph
            let y0 = center.y - r * 0.55_f32;
            let y1 = center.y;
            let y2 = center.y + r * 0.55_f32;
            painter.line_segment(
                [
                    Pos2::new(center.x - r, y0),
                    Pos2::new(center.x + r * 0.55_f32, y0),
                ],
                Stroke::new(1.5_f32, color),
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.65_f32, y1),
                    Pos2::new(center.x + r, y1),
                ],
                Stroke::new(1.5_f32, color),
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.85_f32, y2),
                    Pos2::new(center.x + r * 0.75_f32, y2),
                ],
                Stroke::new(1.5_f32, color),
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - 0.5_f32, center.y - r * 0.9_f32),
                    Pos2::new(center.x - 0.5_f32, center.y + r * 0.9_f32),
                ],
                thin,
            );
        }
        Page::Fusion => {
            // Minimalist compositor node spark / diamond graph
            let p0 = Pos2::new(center.x - r * 0.85_f32, center.y + r * 0.35_f32);
            let p1 = Pos2::new(center.x, center.y - r * 0.55_f32);
            let p2 = Pos2::new(center.x + r * 0.85_f32, center.y + r * 0.35_f32);
            painter.line_segment([p0, p1], s);
            painter.line_segment([p1, p2], s);
            for pt in [p0, p1, p2] {
                painter.rect_filled(
                    Rect::from_center_size(pt, Vec2::splat(2.8_f32)),
                    CornerRadius::ZERO,
                    color,
                );
            }
        }
        Page::Color => {
            // Interlocked tri-ring color wheels glyph
            for ang in [-1.57_f32, 0.52_f32, 2.61_f32] {
                let p = Pos2::new(
                    center.x + ang.cos() * r * 0.45_f32,
                    center.y + ang.sin() * r * 0.45_f32,
                );
                painter.circle_stroke(p, r * 0.42_f32, thin);
            }
        }
        Page::Fairlight => {
            // Audio console fader/meter glyph
            for (dx, h) in [
                (-0.72_f32, 0.45_f32),
                (-0.24_f32, 0.88_f32),
                (0.24_f32, 0.64_f32),
                (0.72_f32, 0.36_f32),
            ] {
                let x = center.x + dx * r;
                painter.line_segment(
                    [
                        Pos2::new(x, center.y - h * r),
                        Pos2::new(x, center.y + h * r),
                    ],
                    Stroke::new(1.3_f32, color),
                );
            }
        }
        Page::Deliver => {
            // Clean render-out tray + upward arrow glyph
            let tray = Rect::from_center_size(
                Pos2::new(center.x, center.y + r * 0.3_f32),
                Vec2::new(r * 1.9_f32, r * 1.0_f32),
            );
            painter.line_segment([tray.left_top(), tray.left_bottom()], s);
            painter.line_segment([tray.left_bottom(), tray.right_bottom()], s);
            painter.line_segment([tray.right_bottom(), tray.right_top()], s);
            painter.line_segment(
                [
                    Pos2::new(center.x, center.y + r * 0.25_f32),
                    Pos2::new(center.x, center.y - r * 0.85_f32),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - 2.6_f32, center.y - r * 0.45_f32),
                    Pos2::new(center.x, center.y - r * 0.85_f32),
                ],
                thin,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x + 2.6_f32, center.y - r * 0.45_f32),
                    Pos2::new(center.x, center.y - r * 0.85_f32),
                ],
                thin,
            );
        }
        Page::Plugins => {
            // Modular plug-in glyph: socket body with two prongs and a center pin
            let body = Rect::from_center_size(
                Pos2::new(center.x, center.y + r * 0.25_f32),
                Vec2::new(r * 1.55_f32, r * 1.15_f32),
            );
            painter.rect_stroke(body, CornerRadius::same(2), s, StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.38_f32, body.top()),
                    Pos2::new(center.x - r * 0.38_f32, body.top() - r * 0.5_f32),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x + r * 0.38_f32, body.top()),
                    Pos2::new(center.x + r * 0.38_f32, body.top() - r * 0.5_f32),
                ],
                s,
            );
            painter.circle_filled(
                Pos2::new(center.x, center.y + r * 0.25_f32),
                r * 0.22_f32,
                color,
            );
        }
    }
}

/// Embedded-audio music-note badge for Media Pool clip thumbnails.
#[allow(dead_code)]
pub fn draw_badge_audio_note(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.4_f32;
    let stem_x = center.x + r * 0.35_f32;
    painter.circle_filled(
        Pos2::new(center.x - r * 0.15_f32, center.y + r * 0.55_f32),
        r * 0.36_f32,
        color,
    );
    painter.line_segment(
        [
            Pos2::new(stem_x, center.y + r * 0.5_f32),
            Pos2::new(stem_x, center.y - r * 0.85_f32),
        ],
        Stroke::new(1.3_f32, color),
    );
    painter.line_segment(
        [
            Pos2::new(stem_x, center.y - r * 0.85_f32),
            Pos2::new(stem_x + r * 0.65_f32, center.y - r * 0.45_f32),
        ],
        Stroke::new(1.3_f32, color),
    );
}

/// Linked A/V chain-link badge rendered on synchronized video/audio clips.
#[allow(dead_code)]
pub fn draw_badge_link(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.1_f32, color);
    let r = size * 0.28_f32;
    let left = Rect::from_center_size(
        Pos2::new(center.x - r * 0.65_f32, center.y),
        Vec2::new(r * 1.9_f32, r * 1.15_f32),
    );
    let right = Rect::from_center_size(
        Pos2::new(center.x + r * 0.65_f32, center.y),
        Vec2::new(r * 1.9_f32, r * 1.15_f32),
    );
    painter.rect_stroke(left, CornerRadius::same(2), s, StrokeKind::Inside);
    painter.rect_stroke(right, CornerRadius::same(2), s, StrokeKind::Inside);
}

/// FX sparkle diamond badge indicating an attached node graph.
#[allow(dead_code)]
pub fn draw_badge_fx(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.46_f32;
    let pts = vec![
        Pos2::new(center.x, center.y - r),
        Pos2::new(center.x + r * 0.3_f32, center.y - r * 0.3_f32),
        Pos2::new(center.x + r, center.y),
        Pos2::new(center.x + r * 0.3_f32, center.y + r * 0.3_f32),
        Pos2::new(center.x, center.y + r),
        Pos2::new(center.x - r * 0.3_f32, center.y + r * 0.3_f32),
        Pos2::new(center.x - r, center.y),
        Pos2::new(center.x - r * 0.3_f32, center.y - r * 0.3_f32),
    ];
    painter.add(eframe::egui::Shape::convex_polygon(
        pts,
        color,
        Stroke::NONE,
    ));
}

/// Active-timeline top-left red check-mark corner badge.
#[allow(dead_code)]
pub fn draw_badge_active_check(painter: &Painter, rect: Rect, color: Color32) {
    let s = 14.0_f32;
    let tri = vec![
        rect.left_top(),
        Pos2::new(rect.left() + s, rect.top()),
        Pos2::new(rect.left(), rect.top() + s),
    ];
    painter.add(eframe::egui::Shape::convex_polygon(
        tri,
        color,
        Stroke::NONE,
    ));
    let ck = Stroke::new(1.2_f32, Color32::WHITE);
    painter.line_segment(
        [
            Pos2::new(rect.left() + 2.2_f32, rect.top() + 5.0_f32),
            Pos2::new(rect.left() + 4.2_f32, rect.top() + 7.2_f32),
        ],
        ck,
    );
    painter.line_segment(
        [
            Pos2::new(rect.left() + 4.2_f32, rect.top() + 7.2_f32),
            Pos2::new(rect.left() + 7.8_f32, rect.top() + 2.8_f32),
        ],
        ck,
    );
}

/// Studio transport glyph types shared across all 8 page viewers.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportIcon {
    Play,
    Pause,
    Stop,
    JumpStart,
    JumpEnd,
}

/// Draws a crisp monochrome transport control icon centered at `center`.
#[allow(dead_code)]
pub fn draw_transport_icon(
    painter: &Painter,
    icon: TransportIcon,
    center: Pos2,
    size: f32,
    color: Color32,
) {
    let r = size * 0.38_f32;
    match icon {
        TransportIcon::Play => {
            let pts = vec![
                Pos2::new(center.x - r * 0.65_f32, center.y - r),
                Pos2::new(center.x + r, center.y),
                Pos2::new(center.x - r * 0.65_f32, center.y + r),
            ];
            painter.add(eframe::egui::Shape::convex_polygon(
                pts,
                color,
                Stroke::NONE,
            ));
        }
        TransportIcon::Pause => {
            let bar = Vec2::new(r * 0.45_f32, r * 1.9_f32);
            painter.rect_filled(
                Rect::from_center_size(Pos2::new(center.x - r * 0.45_f32, center.y), bar),
                CornerRadius::ZERO,
                color,
            );
            painter.rect_filled(
                Rect::from_center_size(Pos2::new(center.x + r * 0.45_f32, center.y), bar),
                CornerRadius::ZERO,
                color,
            );
        }
        TransportIcon::Stop => {
            painter.rect_filled(
                Rect::from_center_size(center, Vec2::splat(r * 1.7_f32)),
                CornerRadius::ZERO,
                color,
            );
        }
        TransportIcon::JumpStart => {
            painter.rect_filled(
                Rect::from_center_size(
                    Pos2::new(center.x - r * 0.75_f32, center.y),
                    Vec2::new(1.8_f32, r * 1.9_f32),
                ),
                CornerRadius::ZERO,
                color,
            );
            let pts = vec![
                Pos2::new(center.x + r * 0.85_f32, center.y - r * 0.9_f32),
                Pos2::new(center.x - r * 0.45_f32, center.y),
                Pos2::new(center.x + r * 0.85_f32, center.y + r * 0.9_f32),
            ];
            painter.add(eframe::egui::Shape::convex_polygon(
                pts,
                color,
                Stroke::NONE,
            ));
        }
        TransportIcon::JumpEnd => {
            painter.rect_filled(
                Rect::from_center_size(
                    Pos2::new(center.x + r * 0.75_f32, center.y),
                    Vec2::new(1.8_f32, r * 1.9_f32),
                ),
                CornerRadius::ZERO,
                color,
            );
            let pts = vec![
                Pos2::new(center.x - r * 0.85_f32, center.y - r * 0.9_f32),
                Pos2::new(center.x + r * 0.45_f32, center.y),
                Pos2::new(center.x - r * 0.85_f32, center.y + r * 0.9_f32),
            ];
            painter.add(eframe::egui::Shape::convex_polygon(
                pts,
                color,
                Stroke::NONE,
            ));
        }
    }
}
