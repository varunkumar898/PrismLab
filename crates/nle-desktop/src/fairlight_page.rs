use crate::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, StrokeKind,
    Vec2,
};
use nle_core::{Action, EditorEngine, EditorSnapshot, TrackKind};

#[derive(Debug)]
pub struct FairlightPageState {
    pub show_mixer: bool,
    pub master_db: f32,
    pub meter_ratio: f32,
    pub mixer_width: f32,
}

impl Default for FairlightPageState {
    fn default() -> Self {
        Self::new()
    }
}

impl FairlightPageState {
    pub const fn new() -> Self {
        Self {
            show_mixer: true,
            master_db: 0.0_f32,
            meter_ratio: 0.28_f32,
            mixer_width: 150.0_f32,
        }
    }
}

pub fn draw_fairlight_toolbar(ui: &mut egui::Ui, state: &mut FairlightPageState, snap: &EditorSnapshot) {
    ui.horizontal_centered(|ui| {
        for (lbl, tip) in [
            ("Media Pool", "Toggle Media Pool bin"),
            ("Effects", "Audio effects & DSP plugins"),
            ("Index", "Track & marker index"),
            ("Groups", "Track link groups"),
            ("Sound Library", "Browse local SFX library"),
            ("ADR", "Automated dialogue replacement controls"),
        ] {
            let _ = ui
                .selectable_label(false, egui::RichText::new(lbl).size(11.0_f32).color(theme::TEXT_SECONDARY))
                .on_hover_text(tip);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(egui::RichText::new("Inspector").size(11.0_f32).color(theme::TEXT_MUTED))
                .on_hover_text("Audio track Inspector");
            ui.label(egui::RichText::new("Metadata").size(11.0_f32).color(theme::TEXT_MUTED))
                .on_hover_text("Clip audio metadata");
            let _ = ui
                .selectable_label(true, "Meters")
                .on_hover_text("24-channel level meters and Loudness readout");
            if ui
                .selectable_label(state.show_mixer, "Mixer")
                .on_hover_text("Toggle console Mixer panel")
                .clicked()
            {
                state.show_mixer = !state.show_mixer;
            }
            ui.separator();
            ui.label(egui::RichText::new(&snap.project.name).size(11.0_f32).color(theme::TEXT_SECONDARY));
        });
    });
}

