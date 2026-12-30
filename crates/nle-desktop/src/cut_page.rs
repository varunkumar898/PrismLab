use crate::preview::PreviewTexture;
use crate::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2,
};
use nle_core::{Action, EditorEngine, EditorSnapshot, Timecode, Tool, TrackKind};

#[derive(Debug, Clone)]
enum CutDragPayload {
    MediaAsset {
        asset_id: u64,
        name: String,
        is_audio: bool,
    },
    Transition {
        name: String,
    },
    Title {
        name: String,
    },
    Effect {
        name: String,
    },
}

impl CutDragPayload {
    fn label(&self) -> &str {
        match self {
            Self::MediaAsset { name, .. }
            | Self::Transition { name }
            | Self::Title { name }
            | Self::Effect { name } => name.as_str(),
        }
    }

    fn tag(&self) -> &'static str {
        match self {
            Self::MediaAsset { .. } => "MEDIA",
            Self::Transition { .. } => "TRANSITION",
            Self::Title { .. } => "TITLE",
            Self::Effect { .. } => "FX",
        }
    }

    fn accent(&self) -> Color32 {
        match self {
            Self::MediaAsset { is_audio, .. } => {
                if *is_audio {
                    theme::ACCENT_GREEN
                } else {
                    theme::ACCENT_CYAN
                }
            }
            Self::Transition { .. } | Self::Effect { .. } => theme::ACCENT_AMBER,
            Self::Title { .. } => theme::ACCENT_CYAN,
        }
    }
}

#[derive(Debug, Clone)]
struct CutClipDrag {
    clip_id: u64,
    source_track_id: u64,
    source_kind: TrackKind,
    orig_start_frame: i64,
    grab_frame_offset: f32,
    current_start_frame: i64,
    target_track_id: u64,
    clip_name: String,
    duration_frames: i64,
}

#[derive(Debug)]
pub struct CutPageState {
    pub active_left_tab: usize, // 0=Media Pool, 1=Sync Bin, 2=Transitions, 3=Titles, 4=Effects, 5=Keyframes
    pub viewer_mode: usize,     // 0=Source Clip, 1=Source Tape, 2=Timeline
    pub show_mixer: bool,
    pub show_inspector: bool,
    pub loop_playback: bool,
    pub search_query: String,
    pub show_parameters: bool,
    pub timeline_zoom: f32,
    pub scroll_frames: f32,
    pub selected_asset_id: Option<u64>,
    pub pool_ratio: f32,
    pub upper_ratio: f32,
    pub meter_width: f32,
    pub params_height: f32,
    pub preview: PreviewTexture,
    active_drag: Option<CutDragPayload>,
    clip_drag: Option<CutClipDrag>,
}

impl Default for CutPageState {
    fn default() -> Self {
        Self::new()
    }
}

impl CutPageState {
    pub fn new() -> Self {
        Self {
            active_left_tab: 0,
            viewer_mode: 2,
            show_mixer: false,
            show_inspector: false,
            loop_playback: false,
            search_query: String::new(),
            show_parameters: true,
            timeline_zoom: 1.0_f32,
            scroll_frames: 0.0_f32,
            selected_asset_id: None,
            pool_ratio: 0.30_f32,
            upper_ratio: 0.48_f32,
            meter_width: 216.0_f32,
            params_height: 118.0_f32,
            preview: PreviewTexture::default(),
            active_drag: None,
            clip_drag: None,
        }
    }
}

pub fn draw_cut_toolbar(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    state: &mut CutPageState,
    snap: &EditorSnapshot,
) {
    ui.horizontal_centered(|ui| {
        let tabs = [
            "Media Pool",
            "Sync Bin",
            "Transitions",
            "Titles",
            "Effects",
            "Keyframes",
        ];
        for (i, label) in tabs.iter().enumerate() {
            let active = state.active_left_tab == i;
            let resp = ui
                .selectable_label(
                    active,
                    egui::RichText::new(*label).size(11.0_f32).color(if active {
                        Color32::WHITE
                    } else {
                        theme::TEXT_SECONDARY
                    }),
                )
                .on_hover_text(format!("Open {label} browser"));
            if resp.clicked() {
                state.active_left_tab = i;
            }
            if active {
                ui.painter().line_segment(
                    [
                        Pos2::new(resp.rect.left(), resp.rect.bottom() + 1.0_f32),
                        Pos2::new(resp.rect.right(), resp.rect.bottom() + 1.0_f32),
                    ],
                    Stroke::new(2.0_f32, theme::ACCENT_RED),
                );
            }
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .selectable_label(state.show_inspector, "Inspector")
                .clicked()
            {
                state.show_inspector = !state.show_inspector;
            }
            if ui.selectable_label(state.show_mixer, "Mixer").clicked() {
                state.show_mixer = !state.show_mixer;
            }
            if ui
                .selectable_label(false, "Full Screen")
                .on_hover_text("Toggle fullscreen monitor view")
                .clicked()
            {
                let is_fs = ui.ctx().input(|i| i.viewport().fullscreen.unwrap_or(false));
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Fullscreen(!is_fs));
            }
            if ui
                .small_button("Quick Export")
                .on_hover_text("Open Deliver page to export")
                .clicked()
            {
                engine.apply_action(Action::SwitchPage {
                    page: nle_core::Page::Deliver,
                });
            }
            ui.separator();
            let title_text = if snap.dirty {
                format!("{}  |  Edited", snap.project.name)
            } else {
                snap.project.name.clone()
            };
            ui.label(
                egui::RichText::new(title_text)
                    .size(11.0_f32)
                    .color(theme::TEXT_SECONDARY),
            );
        });
    });
}