pub fn draw_fairlight_page(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    state: &mut FairlightPageState,
) {
    let avail = ui.available_size();
    let meter_h = (avail.y * state.meter_ratio).clamp(95.0_f32, (avail.y - 180.0_f32).max(110.0_f32));
    let tr_h = 28.0_f32;
    let body_h = (avail.y - meter_h - tr_h - 14.0_f32).max(150.0_f32);
    let mix_w = if state.show_mixer {
        state.mixer_width.clamp(110.0_f32, (avail.x * 0.40_f32).max(160.0_f32))
    } else {
        0.0_f32
    };

    // ── TOP: 24-Ch Meters | Bus 1 | Control Room | Loudness BS.1770-1 ────────
    let (m_rect, _) = ui.allocate_exact_size(Vec2::new(avail.x, meter_h), Sense::hover());
    let p = ui.painter_at(m_rect);
    p.rect_filled(m_rect, CornerRadius::ZERO, theme::BG_BAR);
    p.rect_stroke(m_rect, CornerRadius::ZERO, Stroke::new(1.0_f32, theme::BORDER), StrokeKind::Inside);

    for ch in 0..24_usize {
        let bx = m_rect.left() + 14.0_f32 + (ch as f32) * 18.0_f32;
        if bx + 10.0_f32 > m_rect.right() - 280.0_f32 {
            break;
        }
        let bar_top = m_rect.top() + 14.0_f32;
        let bar_h = (meter_h - 24.0_f32).max(24.0_f32);
        p.rect_stroke(
            Rect::from_min_size(Pos2::new(bx, bar_top), Vec2::new(6.0_f32, bar_h)),
            CornerRadius::ZERO,
            Stroke::new(1.0_f32, theme::BORDER_STRONG),
            StrokeKind::Inside,
        );
        if snap.playing && ch < 2 {
            let level = (0.58_f32 + ((snap.project.timeline.playhead_frame as f32 + ch as f32 * 5.0_f32).sin().abs() * 0.24_f32)).clamp(0.1_f32, 0.92_f32);
            let fh = bar_h * level;
            p.rect_filled(
                Rect::from_min_size(Pos2::new(bx + 1.0_f32, bar_top + bar_h - fh), Vec2::new(4.0_f32, fh)),
                CornerRadius::ZERO,
                theme::ACCENT_GREEN,
            );
        }
    }
    p.text(
        Pos2::new(m_rect.right() - 255.0_f32, m_rect.top() + 8.0_f32),
        Align2::LEFT_TOP,
        "Bus 1    Control Room    Loudness BS.1770-1 (LU)",
        FontId::proportional(10.0_f32),
        theme::TEXT_SECONDARY,
    );
    p.text(
        Pos2::new(m_rect.right() - 135.0_f32, m_rect.center().y),
        Align2::CENTER_CENTER,
        if snap.playing { "-14.0 LUFS" } else { "— LUFS" },
        FontId::monospace(12.0_f32),
        if snap.playing { theme::ACCENT_GREEN } else { theme::TEXT_MUTED },
    );

    draw_h_splitter(ui, avail.x, |dy| {
        state.meter_ratio = (state.meter_ratio + dy / avail.y.max(1.0_f32)).clamp(0.16_f32, 0.50_f32);
    });

    // ── TRANSPORT BAR ────────────────────────────────────────────────────────
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(&snap.timecode).monospace().strong().size(14.0_f32).color(Color32::WHITE));
        ui.separator();
        if ui.small_button("<<").on_hover_text("Shuttle reverse (J)").clicked() {
            engine.apply_action(Action::ShuttleReverse);
        }
        if ui.small_button(if snap.playing { "||" } else { ">" }).on_hover_text("Play / Pause (Space)").clicked() {
            engine.apply_action(Action::TogglePlayPause);
        }
        if ui.small_button("[]").on_hover_text("Stop (K)").clicked() {
            engine.apply_action(Action::ShuttleStop);
        }
        if ui.small_button(">>").on_hover_text("Shuttle forward (L)").clicked() {
            engine.apply_action(Action::ShuttleForward);
        }
    });

    ui.add_space(3.0_f32);

    // ── LOWER: Audio Timeline + Resizable Right Mixer Strip ──────────────────
    ui.horizontal(|ui| {
        let sp_w = if state.show_mixer { 6.0_f32 } else { 0.0_f32 };
        let tl_w = (avail.x - mix_w - sp_w).max(220.0_f32);
        let (t_rect, _) = ui.allocate_exact_size(Vec2::new(tl_w, body_h), Sense::hover());
        let tp = ui.painter_at(t_rect);
        tp.rect_filled(t_rect, CornerRadius::ZERO, theme::BG_LANE);
        tp.rect_stroke(t_rect, CornerRadius::ZERO, Stroke::new(1.0_f32, theme::BORDER), StrokeKind::Inside);

        let audio_tracks: Vec<_> = snap.project.timeline.tracks.iter().filter(|t| t.kind == TrackKind::Audio).collect();
        if !audio_tracks.is_empty() {
            let row_h = (body_h - 16.0_f32).min(64.0_f32) / audio_tracks.len().max(1) as f32;
            for (i, tr) in audio_tracks.iter().enumerate() {
                let ry = t_rect.top() + 8.0_f32 + i as f32 * row_h;
                tp.rect_filled(Rect::from_min_size(Pos2::new(t_rect.left(), ry), Vec2::new(3.0_f32, row_h - 2.0_f32)), CornerRadius::ZERO, theme::ACCENT_GREEN);
                tp.text(Pos2::new(t_rect.left() + 10.0_f32, ry + row_h * 0.5_f32), Align2::LEFT_CENTER, &tr.name, FontId::proportional(10.5_f32), theme::TEXT_SECONDARY);
                tp.line_segment([Pos2::new(t_rect.left(), ry + row_h), Pos2::new(t_rect.right(), ry + row_h)], Stroke::new(1.0_f32, theme::BORDER));
            }
        }

        if state.show_mixer {
            draw_v_splitter(ui, body_h, |dx| {
                state.mixer_width = (state.mixer_width - dx).clamp(110.0_f32, (avail.x * 0.40_f32).max(160.0_f32));
            });
            ui.allocate_ui_with_layout(Vec2::new(mix_w, body_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                egui::Frame::NONE
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(mix_w - 12.0_f32, body_h - 12.0_f32));
                        ui.label(egui::RichText::new("Mixer").strong().size(11.0_f32).color(theme::TEXT_SECONDARY));
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(egui::RichText::new("Bus 1").strong().size(10.0_f32));
                                let _ = ui
                                    .add(egui::Slider::new(&mut state.master_db, -60.0_f32..=10.0_f32).vertical().show_value(false))
                                    .on_hover_text("Master Bus 1 gain fader (dB)");
                                ui.label(egui::RichText::new(format!("{:.1} dB", state.master_db)).monospace().size(9.5_f32).color(theme::TEXT_MUTED));
                            });
                            for tr in snap.project.timeline.tracks.iter().filter(|t| t.kind == TrackKind::Audio) {
                                ui.vertical(|ui| {
                                    ui.label(egui::RichText::new(&tr.name).size(9.5_f32));
                                    if ui
                                        .small_button(if tr.muted { "M*" } else { "M" })
                                        .on_hover_text("Mute track")
                                        .clicked()
                                    {
                                        engine.toggle_track_mute(tr.id);
                                    }
                                });
                            }
                        });
                    });
            });
        }
    });
}

fn draw_v_splitter(ui: &mut egui::Ui, height: f32, mut on_drag: impl FnMut(f32)) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(5.0_f32, height), Sense::drag());
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        ui.painter().rect_filled(rect, CornerRadius::ZERO, theme::BORDER_STRONG);
    }
    if resp.dragged() {
        on_drag(resp.drag_delta().x);
    }
}

fn draw_h_splitter(ui: &mut egui::Ui, width: f32, mut on_drag: impl FnMut(f32)) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 5.0_f32), Sense::drag());
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
        ui.painter().rect_filled(rect, CornerRadius::ZERO, theme::BORDER_STRONG);
    }
    if resp.dragged() {
        on_drag(resp.drag_delta().y);
    }
}