pub fn draw_cut_page(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    state: &mut CutPageState,
) {
    let tl = &snap.project.timeline;
    let tc = Timecode { fps: tl.fps };
    let avail = ui.available_size();
    let params_h = if state.show_parameters {
        state
            .params_height
            .clamp(64.0_f32, (avail.y * 0.40_f32).max(96.0_f32))
    } else {
        0.0_f32
    };
    let strip_h = 30.0_f32;
    let upper_h = ((avail.y - params_h) * state.upper_ratio)
        .clamp(150.0_f32, (avail.y - 200.0_f32).max(160.0_f32));
    let dual_h = (avail.y - upper_h - strip_h - params_h - 20.0_f32).max(140.0_f32);

    let pool_w = (avail.x * state.pool_ratio).clamp(240.0_f32, (avail.x * 0.48_f32).max(260.0_f32));
    let meter_w = state
        .meter_width
        .clamp(110.0_f32, (avail.x * 0.32_f32).max(150.0_f32));
    let insp_w = if state.show_inspector {
        220.0_f32
    } else {
        0.0_f32
    };
    let mixer_w = if state.show_mixer { 220.0_f32 } else { 0.0_f32 };
    let viewer_w = (avail.x - pool_w - meter_w - insp_w - mixer_w - 22.0_f32).max(220.0_f32);

    // ── UPPER ROW: Media Pool / Left Tab | Single Fast Viewer | dB Meter ─────
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(pool_w, upper_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                egui::Frame::NONE
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(pool_w - 12.0_f32, upper_h - 12.0_f32));
                        let hdr = match state.active_left_tab {
                            0 => "Master",
                            1 => "Sync Bin",
                            2 => "Transitions",
                            3 => "Titles",
                            4 => "Effects",
                            _ => "Keyframes",
                        };
                        // Compact Media Pool mini-toolbar
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(hdr)
                                    .strong()
                                    .size(11.0_f32)
                                    .color(theme::TEXT_PRIMARY),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut state.search_query)
                                            .desired_width(82.0_f32)
                                            .hint_text("Search"),
                                    );
                                    if ui.small_button("Import").clicked() {
                                        // Drag-and-drop files/folders from Media Storage
                                        // or use the Media page for importing
                                    }
                                },
                            );
                        });
                        ui.separator();
                        egui::ScrollArea::vertical()
                            .id_salt("cut_left_scroll")
                            .show(ui, |ui| {
                                let q = state.search_query.to_ascii_lowercase();
                                if state.active_left_tab == 0 {
                                    let filtered: Vec<_> = snap
                                        .project
                                        .media_pool
                                        .iter()
                                        .filter(|a| {
                                            q.is_empty() || a.name.to_ascii_lowercase().contains(&q)
                                        })
                                        .collect();
                                    if filtered.is_empty() {
                                        ui.add_space(28.0_f32);
                                        ui.vertical_centered(|ui| {
                                            ui.label(
                                                egui::RichText::new("No clips in media pool")
                                                    .strong()
                                                    .size(13.0_f32)
                                                    .color(theme::TEXT_MUTED),
                                            );
                                            ui.label(
                                                egui::RichText::new(
                                                    "Add clips from Media Storage to get started",
                                                )
                                                .size(10.5_f32)
                                                .color(theme::TEXT_MUTED),
                                            );
                                        });
                                    } else {
                                        let card_cols = if pool_w >= 340.0_f32 { 3 } else { 2 };
                                        let gap = 6.0_f32;
                                        let card_w = ((pool_w - 26.0_f32 - gap * (card_cols as f32 - 1.0_f32))
                                            / card_cols as f32)
                                            .max(76.0_f32);
                                        for chunk in filtered.chunks(card_cols) {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = gap;
                                                for asset in chunk {
                                                    let is_sel = state.selected_asset_id == Some(asset.id);
                                                    let is_audio = asset.name.to_ascii_lowercase().ends_with(".wav")
                                                        || asset.name.to_ascii_lowercase().ends_with(".mp3");
                                                    let card_h = 84.0_f32;
                                                    let (c_rect, c_resp) = ui.allocate_exact_size(
                                                        Vec2::new(card_w, card_h),
                                                        Sense::click_and_drag(),
                                                    );
                                                    let is_dragging_this = matches!(
                                                        &state.active_drag,
                                                        Some(CutDragPayload::MediaAsset { asset_id, .. })
                                                            if *asset_id == asset.id
                                                    );
                                                    if c_resp.drag_started() {
                                                        state.active_drag = Some(
                                                            CutDragPayload::MediaAsset {
                                                                asset_id: asset.id,
                                                                name: asset.name.clone(),
                                                                is_audio,
                                                            },
                                                        );
                                                    }
                                                    let cp = ui.painter_at(c_rect);
                                                    cp.rect_filled(
                                                        c_rect,
                                                        CornerRadius::same(4),
                                                        theme::BG_PANEL_RAISED,
                                                    );
                                                    let thumb_rect = Rect::from_min_size(
                                                        c_rect.min + Vec2::new(3.0_f32, 3.0_f32),
                                                        Vec2::new(card_w - 6.0_f32, 42.0_f32),
                                                    );
                                                    cp.rect_filled(
                                                        thumb_rect,
                                                        CornerRadius::same(3),
                                                        if is_audio {
                                                            Color32::from_rgb(16, 40, 34)
                                                        } else {
                                                            Color32::from_rgb(20, 26, 36)
                                                        },
                                                    );
                                                    if is_audio {
                                                        let mid_y = thumb_rect.center().y;
                                                        let bars = 18_usize;
                                                        for bi in 0..bars {
                                                            let bx = thumb_rect.left()
                                                                + 4.0_f32
                                                                + (bi as f32 / bars as f32)
                                                                    * (thumb_rect.width() - 8.0_f32);
                                                            let amp = ((bi * 7 + 3) % 11) as f32 / 11.0_f32;
                                                            let bh = amp * 13.0_f32 + 2.0_f32;
                                                            cp.line_segment(
                                                                [Pos2::new(bx, mid_y - bh), Pos2::new(bx, mid_y + bh)],
                                                                Stroke::new(1.5_f32, theme::ACCENT_GREEN),
                                                            );
                                                        }
                                                    } else {
                                                        let cols = [
                                                            Color32::from_rgb(192, 192, 192),
                                                            Color32::from_rgb(192, 192, 0),
                                                            Color32::from_rgb(0, 192, 192),
                                                            Color32::from_rgb(0, 192, 0),
                                                            Color32::from_rgb(192, 0, 192),
                                                            Color32::from_rgb(192, 0, 0),
                                                            Color32::from_rgb(0, 0, 192),
                                                        ];
                                                        let sw = thumb_rect.width() / cols.len() as f32;
                                                        for (si, sc) in cols.iter().enumerate() {
                                                            cp.rect_filled(
                                                                Rect::from_min_size(
                                                                    Pos2::new(thumb_rect.left() + si as f32 * sw, thumb_rect.top()),
                                                                    Vec2::new(sw + 0.5_f32, thumb_rect.height()),
                                                                ),
                                                                CornerRadius::ZERO,
                                                                *sc,
                                                            );
                                                        }
                                                    }
                                                    let stroke_col = if is_dragging_this {
                                                        theme::ACCENT_CYAN
                                                    } else if is_sel {
                                                        theme::ACCENT_RED
                                                    } else if c_resp.hovered() {
                                                        theme::ACCENT_AMBER
                                                    } else {
                                                        theme::BORDER_STRONG
                                                    };
                                                    cp.rect_stroke(
                                                        c_rect,
                                                        CornerRadius::same(4),
                                                        Stroke::new(
                                                            if is_sel || is_dragging_this {
                                                                1.8_f32
                                                            } else {
                                                                1.0_f32
                                                            },
                                                            stroke_col,
                                                        ),
                                                        StrokeKind::Inside,
                                                    );
                                                    if is_sel {
                                                        crate::icons::draw_badge_active_check(
                                                            &cp,
                                                            thumb_rect,
                                                            theme::ACCENT_RED,
                                                        );
                                                    }
                                                    if is_audio {
                                                        crate::icons::draw_badge_audio_note(
                                                            &cp,
                                                            Pos2::new(
                                                                thumb_rect.left() + 9.0_f32,
                                                                thumb_rect.bottom() - 9.0_f32,
                                                            ),
                                                            10.0_f32,
                                                            theme::ACCENT_GREEN,
                                                        );
                                                    }
                                                    let short_name: String = asset.name.chars().take(14).collect();
                                                    cp.text(
                                                        Pos2::new(c_rect.left() + 5.0_f32, thumb_rect.bottom() + 4.0_f32),
                                                        Align2::LEFT_TOP,
                                                        short_name,
                                                        FontId::proportional(9.5_f32),
                                                        Color32::WHITE,
                                                    );
                                                    cp.text(
                                                        Pos2::new(c_rect.left() + 5.0_f32, c_rect.bottom() - 15.0_f32),
                                                        Align2::LEFT_TOP,
                                                        format!(
                                                            "{}f · {}×{}",
                                                            asset.duration_frames,
                                                            asset.width,
                                                            asset.height
                                                        ),
                                                        FontId::monospace(7.8_f32),
                                                        theme::TEXT_MUTED,
                                                    );
                                                    if c_resp.clicked() {
                                                        state.selected_asset_id = Some(asset.id);
                                                    }
                                                    if c_resp.double_clicked() {
                                                        let tid = if is_audio { 3 } else { 1 };
                                                        engine.append_media_asset(asset.id, tid, None);
                                                    }
                                                    c_resp.on_hover_text(format!(
                                                        "{}\nDrag onto timeline or double-click to append",
                                                        asset.name
                                                    ));
                                                }
                                            });
                                            ui.add_space(gap);
                                        }
                                    }
                                } else {
                                    let cols = if pool_w >= 300.0_f32 { 2 } else { 1 };
                                    let gap = 5.0_f32;
                                    let card_w = ((pool_w - 22.0_f32 - gap * (cols as f32 - 1.0_f32))
                                        / cols as f32)
                                        .max(110.0_f32);
                                    let card_h = 26.0_f32;

                                    let active_tab = state.active_left_tab;
                                    let dragging_label: Option<&str> = state
                                        .active_drag
                                        .as_ref()
                                        .map(CutDragPayload::label);
                                    let mut started_drag: Option<CutDragPayload> = None;

                                    let mut draw_visual_card = |ui: &mut egui::Ui, label: &str, dot_col: Color32, glyph: &str| {
                                        let is_draggable = matches!(active_tab, 2..=4);
                                        let sense = if is_draggable {
                                            Sense::click_and_drag()
                                        } else {
                                            Sense::click()
                                        };
                                        let (cr, resp) = ui.allocate_exact_size(
                                            Vec2::new(card_w, card_h),
                                            sense,
                                        );
                                        if is_draggable && resp.drag_started() {
                                            started_drag = match active_tab {
                                                2 => Some(CutDragPayload::Transition {
                                                    name: label.to_owned(),
                                                }),
                                                3 => Some(CutDragPayload::Title {
                                                    name: label.to_owned(),
                                                }),
                                                4 => Some(CutDragPayload::Effect {
                                                    name: label.to_owned(),
                                                }),
                                                _ => None,
                                            };
                                        }
                                        let is_dragging_card =
                                            is_draggable && dragging_label == Some(label);
                                        let cp = ui.painter_at(cr);
                                        cp.rect_filled(cr, CornerRadius::same(3), theme::BG_PANEL_RAISED);
                                        cp.rect_stroke(
                                            cr,
                                            CornerRadius::same(3),
                                            Stroke::new(
                                                if resp.hovered() || is_dragging_card { 1.4_f32 } else { 0.8_f32 },
                                                if is_dragging_card {
                                                    if active_tab == 3 {
                                                        theme::ACCENT_CYAN
                                                    } else {
                                                        theme::ACCENT_AMBER
                                                    }
                                                } else if resp.hovered() {
                                                    theme::ACCENT_RED
                                                } else {
                                                    theme::BORDER
                                                },
                                            ),
                                            StrokeKind::Inside,
                                        );
                                        let thumb = Rect::from_min_size(
                                            cr.min + Vec2::new(2.0_f32, 2.0_f32),
                                            Vec2::new(28.0_f32, card_h - 4.0_f32),
                                        );
                                        cp.rect_filled(thumb, CornerRadius::same(2), Color32::from_rgb(16, 17, 21));
                                        cp.rect_stroke(
                                            thumb,
                                            CornerRadius::same(2),
                                            Stroke::new(0.6_f32, dot_col.gamma_multiply(0.55_f32)),
                                            StrokeKind::Inside,
                                        );
                                        let tc = thumb.center();
                                        match glyph {
                                            "dissolve" => {
                                                cp.rect_filled(
                                                    Rect::from_min_size(thumb.min + Vec2::new(3.0_f32, 5.0_f32), Vec2::new(11.0_f32, 12.0_f32)),
                                                    CornerRadius::same(1),
                                                    dot_col.gamma_multiply(0.45_f32),
                                                );
                                                cp.rect_filled(
                                                    Rect::from_min_size(Pos2::new(tc.x - 1.0_f32, tc.y - 6.0_f32), Vec2::new(11.0_f32, 12.0_f32)),
                                                    CornerRadius::same(1),
                                                    dot_col,
                                                );
                                            }
                                            "iris" => {
                                                cp.circle_stroke(tc, 6.5_f32, Stroke::new(1.4_f32, dot_col));
                                                cp.circle_filled(tc, 2.5_f32, dot_col.gamma_multiply(0.6_f32));
                                            }
                                            "wipe" => {
                                                cp.rect_filled(
                                                    Rect::from_min_max(thumb.min + Vec2::new(3.0_f32, 4.0_f32), Pos2::new(tc.x + 2.0_f32, thumb.bottom() - 4.0_f32)),
                                                    CornerRadius::ZERO,
                                                    dot_col.gamma_multiply(0.75_f32),
                                                );
                                                cp.line_segment(
                                                    [Pos2::new(tc.x + 2.0_f32, thumb.top() + 3.0_f32), Pos2::new(tc.x + 2.0_f32, thumb.bottom() - 3.0_f32)],
                                                    Stroke::new(1.4_f32, Color32::WHITE),
                                                );
                                            }
                                            "title" => {
                                                cp.text(tc, Align2::CENTER_CENTER, "Aa", FontId::proportional(11.0_f32), dot_col);
                                            }
                                            "blur" => {
                                                cp.circle_filled(tc, 7.0_f32, dot_col.gamma_multiply(0.28_f32));
                                                cp.circle_filled(tc, 4.5_f32, dot_col.gamma_multiply(0.55_f32));
                                                cp.circle_filled(tc, 2.2_f32, dot_col);
                                            }
                                            "light" => {
                                                cp.circle_filled(tc, 3.0_f32, Color32::WHITE);
                                                for (dx, dy) in [(0.0_f32, -7.0_f32), (0.0_f32, 7.0_f32), (-7.0_f32, 0.0_f32), (7.0_f32, 0.0_f32)] {
                                                    cp.line_segment([tc, Pos2::new(tc.x + dx, tc.y + dy)], Stroke::new(1.2_f32, dot_col));
                                                }
                                            }
                                            _ => {
                                                cp.circle_filled(tc, 4.0_f32, dot_col);
                                            }
                                        }
                                        let short: String = label.chars().take(18).collect();
                                        cp.text(
                                            Pos2::new(thumb.right() + 6.0_f32, cr.center().y),
                                            Align2::LEFT_CENTER,
                                            short,
                                            FontId::proportional(9.8_f32),
                                            if resp.hovered() { Color32::WHITE } else { theme::TEXT_PRIMARY },
                                        );
                                        let tip = match active_tab {
                                            2 => format!("{label}\nDrag onto a clip to apply transition"),
                                            3 => format!("{label}\nDrag onto timeline or clip to add title"),
                                            4 => format!("{label}\nDrag onto a clip to attach effect"),
                                            _ => label.to_owned(),
                                        };
                                        resp.on_hover_text(tip);
                                    };

                                    type CardSection<'a> = (&'a str, Vec<(&'a str, Color32, &'a str)>);
                                    let sections: Vec<CardSection<'_>> = match state.active_left_tab {
                                        1 => vec![(
                                            "Sync Bin Angles",
                                            vec![
                                                ("Cam A — Angle 1", theme::ACCENT_CYAN, "wipe"),
                                                ("Cam B — Angle 2", theme::ACCENT_BLUE, "wipe"),
                                                ("Cam C — Wide", theme::ACCENT_BLUE, "wipe"),
                                                ("Audio Master — 48kHz", theme::ACCENT_GREEN, "dissolve"),
                                            ],
                                        )],
                                        2 => vec![
                                            (
                                                "Dissolve",
                                                vec![
                                                    ("Cross Dissolve", theme::ACCENT_AMBER, "dissolve"),
                                                    ("Dip to Color", theme::ACCENT_AMBER, "dissolve"),
                                                    ("Non-Additive", theme::ACCENT_AMBER, "dissolve"),
                                                    ("Smooth Cut", theme::ACCENT_AMBER, "blur"),
                                                    ("Blur Dissolve", theme::ACCENT_AMBER, "blur"),
                                                    ("Dip to White", theme::TEXT_SECONDARY, "dissolve"),
                                                ],
                                            ),
                                            (
                                                "Iris",
                                                vec![
                                                    ("Arrow Iris", theme::ACCENT_CYAN, "iris"),
                                                    ("Cross Iris", theme::ACCENT_CYAN, "iris"),
                                                    ("Diamond Iris", theme::ACCENT_CYAN, "iris"),
                                                    ("Eye Iris", theme::ACCENT_CYAN, "iris"),
                                                    ("Hexagon Iris", theme::ACCENT_CYAN, "iris"),
                                                    ("Oval Iris", theme::ACCENT_CYAN, "iris"),
                                                    ("Pentagon Iris", theme::ACCENT_CYAN, "iris"),
                                                    ("Square Iris", theme::ACCENT_CYAN, "iris"),
                                                ],
                                            ),
                                            (
                                                "Wipe & Motion",
                                                vec![
                                                    ("Edge Wipe", theme::ACCENT_ORANGE, "wipe"),
                                                    ("Push Left", theme::ACCENT_ORANGE, "wipe"),
                                                    ("Slide Up", theme::ACCENT_ORANGE, "wipe"),
                                                    ("Clock Wipe", theme::ACCENT_ORANGE, "iris"),
                                                    ("Crash Zoom", theme::ACCENT_RED, "light"),
                                                ],
                                            ),
                                        ],
                                        3 => vec![(
                                            "Titles",
                                            vec![
                                                ("Fade On Lower Third", theme::ACCENT_CYAN, "title"),
                                                ("Fade On Right Side", theme::ACCENT_CYAN, "title"),
                                                ("Flip Over", theme::ACCENT_AMBER, "title"),
                                                ("Flip Over Lower Third", theme::ACCENT_AMBER, "title"),
                                                ("Flip Up", theme::ACCENT_AMBER, "title"),
                                                ("Flip Up Lower Third", theme::ACCENT_AMBER, "title"),
                                                ("Glass Title", theme::ACCENT_CYAN, "title"),
                                                ("Glossy Blue", theme::ACCENT_BLUE, "title"),
                                                ("Gradient Background", theme::ACCENT_ORANGE, "title"),
                                                ("Gradient Outline", theme::ACCENT_RED, "title"),
                                                ("Headline", Color32::WHITE, "title"),
                                                ("Horizontal Line", theme::ACCENT_GREEN, "title"),
                                                ("Horizontal Slide", theme::ACCENT_CYAN, "title"),
                                                ("Ink Bleed", theme::ACCENT_GREEN, "title"),
                                                ("Scrolling Credits", theme::TEXT_SECONDARY, "title"),
                                                ("Subtitle Block", theme::TEXT_SECONDARY, "title"),
                                            ],
                                        )],
                                        4 => vec![
                                            (
                                                "FX Blur",
                                                vec![
                                                    ("Box Blur", theme::ACCENT_CYAN, "blur"),
                                                    ("CineFocus", theme::ACCENT_CYAN, "blur"),
                                                    ("Directional Blur", theme::ACCENT_CYAN, "blur"),
                                                    ("Gaussian Blur", theme::ACCENT_CYAN, "blur"),
                                                    ("Lens Blur", theme::ACCENT_CYAN, "blur"),
                                                    ("Mosaic Blur", theme::ACCENT_CYAN, "blur"),
                                                ],
                                            ),
                                            (
                                                "FX Light",
                                                vec![
                                                    ("Aperture Diffraction", theme::ACCENT_AMBER, "light"),
                                                    ("Cinematic Haze", theme::ACCENT_AMBER, "light"),
                                                    ("Glow", theme::ACCENT_AMBER, "light"),
                                                    ("Lens Flare", theme::ACCENT_ORANGE, "light"),
                                                    ("Lens Reflections", theme::ACCENT_ORANGE, "light"),
                                                    ("Light Rays", theme::ACCENT_AMBER, "light"),
                                                ],
                                            ),
                                            (
                                                "All FX Families",
                                                nle_core::RESOLVE_FX_FAMILIES
                                                    .iter()
                                                    .map(|f| (*f, theme::ACCENT_ORANGE, "blur"))
                                                    .collect(),
                                            ),
                                        ],
                                        _ => vec![(
                                            "Keyframe Parameters",
                                            vec![
                                                ("Zoom X / Y", Color32::from_rgb(70, 152, 232), "iris"),
                                                ("Position X / Y", Color32::from_rgb(228, 200, 62), "wipe"),
                                                ("Rotation Angle", theme::ACCENT_ORANGE, "light"),
                                                ("Opacity", theme::ACCENT_AMBER, "dissolve"),
                                                ("Crop (L / R / T / B)", theme::ACCENT_GREEN, "wipe"),
                                                ("Volume / Pitch", theme::ACCENT_GREEN, "dissolve"),
                                            ],
                                        )],
                                    };

                                    for (sec_title, items) in sections {
                                        let filtered_items: Vec<_> = items
                                            .into_iter()
                                            .filter(|(lbl, _, _)| {
                                                q.is_empty() || lbl.to_ascii_lowercase().contains(&q)
                                            })
                                            .collect();
                                        if filtered_items.is_empty() {
                                            continue;
                                        }
                                        egui::CollapsingHeader::new(
                                            egui::RichText::new(sec_title)
                                                .strong()
                                                .size(10.0_f32)
                                                .color(theme::TEXT_SECONDARY),
                                        )
                                        .default_open(true)
                                        .show(ui, |ui| {
                                            for chunk in filtered_items.chunks(cols) {
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = gap;
                                                    for (lbl, col, glyph) in chunk {
                                                        draw_visual_card(ui, lbl, *col, glyph);
                                                    }
                                                });
                                                ui.add_space(3.0_f32);
                                            }
                                        });
                                    }
                                    if let Some(drag) = started_drag {
                                        state.active_drag = Some(drag);
                                    }
                                }
                            });
                    });
            },
        );

        // Draggable vertical splitter: Media Pool | Viewer
        let (vsp_rect, vsp_resp) =
            ui.allocate_exact_size(Vec2::new(5.0_f32, upper_h), Sense::drag());
        if vsp_resp.hovered() || vsp_resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            ui.painter()
                .rect_filled(vsp_rect, CornerRadius::ZERO, theme::BORDER_STRONG);
        }
        if vsp_resp.dragged() {
            state.pool_ratio = (state.pool_ratio + vsp_resp.drag_delta().x / avail.x.max(1.0_f32))
                .clamp(0.18_f32, 0.55_f32);
        }

        // Center-Right: Cut Viewer with Source Clip / Source Tape / Timeline modes
        ui.allocate_ui_with_layout(
            Vec2::new(viewer_w, upper_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                let top_h = 22.0_f32;
                let scr_h = (upper_h - top_h - 4.0_f32).max(110.0_f32);
                ui.horizontal(|ui| {
                    for (idx, lbl) in ["Source Clip", "Source Tape", "Timeline"]
                        .iter()
                        .enumerate()
                    {
                        if ui
                            .selectable_label(
                                state.viewer_mode == idx,
                                egui::RichText::new(*lbl).size(10.0_f32),
                            )
                            .clicked()
                        {
                            state.viewer_mode = idx;
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new("HQ")
                                .monospace()
                                .size(9.5_f32)
                                .color(theme::ACCENT_AMBER),
                        );
                        ui.separator();
                        ui.label(
                            egui::RichText::new(&snap.timecode)
                                .monospace()
                                .strong()
                                .size(10.5_f32)
                                .color(theme::TEXT_PRIMARY),
                        );
                    });
                });
                let (rect, _) = ui.allocate_exact_size(Vec2::new(viewer_w, scr_h), Sense::hover());
                let p = ui.painter_at(rect);
                p.rect_filled(rect, CornerRadius::ZERO, theme::BG_VIEWER);
                let (pw, ph) = engine.preview_dimensions(960, 540);
                let frame_img = engine.preview_frame(pw, ph);
                state.preview.paint_with_source(
                    ui,
                    rect,
                    &frame_img,
                    (snap.revision, tl.playhead_frame, 0, "cut_viewer"),
                );
                p.rect_stroke(
                    rect,
                    CornerRadius::ZERO,
                    Stroke::new(1.0_f32, theme::BORDER),
                    StrokeKind::Inside,
                );
                // Broadcast Monitor safe-area guides (90% action-safe, 80% title-safe) + crosshair.
                let guide_col = Color32::from_rgba_unmultiplied(220, 224, 232, 62);
                let action_safe =
                    rect.shrink2(Vec2::new(rect.width() * 0.05_f32, rect.height() * 0.05_f32));
                let title_safe =
                    rect.shrink2(Vec2::new(rect.width() * 0.10_f32, rect.height() * 0.10_f32));
                p.rect_stroke(
                    action_safe,
                    CornerRadius::ZERO,
                    Stroke::new(1.0_f32, guide_col),
                    StrokeKind::Inside,
                );
                p.rect_stroke(
                    title_safe,
                    CornerRadius::ZERO,
                    Stroke::new(0.8_f32, guide_col),
                    StrokeKind::Inside,
                );
                let c = rect.center();
                p.line_segment(
                    [Pos2::new(c.x - 6.0_f32, c.y), Pos2::new(c.x + 6.0_f32, c.y)],
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(80, 200, 120, 140)),
                );
                p.line_segment(
                    [Pos2::new(c.x, c.y - 6.0_f32), Pos2::new(c.x, c.y + 6.0_f32)],
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(80, 200, 120, 140)),
                );
                let mode_tag = match state.viewer_mode {
                    0 => "SOURCE CLIP",
                    1 => "SOURCE TAPE",
                    _ => "TIMELINE",
                };
                p.text(
                    Pos2::new(rect.left() + 8.0_f32, rect.top() + 6.0_f32),
                    Align2::LEFT_TOP,
                    mode_tag,
                    FontId::monospace(8.5_f32),
                    theme::TEXT_SECONDARY,
                );
                let tc_ov = if snap.timeline_timecode.is_empty() {
                    &snap.timecode
                } else {
                    &snap.timeline_timecode
                };
                let tc_badge = Rect::from_min_size(
                    Pos2::new(rect.right() - 82.0_f32, rect.top() + 5.0_f32),
                    Vec2::new(76.0_f32, 16.0_f32),
                );
                p.rect_filled(
                    tc_badge,
                    CornerRadius::same(2),
                    Color32::from_rgba_unmultiplied(0, 0, 0, 165),
                );
                p.text(
                    tc_badge.center(),
                    Align2::CENTER_CENTER,
                    tc_ov,
                    FontId::monospace(9.5_f32),
                    Color32::WHITE,
                );
                let res_badge = Rect::from_min_size(
                    Pos2::new(rect.left() + 6.0_f32, rect.bottom() - 21.0_f32),
                    Vec2::new(56.0_f32, 16.0_f32),
                );
                p.rect_filled(
                    res_badge,
                    CornerRadius::same(2),
                    Color32::from_rgba_unmultiplied(0, 0, 0, 175),
                );
                p.text(
                    res_badge.center(),
                    Align2::CENTER_CENTER,
                    format!("{pw}x{ph}"),
                    FontId::monospace(8.5_f32),
                    theme::TEXT_PRIMARY,
                );
                let cs_lbl = if engine.color_pipeline().working_space
                    == nle_core::WorkingSpace::LinearRec709
                {
                    "[REC 709]"
                } else {
                    "[ACEScg]"
                };
                let cs_badge = Rect::from_min_size(
                    Pos2::new(rect.right() - 68.0_f32, rect.bottom() - 21.0_f32),
                    Vec2::new(62.0_f32, 16.0_f32),
                );
                p.rect_filled(
                    cs_badge,
                    CornerRadius::same(2),
                    Color32::from_rgba_unmultiplied(0, 0, 0, 175),
                );
                p.text(
                    cs_badge.center(),
                    Align2::CENTER_CENTER,
                    cs_lbl,
                    FontId::monospace(8.5_f32),
                    theme::TEXT_PRIMARY,
                );
                if tl.tracks.iter().all(|t| t.clips.is_empty()) {
                    let pill = Rect::from_center_size(
                        rect.center(),
                        Vec2::new(260.0_f32, 26.0_f32),
                    );
                    p.rect_filled(
                        pill,
                        CornerRadius::same(4),
                        Color32::from_rgba_unmultiplied(12, 12, 16, 195),
                    );
                    p.rect_stroke(
                        pill,
                        CornerRadius::same(4),
                        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 35)),
                        StrokeKind::Inside,
                    );
                    p.text(
                        pill.center(),
                        Align2::CENTER_CENTER,
                        "Drop video, image, or audio onto timeline",
                        FontId::proportional(11.0_f32),
                        theme::TEXT_PRIMARY,
                    );
                }
            },
        );

        // Draggable vertical splitter: Viewer | Audio Meters
        let (msp_rect, msp_resp) =
            ui.allocate_exact_size(Vec2::new(5.0_f32, upper_h), Sense::drag());
        if msp_resp.hovered() || msp_resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            ui.painter()
                .rect_filled(msp_rect, CornerRadius::ZERO, theme::BORDER_STRONG);
        }
        if msp_resp.dragged() {
            state.meter_width =
                (state.meter_width - msp_resp.drag_delta().x).clamp(110.0_f32, 360.0_f32);
        }

        // Far-Right: Calibrated 16-ch + L/R "Audio Meters - Master" panel
        let (m_rect, _) = ui.allocate_exact_size(Vec2::new(meter_w, upper_h), Sense::hover());
        let mp = ui.painter_at(m_rect);
        mp.rect_filled(m_rect, CornerRadius::same(2), theme::BG_PANEL);
        mp.rect_stroke(
            m_rect,
            CornerRadius::same(2),
            Stroke::new(1.0_f32, theme::BORDER),
            StrokeKind::Inside,
        );
        mp.text(
            Pos2::new(m_rect.left() + 8.0_f32, m_rect.top() + 8.0_f32),
            Align2::LEFT_TOP,
            "Audio Meters - Master",
            FontId::proportional(10.0_f32),
            theme::TEXT_PRIMARY,
        );
        mp.line_segment(
            [
                Pos2::new(m_rect.left() + 1.0_f32, m_rect.top() + 24.0_f32),
                Pos2::new(m_rect.right() - 1.0_f32, m_rect.top() + 24.0_f32),
            ],
            Stroke::new(1.0_f32, theme::BORDER),
        );
        let ch_top = m_rect.top() + 40.0_f32;
        let ch_bot = m_rect.bottom() - 10.0_f32;
        let ch_h = (ch_bot - ch_top).max(30.0_f32);
        let scale_w = 20.0_f32;
        for (frac, lbl) in [
            (0.0_f32, "0"),
            (0.18_f32, "-10"),
            (0.38_f32, "-20"),
            (0.58_f32, "-30"),
            (0.78_f32, "-40"),
            (0.98_f32, "-60"),
        ] {
            let y = ch_top + ch_h * frac;
            mp.text(
                Pos2::new(m_rect.left() + scale_w - 2.0_f32, y),
                Align2::RIGHT_CENTER,
                lbl,
                FontId::monospace(7.0_f32),
                theme::TEXT_MUTED,
            );
            mp.line_segment(
                [
                    Pos2::new(m_rect.left() + scale_w + 1.0_f32, y),
                    Pos2::new(m_rect.right() - 6.0_f32, y),
                ],
                Stroke::new(0.5_f32, Color32::from_rgba_unmultiplied(120, 124, 136, 36)),
            );
        }

        let lanes_left = m_rect.left() + scale_w + 4.0_f32;
        let lanes_w = (m_rect.right() - 8.0_f32 - lanes_left).max(60.0_f32);
        let slot_step = lanes_w / 19.0_f32;
        let bar_w = (slot_step - 2.0_f32).max(3.5_f32);
        let lvl_l = snap.meter_levels.0.clamp(0.0_f32, 1.0_f32);
        let lvl_r = snap.meter_levels.1.clamp(0.0_f32, 1.0_f32);

        let draw_meter_bar = |p: &egui::Painter, x: f32, level: f32, label: &str| {
            p.text(
                Pos2::new(x + bar_w * 0.5_f32, ch_top - 8.0_f32),
                Align2::CENTER_CENTER,
                label,
                FontId::monospace(6.5_f32),
                theme::TEXT_MUTED,
            );
            let slot = Rect::from_min_size(Pos2::new(x, ch_top), Vec2::new(bar_w, ch_h));
            p.rect_filled(slot, CornerRadius::ZERO, Color32::from_rgb(13, 14, 17));
            p.rect_stroke(
                slot,
                CornerRadius::ZERO,
                Stroke::new(0.6_f32, Color32::from_rgb(50, 52, 58)),
                StrokeKind::Inside,
            );
            if level > 0.002_f32 {
                let fh = ch_h * level;
                let green_h = (ch_h * 0.65_f32).min(fh);
                p.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(x + 0.5_f32, ch_bot - green_h),
                        Vec2::new((bar_w - 1.0_f32).max(1.5_f32), green_h),
                    ),
                    CornerRadius::ZERO,
                    Color32::from_rgb(54, 186, 86),
                );
                if fh > ch_h * 0.65_f32 {
                    let y_h = (ch_h * 0.85_f32).min(fh) - ch_h * 0.65_f32;
                    p.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(x + 0.5_f32, ch_bot - ch_h * 0.65_f32 - y_h),
                            Vec2::new((bar_w - 1.0_f32).max(1.5_f32), y_h),
                        ),
                        CornerRadius::ZERO,
                        Color32::from_rgb(232, 186, 54),
                    );
                }
                if fh > ch_h * 0.85_f32 {
                    let r_h = fh - ch_h * 0.85_f32;
                    p.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(x + 0.5_f32, ch_bot - fh),
                            Vec2::new((bar_w - 1.0_f32).max(1.5_f32), r_h),
                        ),
                        CornerRadius::ZERO,
                        theme::ACCENT_RED,
                    );
                }
            }
        };

        for ch in 0..16_usize {
            let x = lanes_left + ch as f32 * slot_step;
            let ch_lvl = if ch == 0 {
                lvl_l
            } else if ch == 1 {
                lvl_r
            } else {
                0.0_f32
            };
            draw_meter_bar(&mp, x, ch_lvl, &(ch + 1).to_string());
        }
        draw_meter_bar(&mp, lanes_left + 17.0_f32 * slot_step, lvl_l, "L");
        draw_meter_bar(&mp, lanes_left + 18.0_f32 * slot_step, lvl_r, "R");

        // Optional right Inspector drawer (live transform & clip readout)
        if state.show_inspector {
            ui.allocate_ui_with_layout(
                Vec2::new(insp_w, upper_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::Frame::NONE
                        .fill(theme::BG_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER))
                        .inner_margin(egui::Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(insp_w - 16.0_f32, upper_h - 16.0_f32));
                            ui.label(
                                egui::RichText::new("Inspector")
                                    .strong()
                                    .size(11.0_f32)
                                    .color(Color32::WHITE),
                            );
                            ui.separator();
                            let sel_clip = snap.selected_clip_id.and_then(|id| {
                                tl.tracks
                                    .iter()
                                    .flat_map(|t| t.clips.iter())
                                    .find(|c| c.id == id)
                            });
                            if let Some(clip) = sel_clip {
                                ui.label(
                                    egui::RichText::new(&clip.name)
                                        .strong()
                                        .size(10.5_f32)
                                        .color(theme::TEXT_PRIMARY),
                                );
                                ui.label(
                                    egui::RichText::new(format!(
                                        "Start {}f · Dur {}f",
                                        clip.start_frame, clip.duration_frames
                                    ))
                                    .monospace()
                                    .size(9.5_f32)
                                    .color(theme::TEXT_MUTED),
                                );
                                ui.add_space(6.0_f32);
                                let mut tr = clip.transform.clone();
                                let mut changed = false;
                                changed |= ui
                                    .add(
                                        egui::Slider::new(&mut tr.scale_x, 0.1_f32..=4.0_f32)
                                            .text("Zoom X"),
                                    )
                                    .changed();
                                changed |= ui
                                    .add(
                                        egui::Slider::new(&mut tr.scale_y, 0.1_f32..=4.0_f32)
                                            .text("Zoom Y"),
                                    )
                                    .changed();
                                changed |= ui
                                    .add(
                                        egui::Slider::new(&mut tr.pos_x, -1000.0_f32..=1000.0_f32)
                                            .text("Pos X"),
                                    )
                                    .changed();
                                changed |= ui
                                    .add(
                                        egui::Slider::new(&mut tr.pos_y, -1000.0_f32..=1000.0_f32)
                                            .text("Pos Y"),
                                    )
                                    .changed();
                                changed |= ui
                                    .add(
                                        egui::Slider::new(&mut tr.rotation_deg, -180.0_f32..=180.0_f32)
                                            .text("Angle"),
                                    )
                                    .changed();
                                changed |= ui
                                    .add(
                                        egui::Slider::new(&mut tr.opacity, 0.0_f32..=1.0_f32)
                                            .text("Opacity"),
                                    )
                                    .changed();
                                if ui.small_button("Reset Transform").clicked() {
                                    tr = nle_core::ClipTransform::default();
                                    changed = true;
                                }
                                if changed {
                                    engine.update_selected_transform_at_playhead(tr);
                                }
                            } else {
                                ui.label(
                                    egui::RichText::new("Select a clip on the timeline to inspect its transform & properties.")
                                        .size(10.0_f32)
                                        .color(theme::TEXT_MUTED),
                                );
                            }
                        });
                },
            );
        }

        // Optional right Mixer drawer (audio tracks + mute/solo)
        if state.show_mixer {
            ui.allocate_ui_with_layout(
                Vec2::new(mixer_w, upper_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::Frame::NONE
                        .fill(theme::BG_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER))
                        .inner_margin(egui::Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(mixer_w - 16.0_f32, upper_h - 16.0_f32));
                            ui.label(
                                egui::RichText::new("Mixer")
                                    .strong()
                                    .size(11.0_f32)
                                    .color(Color32::WHITE),
                            );
                            ui.separator();
                            egui::ScrollArea::vertical()
                                .id_salt("cut_mixer_scroll")
                                .show(ui, |ui| {
                                    for trk in tl.tracks.iter().filter(|t| t.kind == TrackKind::Audio) {
                                        egui::Frame::NONE
                                            .fill(theme::BG_PANEL_RAISED)
                                            .stroke(Stroke::new(1.0_f32, theme::BORDER))
                                            .corner_radius(CornerRadius::same(3))
                                            .inner_margin(egui::Margin::symmetric(6, 5))
                                            .show(ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.label(
                                                        egui::RichText::new(&trk.name)
                                                            .strong()
                                                            .size(10.0_f32)
                                                            .color(theme::TEXT_PRIMARY),
                                                    );
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(egui::Align::Center),
                                                        |ui| {
                                                            if ui
                                                                .small_button(if trk.muted { "M*" } else { "M" })
                                                                .on_hover_text("Toggle track mute")
                                                                .clicked()
                                                            {
                                                                engine.toggle_track_mute(trk.id);
                                                            }
                                                            if ui
                                                                .small_button(if trk.solo { "S*" } else { "S" })
                                                                .on_hover_text("Toggle track solo")
                                                                .clicked()
                                                            {
                                                                engine.toggle_track_solo(trk.id);
                                                            }
                                                        },
                                                    );
                                                });
                                            });
                                        ui.add_space(3.0_f32);
                                    }
                                    if !tl.tracks.iter().any(|t| t.kind == TrackKind::Audio) {
                                        ui.label(
                                            egui::RichText::new("No audio tracks in timeline.")
                                                .size(10.0_f32)
                                                .color(theme::TEXT_MUTED),
                                        );
                                    }
                                });
                        });
                },
            );
        }
    });

    // Draggable horizontal splitter: Upper | Middle Toolbar + Dual Timeline
    let (hsp_rect, hsp_resp) = ui.allocate_exact_size(Vec2::new(avail.x, 5.0_f32), Sense::drag());
    if hsp_resp.hovered() || hsp_resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        ui.painter()
            .rect_filled(hsp_rect, CornerRadius::ZERO, theme::BORDER_STRONG);
    }
    if hsp_resp.dragged() {
        state.upper_ratio = (state.upper_ratio + hsp_resp.drag_delta().y / avail.y.max(1.0_f32))
            .clamp(0.28_f32, 0.68_f32);
    }

    // ── MIDDLE EDIT TOOLBAR: Timeline Header | Smart Edit | Transport | Zoom ─
    egui::Frame::NONE
        .fill(theme::BG_BAR)
        .stroke(Stroke::new(1.0_f32, theme::BORDER))
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.set_min_size(Vec2::new(avail.x - 16.0_f32, strip_h - 8.0_f32));
            ui.horizontal(|ui| {
                // Compact Timeline switcher dropdown
                let tl_names = engine.timeline_names();
                let active_tl_idx = engine.active_timeline_index();
                let active_tl_label: String = tl.name.chars().take(16).collect();
                egui::ComboBox::from_id_salt("cut_timeline_switcher")
                    .selected_text(
                        egui::RichText::new(active_tl_label)
                            .strong()
                            .size(10.0_f32)
                            .color(theme::TEXT_PRIMARY),
                    )
                    .width(96.0_f32)
                    .show_ui(ui, |ui| {
                        for (idx, name) in tl_names.iter().enumerate() {
                            if ui.selectable_label(idx == active_tl_idx, name).clicked()
                                && idx != active_tl_idx
                            {
                                let _ = engine.switch_timeline(idx);
                            }
                        }
                        ui.separator();
                        if ui.button("+ New").clicked() {
                            let _ = engine.create_timeline(None);
                        }
                    });
                ui.separator();
                // Compact +V / +A pill buttons to add video and audio tracks directly on Cut
                let draw_track_pill =
                    |ui: &mut egui::Ui, label: &str, accent: Color32, tip: &str| -> bool {
                        let (r, resp) =
                            ui.allocate_exact_size(Vec2::new(26.0_f32, 18.0_f32), Sense::click());
                        let bg = if resp.hovered() {
                            accent.gamma_multiply(0.28_f32)
                        } else {
                            theme::BG_PANEL_RAISED
                        };
                        let border = if resp.hovered() {
                            accent
                        } else {
                            accent.gamma_multiply(0.55_f32)
                        };
                        let p = ui.painter();
                        p.rect_filled(r, CornerRadius::same(3), bg);
                        p.rect_stroke(
                            r,
                            CornerRadius::same(3),
                            Stroke::new(1.0_f32, border),
                            StrokeKind::Inside,
                        );
                        p.text(
                            r.center(),
                            Align2::CENTER_CENTER,
                            label,
                            FontId::monospace(8.5_f32),
                            if resp.hovered() {
                                Color32::WHITE
                            } else {
                                accent
                            },
                        );
                        resp.on_hover_text(tip).clicked()
                    };
                if draw_track_pill(ui, "+V", theme::CLIP_VIDEO_BLUE, "Add Video track") {
                    let count = tl
                        .tracks
                        .iter()
                        .filter(|t| t.kind == TrackKind::Video)
                        .count()
                        + 1;
                    let _ = engine.add_track(&format!("Video {count}"), TrackKind::Video);
                }
                if draw_track_pill(ui, "+A", theme::CLIP_AUDIO_GREEN, "Add Audio track") {
                    let count = tl
                        .tracks
                        .iter()
                        .filter(|t| t.kind == TrackKind::Audio)
                        .count()
                        + 1;
                    let _ = engine.add_track(&format!("Audio {count}"), TrackKind::Audio);
                }
                ui.separator();
                // Compact vector icon buttons (matching studio Cut middle bar — zero text clutter)
                let draw_edit_icon = |ui: &mut egui::Ui, kind: &str, tip: &str| -> bool {
                    let (r, resp) =
                        ui.allocate_exact_size(Vec2::new(24.0_f32, 20.0_f32), Sense::click());
                    let bg = if resp.hovered() {
                        theme::BG_PANEL_RAISED
                    } else {
                        Color32::TRANSPARENT
                    };
                    let p = ui.painter();
                    p.rect_filled(r, CornerRadius::same(3), bg);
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
                    match kind {
                        "smart_insert" => {
                            p.rect_stroke(
                                Rect::from_center_size(
                                    Pos2::new(c.x, c.y + 2.0_f32),
                                    Vec2::new(12.0_f32, 7.0_f32),
                                ),
                                CornerRadius::same(1),
                                Stroke::new(1.2_f32, col),
                                StrokeKind::Inside,
                            );
                            p.line_segment(
                                [Pos2::new(c.x, c.y - 6.0_f32), Pos2::new(c.x, c.y + 1.0_f32)],
                                Stroke::new(1.4_f32, theme::ACCENT_CYAN),
                            );
                            p.line_segment(
                                [
                                    Pos2::new(c.x - 3.0_f32, c.y - 2.0_f32),
                                    Pos2::new(c.x, c.y + 1.0_f32),
                                ],
                                Stroke::new(1.3_f32, theme::ACCENT_CYAN),
                            );
                            p.line_segment(
                                [
                                    Pos2::new(c.x + 3.0_f32, c.y - 2.0_f32),
                                    Pos2::new(c.x, c.y + 1.0_f32),
                                ],
                                Stroke::new(1.3_f32, theme::ACCENT_CYAN),
                            );
                        }
                        "append" => {
                            p.rect_filled(
                                Rect::from_min_size(
                                    Pos2::new(c.x - 7.0_f32, c.y - 3.0_f32),
                                    Vec2::new(6.0_f32, 6.0_f32),
                                ),
                                CornerRadius::same(1),
                                col.gamma_multiply(0.6_f32),
                            );
                            p.rect_stroke(
                                Rect::from_min_size(
                                    Pos2::new(c.x + 1.0_f32, c.y - 3.0_f32),
                                    Vec2::new(6.0_f32, 6.0_f32),
                                ),
                                CornerRadius::same(1),
                                Stroke::new(1.2_f32, col),
                                StrokeKind::Inside,
                            );
                        }
                        "ripple_ovr" => {
                            p.line_segment(
                                [
                                    Pos2::new(c.x - 6.0_f32, c.y + 4.0_f32),
                                    Pos2::new(c.x + 6.0_f32, c.y + 4.0_f32),
                                ],
                                Stroke::new(1.2_f32, col),
                            );
                            p.rect_stroke(
                                Rect::from_center_size(
                                    Pos2::new(c.x, c.y - 2.0_f32),
                                    Vec2::new(9.0_f32, 6.0_f32),
                                ),
                                CornerRadius::same(1),
                                Stroke::new(1.2_f32, theme::ACCENT_AMBER),
                                StrokeKind::Inside,
                            );
                        }
                        "close_up" => {
                            p.rect_stroke(
                                Rect::from_center_size(c, Vec2::new(12.0_f32, 9.0_f32)),
                                CornerRadius::same(1),
                                Stroke::new(1.1_f32, col),
                                StrokeKind::Inside,
                            );
                            p.rect_filled(
                                Rect::from_center_size(c, Vec2::new(6.0_f32, 5.0_f32)),
                                CornerRadius::same(1),
                                theme::ACCENT_CYAN,
                            );
                        }
                        "place_top" => {
                            p.rect_filled(
                                Rect::from_min_size(
                                    Pos2::new(c.x - 6.0_f32, c.y + 1.0_f32),
                                    Vec2::new(12.0_f32, 4.0_f32),
                                ),
                                CornerRadius::same(1),
                                col.gamma_multiply(0.55_f32),
                            );
                            p.rect_stroke(
                                Rect::from_min_size(
                                    Pos2::new(c.x - 4.0_f32, c.y - 5.0_f32),
                                    Vec2::new(8.0_f32, 4.0_f32),
                                ),
                                CornerRadius::same(1),
                                Stroke::new(1.2_f32, col),
                                StrokeKind::Inside,
                            );
                        }
                        "src_ovr" => {
                            p.rect_stroke(
                                Rect::from_center_size(
                                    Pos2::new(c.x - 2.0_f32, c.y),
                                    Vec2::new(9.0_f32, 7.0_f32),
                                ),
                                CornerRadius::same(1),
                                Stroke::new(1.1_f32, col),
                                StrokeKind::Inside,
                            );
                            p.circle_filled(
                                Pos2::new(c.x + 4.0_f32, c.y - 3.0_f32),
                                2.5_f32,
                                theme::ACCENT_AMBER,
                            );
                        }
                        "v_only" => {
                            p.rect_stroke(
                                Rect::from_center_size(c, Vec2::new(12.0_f32, 9.0_f32)),
                                CornerRadius::same(1),
                                Stroke::new(1.2_f32, theme::CLIP_VIDEO_BLUE),
                                StrokeKind::Inside,
                            );
                            p.text(
                                c,
                                Align2::CENTER_CENTER,
                                "V",
                                FontId::monospace(7.5_f32),
                                theme::CLIP_VIDEO_BLUE,
                            );
                        }
                        "a_only" => {
                            p.rect_stroke(
                                Rect::from_center_size(c, Vec2::new(12.0_f32, 9.0_f32)),
                                CornerRadius::same(1),
                                Stroke::new(1.2_f32, theme::ACCENT_GREEN),
                                StrokeKind::Inside,
                            );
                            p.text(
                                c,
                                Align2::CENTER_CENTER,
                                "A",
                                FontId::monospace(7.5_f32),
                                theme::ACCENT_GREEN,
                            );
                        }
                        "split" => {
                            p.line_segment(
                                [Pos2::new(c.x, c.y - 6.0_f32), Pos2::new(c.x, c.y + 6.0_f32)],
                                Stroke::new(1.4_f32, theme::ACCENT_RED),
                            );
                            p.line_segment(
                                [
                                    Pos2::new(c.x - 5.0_f32, c.y - 3.0_f32),
                                    Pos2::new(c.x - 2.0_f32, c.y),
                                ],
                                Stroke::new(1.2_f32, col),
                            );
                            p.line_segment(
                                [
                                    Pos2::new(c.x + 5.0_f32, c.y - 3.0_f32),
                                    Pos2::new(c.x + 2.0_f32, c.y),
                                ],
                                Stroke::new(1.2_f32, col),
                            );
                        }
                        "marker" => {
                            p.add(Shape::convex_polygon(
                                vec![
                                    Pos2::new(c.x - 4.0_f32, c.y - 5.0_f32),
                                    Pos2::new(c.x + 4.0_f32, c.y - 5.0_f32),
                                    Pos2::new(c.x + 4.0_f32, c.y + 1.0_f32),
                                    Pos2::new(c.x, c.y + 6.0_f32),
                                    Pos2::new(c.x - 4.0_f32, c.y + 1.0_f32),
                                ],
                                theme::ACCENT_CYAN,
                                Stroke::NONE,
                            ));
                        }
                        _ => {}
                    }
                    resp.on_hover_text(tip).clicked()
                };
                if draw_edit_icon(
                    ui,
                    "smart_insert",
                    "Smart Insert — insert at playhead or nearest cut",
                ) && let Some(asset) = snap.project.media_pool.first()
                {
                    engine.append_media_asset(asset.id, 1, Some(tl.playhead_frame));
                }
                if draw_edit_icon(ui, "append", "Append — append clip to end of timeline")
                    && let Some(asset) = snap.project.media_pool.first()
                {
                    engine.append_media_asset(asset.id, 1, None);
                }
                if draw_edit_icon(
                    ui,
                    "ripple_ovr",
                    "Ripple Overwrite — replace clip and ripple",
                ) && let Some(asset) = snap.project.media_pool.first()
                {
                    engine.append_media_asset(asset.id, 1, Some(tl.playhead_frame));
                }
                if draw_edit_icon(
                    ui,
                    "close_up",
                    "Close Up — insert zoomed shot on upper track",
                ) && let Some(asset) = snap.project.media_pool.first()
                {
                    engine.append_media_asset(asset.id, 2, Some(tl.playhead_frame));
                }
                if draw_edit_icon(
                    ui,
                    "place_top",
                    "Place on Top — place clip on upper video track",
                ) && let Some(asset) = snap.project.media_pool.first()
                {
                    engine.append_media_asset(asset.id, 2, Some(tl.playhead_frame));
                }
                if draw_edit_icon(ui, "src_ovr", "Source Overwrite — overwrite synced clip")
                    && let Some(asset) = snap.project.media_pool.first()
                {
                    engine.append_media_asset(asset.id, 1, Some(tl.playhead_frame));
                }
                ui.separator();
                if draw_edit_icon(ui, "v_only", "Insert Video Only")
                    && let Some(asset) = snap.project.media_pool.first()
                {
                    engine.append_media_asset(asset.id, 1, Some(tl.playhead_frame));
                }
                if draw_edit_icon(ui, "a_only", "Insert Audio Only")
                    && let Some(asset) = snap.project.media_pool.first()
                {
                    engine.append_media_asset(asset.id, 3, Some(tl.playhead_frame));
                }
                ui.separator();
                if draw_edit_icon(ui, "split", "Split at playhead (Ctrl+B)") {
                    engine.apply_action(Action::SplitAtPlayhead);
                }
                if draw_edit_icon(ui, "marker", "Add marker at playhead (M)") {
                    engine.apply_action(Action::AddMarker);
                }
                ui.separator();
                // Crisp vector transport icons
                let draw_tbtn = |ui: &mut egui::Ui,
                                 icon: crate::icons::TransportIcon,
                                 tip: &str,
                                 active: bool|
                 -> bool {
                    let (r, resp) =
                        ui.allocate_exact_size(Vec2::new(22.0_f32, 20.0_f32), Sense::click());
                    let fill = if active {
                        theme::ACCENT_RED
                    } else if resp.hovered() {
                        theme::BG_PANEL_RAISED
                    } else {
                        Color32::TRANSPARENT
                    };
                    ui.painter().rect_filled(r, CornerRadius::same(3), fill);
                    crate::icons::draw_transport_icon(
                        ui.painter(),
                        icon,
                        r.center(),
                        12.0_f32,
                        if active || resp.hovered() {
                            Color32::WHITE
                        } else {
                            theme::TEXT_SECONDARY
                        },
                    );
                    resp.on_hover_text(tip).clicked()
                };
                if draw_tbtn(
                    ui,
                    crate::icons::TransportIcon::JumpStart,
                    "Jump to timeline start (Home)",
                    false,
                ) {
                    engine.apply_action(Action::JumpBoundary { to_end: false });
                }
                if draw_tbtn(ui, crate::icons::TransportIcon::Stop, "Stop", !snap.playing)
                    && snap.playing
                {
                    engine.apply_action(Action::TogglePlayPause);
                }
                if draw_tbtn(
                    ui,
                    if snap.playing {
                        crate::icons::TransportIcon::Pause
                    } else {
                        crate::icons::TransportIcon::Play
                    },
                    "Play / Pause (Space)",
                    snap.playing,
                ) {
                    engine.apply_action(Action::TogglePlayPause);
                }
                if draw_tbtn(
                    ui,
                    crate::icons::TransportIcon::JumpEnd,
                    "Jump to timeline end (End)",
                    false,
                ) {
                    engine.apply_action(Action::JumpBoundary { to_end: true });
                }
                if ui
                    .small_button("<")
                    .on_hover_text("Step back 1 frame (Left)")
                    .clicked()
                {
                    engine.apply_action(Action::StepFrame { delta: -1 });
                }
                if ui
                    .small_button(">")
                    .on_hover_text("Step forward 1 frame (Right)")
                    .clicked()
                {
                    engine.apply_action(Action::StepFrame { delta: 1 });
                }
                if ui
                    .selectable_label(state.loop_playback, "Loop")
                    .on_hover_text("Toggle loop playback")
                    .clicked()
                {
                    state.loop_playback = !state.loop_playback;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "TCG  {}",
                            tc.format_timeline_frames(
                                tl.playhead_frame,
                                nle_core::DEFAULT_TIMELINE_START_HOUR
                            )
                        ))
                        .monospace()
                        .strong()
                        .size(11.0_f32)
                        .color(theme::TEXT_PRIMARY),
                    );
                    ui.separator();
                    ui.add(
                        egui::Slider::new(&mut state.timeline_zoom, 0.4_f32..=4.0_f32)
                            .show_value(false),
                    )
                    .on_hover_text("Timeline zoom");
                    ui.label(
                        egui::RichText::new("Zoom")
                            .size(9.5_f32)
                            .color(theme::TEXT_MUTED),
                    );
                });
            });
        });

    ui.add_space(3.0_f32);

    // ── LOWER ROW: SIGNATURE DUAL TIMELINE (Upper Macro + Lower Detail) ──────
    let total_frames = tl.total_duration_frames().max(24) as f32;
    let lane_left_pad = 152.0_f32;
    let lane_w = (avail.x - lane_left_pad).max(200.0_f32);

    let macro_h = (dual_h * 0.34_f32).max(46.0_f32);
    let detail_h = (dual_h - macro_h - 6.0_f32).max(88.0_f32);

    // 1. Upper Macro Overview Timeline (full duration)
    let (m_full, _) = ui.allocate_exact_size(Vec2::new(avail.x, macro_h), Sense::hover());
    let p_m = ui.painter_at(m_full);
    p_m.rect_filled(m_full, CornerRadius::ZERO, theme::BG_LANE);
    p_m.rect_stroke(
        m_full,
        CornerRadius::ZERO,
        Stroke::new(1.0_f32, theme::BORDER),
        StrokeKind::Inside,
    );
    let m_lane = Rect::from_min_size(
        Pos2::new(m_full.left() + lane_left_pad, m_full.top()),
        Vec2::new(lane_w, macro_h),
    );
    p_m.line_segment(
        [
            Pos2::new(m_lane.left(), m_full.top()),
            Pos2::new(m_lane.left(), m_full.bottom()),
        ],
        Stroke::new(1.0_f32, theme::BORDER_STRONG),
    );
    p_m.text(
        Pos2::new(m_full.left() + 8.0_f32, m_full.center().y),
        Align2::LEFT_CENTER,
        "OVERVIEW",
        FontId::monospace(8.5_f32),
        theme::TEXT_MUTED,
    );

    // SMPTE tick ruler along top of Overview strip
    {
        let ruler_h = 14.0_f32;
        p_m.rect_filled(
            Rect::from_min_size(m_lane.min, Vec2::new(lane_w, ruler_h)),
            CornerRadius::ZERO,
            Color32::from_rgb(20, 21, 26),
        );
        let major_step = (total_frames / 6.0_f32).max(24.0_f32) as i64;
        let mut f = 0_i64;
        while f <= total_frames as i64 {
            let x = m_lane.left() + (f as f32 / total_frames) * lane_w;
            p_m.line_segment(
                [
                    Pos2::new(x, m_lane.top()),
                    Pos2::new(x, m_lane.top() + 8.0_f32),
                ],
                Stroke::new(1.0_f32, theme::BORDER_STRONG),
            );
            p_m.text(
                Pos2::new(x + 3.0_f32, m_lane.top() + 2.0_f32),
                Align2::LEFT_TOP,
                tc.format_timeline_frames(f, nle_core::DEFAULT_TIMELINE_START_HOUR),
                FontId::monospace(7.2_f32),
                theme::TEXT_MUTED,
            );
            f += major_step;
        }
    }

    let m_resp = ui.interact(
        m_lane,
        ui.id().with("cut_macro_tl"),
        Sense::click_and_drag(),
    );
    if (m_resp.clicked() || m_resp.dragged())
        && let Some(pos) = m_resp.interact_pointer_pos()
    {
        let ratio = ((pos.x - m_lane.left()) / lane_w).clamp(0.0_f32, 1.0_f32);
        engine.scrub_playhead((ratio * total_frames).round() as i64, 0.0);
    }

    for (ti, track) in tl.tracks.iter().enumerate() {
        let row_y = m_lane.top()
            + 10.0_f32
            + (ti as f32) * ((macro_h - 14.0_f32) / tl.tracks.len().max(1) as f32);
        let row_h = ((macro_h - 16.0_f32) / tl.tracks.len().max(1) as f32 - 2.0_f32).max(5.0_f32);
        for clip in &track.clips {
            let x0 = m_lane.left() + (clip.start_frame as f32 / total_frames) * lane_w;
            let cw = ((clip.duration_frames as f32 / total_frames) * lane_w).max(3.0_f32);
            let col = theme::parse_hex_color(&clip.color_hex, Color32::from_rgb(70, 74, 86));
            p_m.rect_filled(
                Rect::from_min_size(Pos2::new(x0, row_y), Vec2::new(cw, row_h)),
                CornerRadius::same(1),
                col,
            );
        }
    }
    let m_ph_x = m_lane.left() + (tl.playhead_frame as f32 / total_frames) * lane_w;
    p_m.line_segment(
        [
            Pos2::new(m_ph_x, m_lane.top()),
            Pos2::new(m_ph_x, m_lane.bottom()),
        ],
        Stroke::new(1.5_f32, Color32::WHITE),
    );

    ui.add_space(4.0_f32);

    // 2. Lower Detailed Zoomed Timeline (zoomable & wheel-scrollable)
    let half_win = ((72.0_f32 / state.timeline_zoom.max(0.25_f32)).round() as i64).clamp(18, 480);
    let win_start = ((tl.playhead_frame - half_win) as f32 + state.scroll_frames)
        .max(0.0_f32)
        .round() as i64;
    let win_end = win_start + half_win * 2;
    let win_span = (win_end - win_start).max(1) as f32;

    let (d_full, _) = ui.allocate_exact_size(Vec2::new(avail.x, detail_h), Sense::hover());
    let p_d = ui.painter_at(d_full);
    p_d.rect_filled(d_full, CornerRadius::ZERO, theme::BG_LANE);
    p_d.rect_stroke(
        d_full,
        CornerRadius::ZERO,
        Stroke::new(1.0_f32, theme::BORDER),
        StrokeKind::Inside,
    );
    let d_lane = Rect::from_min_size(
        Pos2::new(d_full.left() + lane_left_pad, d_full.top()),
        Vec2::new(lane_w, detail_h),
    );
    // Detail SMPTE tick ruler
    {
        let ruler_h = 16.0_f32;
        p_d.rect_filled(
            Rect::from_min_size(d_lane.min, Vec2::new(lane_w, ruler_h)),
            CornerRadius::ZERO,
            Color32::from_rgb(20, 21, 26),
        );
        let major_step = ((win_span / 6.0_f32).max(12.0_f32)) as i64;
        let first_tick = ((win_start + major_step - 1) / major_step) * major_step;
        let mut f = first_tick.max(win_start);
        while f <= win_end {
            let x = d_lane.left() + ((f - win_start) as f32 / win_span) * lane_w;
            p_d.line_segment(
                [
                    Pos2::new(x, d_lane.top()),
                    Pos2::new(x, d_lane.top() + 9.0_f32),
                ],
                Stroke::new(1.0_f32, theme::BORDER_STRONG),
            );
            p_d.text(
                Pos2::new(x + 3.0_f32, d_lane.top() + 2.0_f32),
                Align2::LEFT_TOP,
                tc.format_timeline_frames(f, nle_core::DEFAULT_TIMELINE_START_HOUR),
                FontId::monospace(7.5_f32),
                theme::TEXT_MUTED,
            );
            f += major_step;
        }
    }
    // Dedicated bottom horizontal scrollbar strip along the bottom edge of Detail lane
    {
        let sb_h = 8.0_f32;
        let sb_track = Rect::from_min_size(
            Pos2::new(d_lane.left(), d_lane.bottom() - sb_h),
            Vec2::new(lane_w, sb_h),
        );
        p_d.rect_filled(sb_track, CornerRadius::ZERO, Color32::from_rgb(15, 16, 20));
        let span_ratio = (win_span / total_frames.max(win_span)).clamp(0.08_f32, 1.0_f32);
        let thumb_w = (lane_w * span_ratio).max(28.0_f32);
        let max_off = (total_frames - win_span).max(1.0_f32);
        let pos_ratio = (state.scroll_frames.max(0.0_f32) / max_off).clamp(0.0_f32, 1.0_f32);
        let thumb_x = sb_track.left() + pos_ratio * (lane_w - thumb_w);
        let sb_thumb = Rect::from_min_size(
            Pos2::new(thumb_x, sb_track.top() + 1.0_f32),
            Vec2::new(thumb_w, sb_h - 2.0_f32),
        );
        p_d.rect_filled(
            sb_thumb,
            CornerRadius::same(3),
            Color32::from_rgb(78, 82, 94),
        );
        let sb_resp = ui.interact(sb_track, ui.id().with("cut_bottom_hscroll"), Sense::drag());
        if sb_resp.dragged() {
            state.scroll_frames = (state.scroll_frames
                + sb_resp.drag_delta().x * (max_off / lane_w.max(1.0_f32)))
            .clamp(0.0_f32, max_off);
        }
    }
    let d_resp = ui.interact(d_lane, ui.id().with("cut_detail_scroll"), Sense::hover());
    if d_resp.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta);
        if scroll.x.abs() > 0.1_f32 || scroll.y.abs() > 0.1_f32 {
            let delta = if scroll.x.abs() > scroll.y.abs() {
                -scroll.x
            } else {
                -scroll.y
            };
            state.scroll_frames = (state.scroll_frames + delta * 0.4_f32)
                .clamp(-(tl.playhead_frame as f32), total_frames);
        }
    }
    p_d.line_segment(
        [
            Pos2::new(d_lane.left(), d_full.top()),
            Pos2::new(d_lane.left(), d_full.bottom()),
        ],
        Stroke::new(1.0_f32, theme::BORDER_STRONG),
    );
    p_d.text(
        Pos2::new(d_full.left() + 8.0_f32, d_full.top() + 8.0_f32),
        Align2::LEFT_TOP,
        "DETAIL",
        FontId::monospace(8.5_f32),
        theme::TEXT_MUTED,
    );

    // Left quick tool indicators (Select / Blade)
    let sel_rect = Rect::from_min_size(
        Pos2::new(d_full.left() + 8.0_f32, d_full.top() + 24.0_f32),
        Vec2::new(30.0_f32, 16.0_f32),
    );
    let bld_rect = Rect::from_min_size(
        Pos2::new(d_full.left() + 42.0_f32, d_full.top() + 24.0_f32),
        Vec2::new(30.0_f32, 16.0_f32),
    );
    p_d.rect_filled(
        sel_rect,
        CornerRadius::same(2),
        if snap.active_tool == Tool::Select {
            theme::ACCENT_RED
        } else {
            theme::BG_PANEL_RAISED
        },
    );
    p_d.text(
        sel_rect.center(),
        Align2::CENTER_CENTER,
        "Sel",
        FontId::proportional(8.5_f32),
        Color32::WHITE,
    );
    p_d.rect_filled(
        bld_rect,
        CornerRadius::same(2),
        if snap.active_tool == Tool::Blade {
            theme::ACCENT_RED
        } else {
            theme::BG_PANEL_RAISED
        },
    );
    p_d.text(
        bld_rect.center(),
        Align2::CENTER_CENTER,
        "Cut",
        FontId::proportional(8.5_f32),
        Color32::WHITE,
    );
    if ui
        .interact(sel_rect, ui.id().with("cut_sel_btn"), Sense::click())
        .clicked()
    {
        engine.apply_action(Action::SelectTool { tool: Tool::Select });
    }
    if ui
        .interact(bld_rect, ui.id().with("cut_bld_btn"), Sense::click())
        .clicked()
    {
        engine.apply_action(Action::SelectTool { tool: Tool::Blade });
    }

    let drag_info = state
        .active_drag
        .as_ref()
        .map(|d| (d.label().to_owned(), d.tag(), d.accent()));
    let pointer_pos = ui.ctx().pointer_latest_pos();
    let primary_released = ui.ctx().input(|i| i.pointer.any_released());
    if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
        state.active_drag = None;
        state.clip_drag = None;
    }
    if let (Some(cd), Some(pos)) = (state.clip_drag.as_mut(), pointer_pos) {
        let ptr_frame = win_start as f32 + ((pos.x - d_lane.left()) / lane_w) * win_span;
        cd.current_start_frame = (ptr_frame - cd.grab_frame_offset).round().max(0.0_f32) as i64;
    }
    let mut drop_clip_target: Option<(u64, u64, i64, TrackKind)> = None;
    let mut drop_track_target: Option<(u64, TrackKind)> = None;
    let mut started_clip_drag: Option<CutClipDrag> = None;
    let mut clip_drag_target_row_y: Option<f32> = None;

    let d_row_h = ((detail_h - 24.0_f32) / tl.tracks.len().max(1) as f32).max(20.0_f32);
    let mut v_idx = 0_usize;
    let mut a_idx = 0_usize;
    for (ti, track) in tl.tracks.iter().enumerate() {
        let ry = d_lane.top() + 20.0_f32 + (ti as f32) * d_row_h;
        let row_rect =
            Rect::from_min_size(Pos2::new(d_lane.left(), ry), Vec2::new(lane_w, d_row_h));
        if let (Some((_, _, drag_accent)), Some(pos)) = (&drag_info, pointer_pos)
            && row_rect.contains(pos)
        {
            drop_track_target = Some((track.id, track.kind));
            p_d.rect_filled(
                row_rect,
                CornerRadius::ZERO,
                drag_accent.gamma_multiply(0.08_f32),
            );
        }
        if let (Some(cd), Some(pos)) = (state.clip_drag.as_mut(), pointer_pos) {
            if row_rect.contains(pos) {
                let compatible = track.kind == cd.source_kind && !track.locked;
                if compatible {
                    cd.target_track_id = track.id;
                    let accent = if track.kind == TrackKind::Audio {
                        theme::CLIP_AUDIO_GREEN
                    } else {
                        theme::CLIP_VIDEO_BLUE
                    };
                    p_d.rect_filled(
                        row_rect,
                        CornerRadius::ZERO,
                        accent.gamma_multiply(0.14_f32),
                    );
                    p_d.rect_stroke(
                        row_rect,
                        CornerRadius::ZERO,
                        Stroke::new(1.2_f32, accent.gamma_multiply(0.75_f32)),
                        StrokeKind::Inside,
                    );
                } else {
                    p_d.rect_filled(
                        row_rect,
                        CornerRadius::ZERO,
                        theme::ACCENT_RED.gamma_multiply(0.07_f32),
                    );
                }
            }
            if track.id == cd.target_track_id {
                clip_drag_target_row_y = Some(ry);
            }
        }
        let kind_tag = if track.kind == TrackKind::Audio {
            a_idx += 1;
            format!("A{a_idx}")
        } else {
            v_idx += 1;
            format!("V{v_idx}")
        };
        let badge_col = if track.kind == TrackKind::Audio {
            theme::CLIP_AUDIO_GREEN
        } else {
            theme::CLIP_VIDEO_BLUE
        };
        p_d.line_segment(
            [Pos2::new(d_full.left(), ry), Pos2::new(d_full.right(), ry)],
            Stroke::new(0.5_f32, Color32::from_rgba_unmultiplied(80, 84, 96, 80)),
        );
        p_d.text(
            Pos2::new(d_full.left() + 8.0_f32, ry + d_row_h * 0.5_f32),
            Align2::LEFT_CENTER,
            &kind_tag,
            FontId::monospace(9.0_f32),
            badge_col,
        );
        p_d.text(
            Pos2::new(d_full.left() + 26.0_f32, ry + d_row_h * 0.5_f32),
            Align2::LEFT_CENTER,
            track.name.chars().take(6).collect::<String>(),
            FontId::proportional(8.5_f32),
            theme::TEXT_SECONDARY,
        );
        if track.kind == TrackKind::Audio {
            let m_rect = Rect::from_min_size(
                Pos2::new(d_lane.left() - 26.0_f32, ry + d_row_h * 0.5_f32 - 6.0_f32),
                Vec2::new(11.0_f32, 12.0_f32),
            );
            let s_rect = Rect::from_min_size(
                Pos2::new(d_lane.left() - 13.0_f32, ry + d_row_h * 0.5_f32 - 6.0_f32),
                Vec2::new(11.0_f32, 12.0_f32),
            );
            p_d.rect_filled(
                m_rect,
                CornerRadius::same(2),
                if track.muted {
                    theme::ACCENT_RED
                } else {
                    theme::BG_PANEL_RAISED
                },
            );
            p_d.text(
                m_rect.center(),
                Align2::CENTER_CENTER,
                "M",
                FontId::monospace(7.5_f32),
                Color32::WHITE,
            );
            p_d.rect_filled(
                s_rect,
                CornerRadius::same(2),
                if track.solo {
                    theme::ACCENT_AMBER
                } else {
                    theme::BG_PANEL_RAISED
                },
            );
            p_d.text(
                s_rect.center(),
                Align2::CENTER_CENTER,
                "S",
                FontId::monospace(7.5_f32),
                Color32::WHITE,
            );
            if ui
                .interact(
                    m_rect,
                    ui.id().with(("cut_trk_m", track.id)),
                    Sense::click(),
                )
                .clicked()
            {
                engine.toggle_track_mute(track.id);
            }
            if ui
                .interact(
                    s_rect,
                    ui.id().with(("cut_trk_s", track.id)),
                    Sense::click(),
                )
                .clicked()
            {
                engine.toggle_track_solo(track.id);
            }
        }
        for clip in &track.clips {
            let cs = clip.start_frame.max(win_start);
            let ce = clip.end_frame().min(win_end);
            if ce <= cs {
                continue;
            }
            let x0 = d_lane.left() + ((cs - win_start) as f32 / win_span) * lane_w;
            let cw = (((ce - cs) as f32 / win_span) * lane_w).max(6.0_f32);
            let c_rect = Rect::from_min_size(
                Pos2::new(x0, ry + 2.0_f32),
                Vec2::new(cw, d_row_h - 4.0_f32),
            );
            let is_sel = snap.selected_clip_id == Some(clip.id);
            let is_being_dragged = state
                .clip_drag
                .as_ref()
                .is_some_and(|cd| cd.clip_id == clip.id);
            let is_drop_hover =
                drag_info.is_some() && pointer_pos.is_some_and(|p| c_rect.contains(p));
            if is_drop_hover {
                drop_clip_target = Some((clip.id, track.id, clip.start_frame, track.kind));
            }
            let base = if is_sel && track.kind == TrackKind::Video {
                Color32::from_rgb(174, 122, 44)
            } else if track.kind == TrackKind::Audio {
                Color32::from_rgb(38, 102, 86)
            } else {
                theme::parse_hex_color(&clip.color_hex, Color32::from_rgb(64, 108, 148))
            };
            let fill_col = if is_being_dragged {
                base.gamma_multiply(0.35_f32)
            } else {
                base
            };
            p_d.rect_filled(c_rect, CornerRadius::same(3), fill_col);
            if let (true, Some((_, _, drag_accent))) = (is_drop_hover, &drag_info) {
                p_d.rect_filled(
                    c_rect,
                    CornerRadius::same(3),
                    drag_accent.gamma_multiply(0.22_f32),
                );
            }
            p_d.rect_stroke(
                c_rect,
                CornerRadius::same(3),
                Stroke::new(
                    if is_drop_hover {
                        2.2_f32
                    } else if is_sel {
                        1.5_f32
                    } else {
                        0.8_f32
                    },
                    if let (true, Some((_, _, drag_accent))) = (is_drop_hover, &drag_info) {
                        *drag_accent
                    } else if is_sel {
                        theme::ACCENT_AMBER
                    } else {
                        Color32::from_rgba_unmultiplied(220, 228, 240, 65)
                    },
                ),
                StrokeKind::Inside,
            );
            let c_resp = ui.interact(
                c_rect,
                ui.id().with(("cut_clip", clip.id)),
                Sense::click_and_drag(),
            );
            if c_resp.clicked() {
                engine.select_clip(Some(clip.id));
            }
            if c_resp.drag_started()
                && !track.locked
                && state.active_drag.is_none()
                && state.clip_drag.is_none()
                && snap.active_tool == Tool::Select
            {
                let grab_ptr = c_resp.interact_pointer_pos().or(pointer_pos);
                let ptr_frame = grab_ptr.map_or(clip.start_frame as f32, |p| {
                    win_start as f32 + ((p.x - d_lane.left()) / lane_w) * win_span
                });
                engine.select_clip(Some(clip.id));
                started_clip_drag = Some(CutClipDrag {
                    clip_id: clip.id,
                    source_track_id: track.id,
                    source_kind: track.kind,
                    orig_start_frame: clip.start_frame,
                    grab_frame_offset: ptr_frame - clip.start_frame as f32,
                    current_start_frame: clip.start_frame,
                    target_track_id: track.id,
                    clip_name: clip.name.clone(),
                    duration_frames: clip.duration_frames,
                });
            }
            if track.kind == TrackKind::Audio && !snap.waveform_samples.is_empty() {
                let bars = snap
                    .waveform_samples
                    .len()
                    .min((cw / 4.0_f32) as usize)
                    .max(1);
                let step = cw / bars as f32;
                let my = c_rect.center().y;
                for i in 0..bars {
                    let s = snap.waveform_samples[i % snap.waveform_samples.len()];
                    let bh = s * (c_rect.height() * 0.4_f32);
                    let bx = c_rect.left() + i as f32 * step + 1.0_f32;
                    p_d.line_segment(
                        [Pos2::new(bx, my - bh), Pos2::new(bx, my + bh)],
                        Stroke::new(1.5_f32, theme::ACCENT_GREEN),
                    );
                }
            }
            if cw > 36.0_f32 {
                p_d.text(
                    Pos2::new(c_rect.left() + 6.0_f32, c_rect.top() + 3.0_f32),
                    Align2::LEFT_TOP,
                    &clip.name,
                    FontId::proportional(9.5_f32),
                    Color32::WHITE,
                );
            }
            if let (true, Some((_, drag_tag, drag_accent))) = (is_drop_hover, &drag_info)
                && cw > 48.0_f32
            {
                p_d.text(
                    Pos2::new(c_rect.right() - 5.0_f32, c_rect.bottom() - 3.0_f32),
                    Align2::RIGHT_BOTTOM,
                    format!("+ {drag_tag}"),
                    FontId::monospace(7.5_f32),
                    *drag_accent,
                );
            }
        }
    }

    if let Some(new_cd) = started_clip_drag {
        state.clip_drag = Some(new_cd);
    }

    // Ghost preview of active clip drag across tracks on DETAIL lane
    if let (Some(cd), Some(target_ry)) = (&state.clip_drag, clip_drag_target_row_y) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        let gs = cd.current_start_frame.max(win_start);
        let ge = cd
            .current_start_frame
            .saturating_add(cd.duration_frames)
            .min(win_end);
        if ge > gs {
            let gx0 = d_lane.left() + ((gs - win_start) as f32 / win_span) * lane_w;
            let gw = (((ge - gs) as f32 / win_span) * lane_w).max(8.0_f32);
            let g_rect = Rect::from_min_size(
                Pos2::new(gx0, target_ry + 2.0_f32),
                Vec2::new(gw, d_row_h - 4.0_f32),
            );
            let accent = if cd.source_kind == TrackKind::Audio {
                theme::CLIP_AUDIO_GREEN
            } else {
                theme::CLIP_VIDEO_BLUE
            };
            p_d.rect_filled(
                g_rect,
                CornerRadius::same(3),
                accent.gamma_multiply(0.32_f32),
            );
            p_d.rect_stroke(
                g_rect,
                CornerRadius::same(3),
                Stroke::new(1.8_f32, accent),
                StrokeKind::Inside,
            );
            if gw > 36.0_f32 {
                p_d.text(
                    Pos2::new(g_rect.left() + 6.0_f32, g_rect.top() + 3.0_f32),
                    Align2::LEFT_TOP,
                    &cd.clip_name,
                    FontId::proportional(9.5_f32),
                    Color32::WHITE,
                );
            }
        }
    }

    // Commit clip drag release (horizontal, cross-track, or auto-create new track above/below)
    if primary_released && let Some(cd) = state.clip_drag.take() {
        let drag_y = pointer_pos.map(|p| p.y);
        if drag_y.is_some_and(|y| y < d_lane.top() - 2.0_f32) {
            let _ = engine.move_clip_to_new_track(cd.clip_id, cd.current_start_frame, true);
        } else if drag_y.is_some_and(|y| y > d_lane.bottom() + 2.0_f32) {
            let _ = engine.move_clip_to_new_track(cd.clip_id, cd.current_start_frame, false);
        } else if cd.target_track_id != cd.source_track_id {
            let _ =
                engine.move_clip_to_track(cd.clip_id, cd.target_track_id, cd.current_start_frame);
        } else if cd.current_start_frame != cd.orig_start_frame {
            let _ = engine.move_clip(cd.clip_id, cd.current_start_frame, None);
        }
    }

    // Handle active drag release / drop mutations onto Cut DETAIL timeline
    if primary_released && let Some(payload) = state.active_drag.take() {
        let drop_frame = pointer_pos.filter(|p| d_lane.contains(*p)).map(|p| {
            let ratio = ((p.x - d_lane.left()) / lane_w).clamp(0.0_f32, 1.0_f32);
            (win_start as f32 + ratio * win_span).round().max(0.0_f32) as i64
        });
        match payload {
            CutDragPayload::Transition { name } => {
                if let Some((clip_id, ..)) = drop_clip_target {
                    engine.select_clip(Some(clip_id));
                    let spec = nle_core::ClipTransitionSpec {
                        kind: name,
                        duration_frames: 12,
                        alignment: nle_core::TransitionAlignment::Center,
                        ease: nle_core::TransitionEase::Linear,
                    };
                    engine.set_selected_clip_transition(Some(spec));
                }
            }
            CutDragPayload::Title { name } => {
                let target = if let Some((_, tid, start_f, TrackKind::Video)) = drop_clip_target {
                    Some((tid, drop_frame.unwrap_or(start_f)))
                } else if let Some((tid, TrackKind::Video)) = drop_track_target {
                    Some((tid, drop_frame.unwrap_or(tl.playhead_frame)))
                } else if let Some(frame) = drop_frame {
                    tl.tracks
                        .iter()
                        .find(|t| t.kind == TrackKind::Video && !t.locked)
                        .map(|t| (t.id, frame))
                } else {
                    None
                };
                if let Some((tid, start_f)) = target {
                    let dur = (i64::from(tl.fps) * 3).max(24);
                    engine.add_title_clip(tid, start_f, dur, &name);
                }
            }
            CutDragPayload::Effect { name } => {
                if let Some((clip_id, ..)) = drop_clip_target {
                    engine.select_clip(Some(clip_id));
                    let existing = tl
                        .tracks
                        .iter()
                        .flat_map(|t| t.clips.iter())
                        .find(|c| c.id == clip_id)
                        .and_then(|c| c.node_graph.clone());
                    let mut graph = existing.unwrap_or_default();
                    let next_node_id = graph
                        .nodes
                        .iter()
                        .map(|n| n.id)
                        .max()
                        .unwrap_or(0)
                        .saturating_add(1);
                    let lower = name.to_ascii_lowercase();
                    let params = if lower.contains("blur") {
                        nle_core::NodeGraphParams::Blur { radius: 8.0_f32 }
                    } else if lower.contains("glow")
                        || lower.contains("haze")
                        || lower.contains("flare")
                        || lower.contains("light")
                    {
                        nle_core::NodeGraphParams::ColorCorrect {
                            lift: 0.0_f32,
                            gamma: 1.08_f32,
                            gain: 1.12_f32,
                            saturation: 1.05_f32,
                        }
                    } else {
                        nle_core::NodeGraphParams::Identity
                    };
                    let pos_x = 120.0_f32 + (graph.nodes.len() as f32 * 140.0_f32);
                    if let Some(prev_id) = graph.nodes.last().map(|n| n.id) {
                        graph.links.push(nle_core::ClipGraphLink {
                            from: prev_id,
                            to: next_node_id,
                        });
                    }
                    graph.nodes.push(nle_core::ClipGraphNode {
                        id: next_node_id,
                        name: name.clone(),
                        kind: name,
                        pos_x,
                        pos_y: 80.0_f32,
                        bypassed: false,
                        params,
                        comments: String::new(),
                        frame_script: String::new(),
                        keyframes: Vec::new(),
                    });
                    graph.selected = Some(next_node_id);
                    engine.set_selected_clip_node_graph(Some(graph));
                }
            }
            CutDragPayload::MediaAsset {
                asset_id, is_audio, ..
            } => {
                if let Some(frame) = drop_frame {
                    let want_kind = if is_audio {
                        TrackKind::Audio
                    } else {
                        TrackKind::Video
                    };
                    let target_tid = drop_track_target
                        .filter(|(_, k)| *k == want_kind)
                        .map(|(tid, _)| tid)
                        .or_else(|| {
                            tl.tracks
                                .iter()
                                .find(|t| t.kind == want_kind && !t.locked)
                                .map(|t| t.id)
                        })
                        .unwrap_or(if is_audio { 3 } else { 1 });
                    engine.append_media_asset(asset_id, target_tid, Some(frame));
                }
            }
        }
    }

    // Crisp amber/orange detail playhead with diamond cap (matching studio mockup)
    let d_ph_x = d_lane.left() + ((tl.playhead_frame - win_start) as f32 / win_span) * lane_w;
    p_d.line_segment(
        [
            Pos2::new(d_ph_x, d_lane.top() + 9.0_f32),
            Pos2::new(d_ph_x, d_lane.bottom()),
        ],
        Stroke::new(1.8_f32, theme::ACCENT_AMBER),
    );
    p_d.add(Shape::convex_polygon(
        vec![
            Pos2::new(d_ph_x, d_lane.top()),
            Pos2::new(d_ph_x + 5.5_f32, d_lane.top() + 5.0_f32),
            Pos2::new(d_ph_x, d_lane.top() + 10.0_f32),
            Pos2::new(d_ph_x - 5.5_f32, d_lane.top() + 5.0_f32),
        ],
        theme::ACCENT_AMBER,
        Stroke::NONE,
    ));

    // ── BOTTOM PARAMETERS KEYFRAME DOPE-SHEET (matching real Cut layout) ───
    if state.show_parameters {
        // Draggable horizontal splitter: Timeline | Parameters Dope-Sheet
        let (psp_rect, psp_resp) =
            ui.allocate_exact_size(Vec2::new(avail.x, 5.0_f32), Sense::drag());
        if psp_resp.hovered() || psp_resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            ui.painter()
                .rect_filled(psp_rect, CornerRadius::ZERO, theme::BORDER_STRONG);
        }
        if psp_resp.dragged() {
            state.params_height =
                (state.params_height - psp_resp.drag_delta().y).clamp(64.0_f32, 260.0_f32);
        }
        egui::Frame::NONE
            .fill(theme::BG_PANEL)
            .stroke(Stroke::new(1.0_f32, theme::BORDER))
            .inner_margin(egui::Margin::symmetric(0, 0))
            .show(ui, |ui| {
                let panel_w = avail.x;
                let left_w = lane_left_pad;
                let lane_w = (panel_w - left_w).max(160.0_f32);
                let row_h = 16.0_f32;
                let hdr_h = 20.0_f32;

                // Header bar
                let (hr, _) = ui.allocate_exact_size(Vec2::new(panel_w, hdr_h), Sense::hover());
                let hp = ui.painter_at(hr);
                hp.rect_filled(hr, CornerRadius::ZERO, theme::BG_BAR);
                hp.line_segment(
                    [
                        Pos2::new(hr.left(), hr.bottom()),
                        Pos2::new(hr.right(), hr.bottom()),
                    ],
                    Stroke::new(1.0_f32, theme::BORDER),
                );
                let sel_clip = snap.selected_clip_id.and_then(|id| {
                    tl.tracks
                        .iter()
                        .flat_map(|t| t.clips.iter())
                        .find(|c| c.id == id)
                });
                hp.text(
                    Pos2::new(hr.left() + 10.0_f32, hr.center().y),
                    Align2::LEFT_CENTER,
                    "Parameters",
                    FontId::proportional(10.5_f32),
                    theme::TEXT_PRIMARY,
                );
                let clip_lbl = sel_clip.map_or("No clip selected", |c| c.name.as_str());
                hp.text(
                    Pos2::new(hr.left() + 86.0_f32, hr.center().y),
                    Align2::LEFT_CENTER,
                    clip_lbl,
                    FontId::proportional(9.5_f32),
                    theme::TEXT_MUTED,
                );
                hp.text(
                    Pos2::new(hr.right() - 10.0_f32, hr.center().y),
                    Align2::RIGHT_CENTER,
                    format!(
                        "Playhead {}f  ·  In {}  ·  Out {}",
                        tl.playhead_frame,
                        tl.mark_in
                            .map_or_else(|| "—".to_owned(), |f| format!("{f}f")),
                        tl.mark_out
                            .map_or_else(|| "—".to_owned(), |f| format!("{f}f"))
                    ),
                    FontId::monospace(8.5_f32),
                    theme::TEXT_MUTED,
                );

                // Full scrollable multi-group Parameters dope-sheet (matching real Cut layout)
                let groups: [(&str, &[(&str, Color32)]); 7] = [
                    (
                        "Transform",
                        &[
                            ("Zoom X", Color32::from_rgb(70, 152, 232)),
                            ("Zoom Y", Color32::from_rgb(220, 74, 68)),
                            ("Position X", Color32::from_rgb(228, 200, 62)),
                            ("Position Y", Color32::from_rgb(168, 96, 224)),
                            ("Rotation Angle", Color32::from_rgb(232, 128, 56)),
                            ("Anchor Point X", Color32::from_rgb(90, 186, 178)),
                            ("Anchor Point Y", Color32::from_rgb(90, 186, 178)),
                            ("Pitch", Color32::from_rgb(122, 170, 220)),
                            ("Yaw", Color32::from_rgb(122, 170, 220)),
                            ("Flip X", Color32::from_rgb(156, 160, 172)),
                            ("Flip Y", Color32::from_rgb(156, 160, 172)),
                        ],
                    ),
                    (
                        "Crop",
                        &[
                            ("Crop Left", Color32::from_rgb(232, 176, 62)),
                            ("Crop Right", Color32::from_rgb(232, 176, 62)),
                            ("Crop Top", Color32::from_rgb(232, 176, 62)),
                            ("Crop Bottom", Color32::from_rgb(232, 176, 62)),
                            ("Softness", Color32::from_rgb(214, 198, 96)),
                            ("Retain Image Pos", Color32::from_rgb(156, 160, 172)),
                        ],
                    ),
                    (
                        "Composite",
                        &[
                            ("Composite Mode", Color32::from_rgb(156, 160, 172)),
                            ("Opacity", Color32::from_rgb(228, 228, 236)),
                        ],
                    ),
                    (
                        "Lens Correction",
                        &[("Distortion", Color32::from_rgb(86, 174, 212))],
                    ),
                    (
                        "Dynamic Zoom",
                        &[
                            ("Ease", Color32::from_rgb(186, 122, 220)),
                            ("Start", Color32::from_rgb(76, 186, 122)),
                            ("End", Color32::from_rgb(220, 74, 68)),
                        ],
                    ),
                    (
                        "Speed & Retime",
                        &[
                            ("Speed %", Color32::from_rgb(86, 174, 212)),
                            ("Retime Frame", Color32::from_rgb(232, 146, 62)),
                            ("Retime Speed", Color32::from_rgb(232, 146, 62)),
                        ],
                    ),
                    (
                        "Audio",
                        &[
                            ("Volume", Color32::from_rgb(76, 196, 118)),
                            ("Pan", Color32::from_rgb(86, 174, 212)),
                            ("Pitch (Semitones)", Color32::from_rgb(232, 186, 62)),
                            ("Pitch (Cents)", Color32::from_rgb(232, 186, 62)),
                        ],
                    ),
                ];

                let scroll_h = (params_h - hdr_h - 4.0_f32).max(row_h * 5.0_f32 + 16.0_f32);
                let total_rows: usize = groups.iter().map(|(_, items)| 1 + items.len()).sum();
                let content_h = (total_rows as f32 * row_h).max(scroll_h);
                egui::ScrollArea::vertical()
                    .id_salt("cut_params_scroll")
                    .max_height(scroll_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let (body_r, _) =
                            ui.allocate_exact_size(Vec2::new(panel_w, content_h), Sense::hover());
                        let bp = ui.painter_at(body_r);
                        bp.rect_filled(body_r, CornerRadius::ZERO, theme::BG_LANE);
                        bp.line_segment(
                            [
                                Pos2::new(body_r.left() + left_w, body_r.top()),
                                Pos2::new(body_r.left() + left_w, body_r.bottom()),
                            ],
                            Stroke::new(1.0_f32, theme::BORDER_STRONG),
                        );

                        let mut row_idx = 0_usize;
                        for (grp_name, items) in groups {
                            let gy = body_r.top() + row_idx as f32 * row_h;
                            bp.rect_filled(
                                Rect::from_min_size(
                                    Pos2::new(body_r.left(), gy),
                                    Vec2::new(panel_w, row_h),
                                ),
                                CornerRadius::ZERO,
                                Color32::from_rgb(24, 25, 31),
                            );
                            bp.text(
                                Pos2::new(body_r.left() + 10.0_f32, gy + row_h * 0.5_f32),
                                Align2::LEFT_CENTER,
                                format!("v  {grp_name}"),
                                FontId::proportional(9.5_f32),
                                theme::TEXT_PRIMARY,
                            );
                            bp.text(
                                Pos2::new(body_r.left() + left_w - 10.0_f32, gy + row_h * 0.5_f32),
                                Align2::RIGHT_CENTER,
                                "< ◇ >",
                                FontId::monospace(8.0_f32),
                                theme::TEXT_MUTED,
                            );
                            row_idx += 1;

                            for (name, dot_col) in items {
                                let ry = body_r.top() + row_idx as f32 * row_h;
                                if row_idx % 2 == 1 {
                                    bp.rect_filled(
                                        Rect::from_min_size(
                                            Pos2::new(body_r.left(), ry),
                                            Vec2::new(panel_w, row_h),
                                        ),
                                        CornerRadius::ZERO,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 4),
                                    );
                                }
                                bp.line_segment(
                                    [
                                        Pos2::new(body_r.left(), ry + row_h),
                                        Pos2::new(body_r.right(), ry + row_h),
                                    ],
                                    Stroke::new(
                                        0.5_f32,
                                        Color32::from_rgba_unmultiplied(70, 74, 86, 70),
                                    ),
                                );
                                bp.circle_filled(
                                    Pos2::new(body_r.left() + 24.0_f32, ry + row_h * 0.5_f32),
                                    3.0_f32,
                                    *dot_col,
                                );
                                bp.text(
                                    Pos2::new(body_r.left() + 34.0_f32, ry + row_h * 0.5_f32),
                                    Align2::LEFT_CENTER,
                                    *name,
                                    FontId::proportional(9.2_f32),
                                    theme::TEXT_SECONDARY,
                                );
                                bp.text(
                                    Pos2::new(
                                        body_r.left() + left_w - 10.0_f32,
                                        ry + row_h * 0.5_f32,
                                    ),
                                    Align2::RIGHT_CENTER,
                                    "< ◇ >",
                                    FontId::monospace(7.8_f32),
                                    theme::TEXT_MUTED,
                                );
                                row_idx += 1;
                            }
                        }

                        // Red playhead line aligned to timeline window
                        let ph_ratio = ((tl.playhead_frame - win_start) as f32 / win_span)
                            .clamp(0.0_f32, 1.0_f32);
                        let ph_x = body_r.left() + left_w + ph_ratio * lane_w;
                        bp.line_segment(
                            [
                                Pos2::new(ph_x, body_r.top()),
                                Pos2::new(ph_x, body_r.bottom()),
                            ],
                            Stroke::new(1.5_f32, theme::ACCENT_RED),
                        );
                        bp.add(Shape::convex_polygon(
                            vec![
                                Pos2::new(ph_x - 4.5_f32, body_r.top()),
                                Pos2::new(ph_x + 4.5_f32, body_r.top()),
                                Pos2::new(ph_x + 4.5_f32, body_r.top() + 5.0_f32),
                                Pos2::new(ph_x, body_r.top() + 9.0_f32),
                                Pos2::new(ph_x - 4.5_f32, body_r.top() + 5.0_f32),
                            ],
                            theme::ACCENT_RED,
                            Stroke::NONE,
                        ));
                    });
            });
    }

    // Crisp floating amber/cyan drag preview pill following the pointer
    if let (Some(drag), Some(pos)) = (&state.active_drag, pointer_pos) {
        let accent = drag.accent();
        let over_target = drop_clip_target.is_some()
            || (matches!(
                drag,
                CutDragPayload::MediaAsset { .. } | CutDragPayload::Title { .. }
            ) && d_lane.contains(pos));
        ui.ctx().set_cursor_icon(if over_target {
            egui::CursorIcon::Copy
        } else {
            egui::CursorIcon::Grabbing
        });
        let pill_painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            ui.id().with("cut_drag_pill"),
        ));
        let short_lbl: String = drag.label().chars().take(24).collect();
        let tag_text = drag.tag();
        let pill_text = if over_target {
            format!("{tag_text} · {short_lbl}  [Drop]")
        } else {
            format!("{tag_text} · {short_lbl}")
        };
        let galley =
            pill_painter.layout_no_wrap(pill_text, FontId::proportional(10.5_f32), Color32::WHITE);
        let pill_size = Vec2::new(galley.size().x + 26.0_f32, 24.0_f32);
        let pill_rect = Rect::from_min_size(pos + Vec2::new(14.0_f32, -12.0_f32), pill_size);
        pill_painter.rect_filled(
            pill_rect,
            CornerRadius::same(12),
            Color32::from_rgba_unmultiplied(16, 18, 24, 240),
        );
        pill_painter.rect_stroke(
            pill_rect,
            CornerRadius::same(12),
            Stroke::new(if over_target { 1.8_f32 } else { 1.2_f32 }, accent),
            StrokeKind::Inside,
        );
        pill_painter.circle_filled(
            Pos2::new(pill_rect.left() + 10.0_f32, pill_rect.center().y),
            3.5_f32,
            accent,
        );
        pill_painter.galley(
            Pos2::new(
                pill_rect.left() + 18.0_f32,
                pill_rect.center().y - galley.size().y * 0.5_f32,
            ),
            galley,
            Color32::WHITE,
        );
    }
}
