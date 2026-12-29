use crate::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, StrokeKind,
    Vec2,
};
use nle_core::{Action, EditorEngine, EditorSnapshot, TrackKind};

#[derive(Debug)]
pub struct FairlightPageState {
    pub show_mixer: bool,
    pub show_effects: bool,
    pub show_adr: bool,
    pub fx_search: String,
    pub selected_fx: Option<usize>,
    pub adr_tab: usize,                          // 0=List, 1=Record, 2=Setup
    pub adr_cues: Vec<(String, String, String)>, // (cue_id, character, dialog)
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
            show_effects: false,
            show_adr: false,
            fx_search: String::new(),
            selected_fx: None,
            adr_tab: 0,
            adr_cues: Vec::new(),
            master_db: 0.0_f32,
            meter_ratio: 0.28_f32,
            mixer_width: 150.0_f32,
        }
    }
}

pub fn draw_fairlight_toolbar(
    ui: &mut egui::Ui,
    state: &mut FairlightPageState,
    snap: &EditorSnapshot,
) {
    ui.horizontal_centered(|ui| {
        if ui
            .selectable_label(
                state.show_effects,
                egui::RichText::new("Effects").size(11.0_f32),
            )
            .on_hover_text("Toggle 22-processor Audio FX rack")
            .clicked()
        {
            state.show_effects = !state.show_effects;
        }
        if ui
            .selectable_label(state.show_adr, egui::RichText::new("ADR").size(11.0_f32))
            .on_hover_text("Toggle Automated Dialogue Replacement cue drawer")
            .clicked()
        {
            state.show_adr = !state.show_adr;
        }
        for (lbl, tip) in [
            ("Media Pool", "Toggle Media Pool bin"),
            ("Index", "Track & marker index"),
            ("Groups", "Track link groups"),
            ("Sound Library", "Browse local SFX library"),
        ] {
            let _ = ui
                .selectable_label(
                    false,
                    egui::RichText::new(lbl)
                        .size(11.0_f32)
                        .color(theme::TEXT_SECONDARY),
                )
                .on_hover_text(tip);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new("Inspector")
                    .size(11.0_f32)
                    .color(theme::TEXT_MUTED),
            )
            .on_hover_text("Audio track Inspector");
            ui.label(
                egui::RichText::new("Metadata")
                    .size(11.0_f32)
                    .color(theme::TEXT_MUTED),
            )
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
            ui.label(
                egui::RichText::new(&snap.project.name)
                    .size(11.0_f32)
                    .color(theme::TEXT_SECONDARY),
            );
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
    let meter_h =
        (avail.y * state.meter_ratio).clamp(95.0_f32, (avail.y - 180.0_f32).max(110.0_f32));
    let tr_h = 28.0_f32;
    let body_h = (avail.y - meter_h - tr_h - 14.0_f32).max(150.0_f32);
    let mix_w = if state.show_mixer {
        state
            .mixer_width
            .clamp(110.0_f32, (avail.x * 0.40_f32).max(160.0_f32))
    } else {
        0.0_f32
    };

    // ── TOP: 24-Ch Meters | Bus 1 | Control Room | Loudness BS.1770-1 ────────
    let (m_rect, _) = ui.allocate_exact_size(Vec2::new(avail.x, meter_h), Sense::hover());
    let p = ui.painter_at(m_rect);
    p.rect_filled(m_rect, CornerRadius::ZERO, theme::BG_BAR);
    p.rect_stroke(
        m_rect,
        CornerRadius::ZERO,
        Stroke::new(1.0_f32, theme::BORDER),
        StrokeKind::Inside,
    );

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
            let gain = 10.0_f32.powf(state.master_db / 20.0_f32);
            let raw = if ch == 0 {
                snap.meter_levels.0
            } else {
                snap.meter_levels.1
            };
            let level = (raw * gain).clamp(0.0_f32, 1.0_f32);
            if level > 0.001_f32 {
                let fh = bar_h * level;
                p.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(bx + 1.0_f32, bar_top + bar_h - fh),
                        Vec2::new(4.0_f32, fh),
                    ),
                    CornerRadius::ZERO,
                    theme::ACCENT_GREEN,
                );
            }
        }
    }
    let gain = 10.0_f32.powf(state.master_db / 20.0_f32);
    let peak = (snap.meter_levels.0.max(snap.meter_levels.1) * gain).clamp(0.0_f32, 1.0_f32);
    let lufs = snap.loudness;
    let loudness_text = if lufs.integrated_lufs > -69.5_f32 || (snap.playing && peak > 0.0001_f32) {
        format!(
            "S:{:.1}  I:{:.1} LUFS  LRA:{:.1}  TP:{:.1}",
            lufs.short_term_lufs, lufs.integrated_lufs, lufs.range_lu, lufs.true_peak_dbfs
        )
    } else if snap.playing && peak > 0.0001_f32 {
        format!("{:.1} dBFS", 20.0_f32 * peak.log10())
    } else {
        "S:—  I:— LUFS  LRA:0.0  TP:-100".to_owned()
    };
    p.text(
        Pos2::new(m_rect.right() - 290.0_f32, m_rect.top() + 8.0_f32),
        Align2::LEFT_TOP,
        "Bus 1    Control Room    Loudness BS.1770-1",
        FontId::proportional(10.0_f32),
        theme::TEXT_SECONDARY,
    );
    p.text(
        Pos2::new(m_rect.right() - 150.0_f32, m_rect.center().y),
        Align2::CENTER_CENTER,
        loudness_text,
        FontId::monospace(10.5_f32),
        if lufs.integrated_lufs > -69.5_f32 || (snap.playing && peak > 0.0001_f32) {
            theme::ACCENT_GREEN
        } else {
            theme::TEXT_MUTED
        },
    );
    p.text(
        Pos2::new(m_rect.right() - 290.0_f32, m_rect.bottom() - 18.0_f32),
        Align2::LEFT_BOTTOM,
        format!(
            "FX Rack: {} processors  ·  Chain: FX -> DY -> EQ",
            nle_core::FAIRLIGHT_FX_CATALOG.len()
        ),
        FontId::proportional(9.5_f32),
        theme::TEXT_MUTED,
    );

    draw_h_splitter(ui, avail.x, |dy| {
        state.meter_ratio =
            (state.meter_ratio + dy / avail.y.max(1.0_f32)).clamp(0.16_f32, 0.50_f32);
    });

    // ── TRANSPORT BAR ────────────────────────────────────────────────────────
    ui.horizontal(|ui| {
        let tc_text = if snap.timeline_timecode.is_empty() {
            &snap.timecode
        } else {
            &snap.timeline_timecode
        };
        ui.label(
            egui::RichText::new(tc_text)
                .monospace()
                .strong()
                .size(14.0_f32)
                .color(Color32::WHITE),
        );
        if ui
            .small_button("Reset LUFS")
            .on_hover_text("Reset BS.1770-1 integrated loudness and true peak hold")
            .clicked()
        {
            engine.reset_loudness_meter();
        }
        ui.separator();
    });

    if state.show_effects {
        egui::Frame::NONE
            .fill(theme::BG_PANEL)
            .stroke(Stroke::new(1.0_f32, theme::BORDER))
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Audio FX Rack (22)")
                            .strong()
                            .size(11.0_f32)
                            .color(theme::TEXT_SECONDARY),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut state.fx_search)
                            .hint_text("Search FX...")
                            .desired_width(140.0_f32),
                    );
                });
                let query = state.fx_search.trim().to_ascii_lowercase();
                egui::ScrollArea::horizontal()
                    .id_salt("fairlight_fx_strip")
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0_f32;
                            for (idx, fx) in nle_core::FAIRLIGHT_FX_CATALOG.iter().enumerate() {
                                if !query.is_empty() && !fx.to_ascii_lowercase().contains(&query) {
                                    continue;
                                }
                                let selected = state.selected_fx == Some(idx);
                                let (crect, cresp) = ui.allocate_exact_size(
                                    Vec2::new(118.0_f32, 24.0_f32),
                                    Sense::click(),
                                );
                                let cp = ui.painter_at(crect);
                                let fill = if selected {
                                    Color32::from_rgb(56, 78, 66)
                                } else if cresp.hovered() {
                                    Color32::from_rgb(48, 52, 60)
                                } else {
                                    Color32::from_rgb(38, 40, 46)
                                };
                                let bcol = if selected {
                                    theme::ACCENT_GREEN
                                } else {
                                    Color32::from_rgb(62, 66, 74)
                                };
                                cp.rect_filled(crect, CornerRadius::same(4), fill);
                                cp.rect_stroke(
                                    crect,
                                    CornerRadius::same(4),
                                    Stroke::new(1.0_f32, bcol),
                                    StrokeKind::Inside,
                                );
                                crate::icons::draw_badge_audio_note(
                                    &cp,
                                    Pos2::new(crect.left() + 11.0_f32, crect.center().y),
                                    8.5_f32,
                                    if selected {
                                        Color32::WHITE
                                    } else {
                                        theme::ACCENT_GREEN
                                    },
                                );
                                cp.text(
                                    Pos2::new(crect.left() + 22.0_f32, crect.center().y),
                                    Align2::LEFT_CENTER,
                                    *fx,
                                    FontId::proportional(9.5_f32),
                                    if selected || cresp.hovered() {
                                        Color32::WHITE
                                    } else {
                                        theme::TEXT_PRIMARY
                                    },
                                );
                                if cresp
                                    .on_hover_text(format!("Select {fx} audio processor"))
                                    .clicked()
                                {
                                    state.selected_fx = Some(idx);
                                }
                            }
                        });
                    });
            });
    }

    if state.show_adr {
        egui::Frame::NONE
            .fill(theme::BG_PANEL)
            .stroke(Stroke::new(1.0_f32, theme::BORDER))
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("ADR")
                            .strong()
                            .size(11.0_f32)
                            .color(theme::TEXT_SECONDARY),
                    );
                    for (idx, tab) in ["List", "Record", "Setup"].iter().enumerate() {
                        if ui.selectable_label(state.adr_tab == idx, *tab).clicked() {
                            state.adr_tab = idx;
                        }
                    }
                    if ui.small_button("New Cue").clicked() {
                        let id = format!("CUE-{:03}", state.adr_cues.len() + 1);
                        state
                            .adr_cues
                            .push((id, "Character".to_owned(), String::new()));
                    }
                });
                if state.adr_cues.is_empty() {
                    ui.label(
                        egui::RichText::new("No ADR cues yet — click New Cue to add one.")
                            .size(10.0_f32)
                            .color(theme::TEXT_MUTED),
                    );
                } else {
                    for (cid, ch, _) in &state.adr_cues {
                        ui.label(
                            egui::RichText::new(format!("{cid}  ·  {ch}"))
                                .monospace()
                                .size(10.0_f32)
                                .color(theme::TEXT_PRIMARY),
                        );
                    }
                }
            });
    }

    ui.horizontal(|ui| {
        let tl_names = engine.timeline_names();
        let active_idx = engine.active_timeline_index();
        let active_name = tl_names
            .get(active_idx)
            .map_or("Timeline 1", String::as_str)
            .to_owned();
        let mut switch_to: Option<usize> = None;
        egui::ComboBox::from_id_salt("fairlight_tl_switcher")
            .width(104.0_f32)
            .selected_text(&active_name)
            .show_ui(ui, |ui| {
                for (idx, tname) in tl_names.iter().enumerate() {
                    if ui.selectable_label(idx == active_idx, tname).clicked() {
                        switch_to = Some(idx);
                    }
                }
            });
        if let Some(idx) = switch_to {
            engine.switch_timeline(idx);
        }
        ui.separator();
        if ui
            .small_button("<<")
            .on_hover_text("Shuttle reverse (J)")
            .clicked()
        {
            engine.apply_action(Action::ShuttleReverse);
        }
        if ui
            .small_button(if snap.playing { "||" } else { ">" })
            .on_hover_text("Play / Pause (Space)")
            .clicked()
        {
            engine.apply_action(Action::TogglePlayPause);
        }
        if ui.small_button("[]").on_hover_text("Stop (K)").clicked() {
            engine.apply_action(Action::ShuttleStop);
        }
        if ui
            .small_button(">>")
            .on_hover_text("Shuttle forward (L)")
            .clicked()
        {
            engine.apply_action(Action::ShuttleForward);
        }
        let looping = engine.is_looping();
        if ui
            .selectable_label(looping, "Loop")
            .on_hover_text("Toggle loop playback")
            .clicked()
        {
            engine.set_loop(!looping);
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
        tp.rect_stroke(
            t_rect,
            CornerRadius::ZERO,
            Stroke::new(1.0_f32, theme::BORDER),
            StrokeKind::Inside,
        );

        let audio_tracks: Vec<_> = snap
            .project
            .timeline
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .collect();
        let total_frames = snap.project.timeline.total_duration_frames().max(24) as f32;
        let hdr_w = 110.0_f32;
        let lane_left = t_rect.left() + hdr_w;
        let lane_w = (t_rect.width() - hdr_w).max(60.0_f32);
        if !audio_tracks.is_empty() {
            let row_h =
                ((body_h - 16.0_f32) / audio_tracks.len().max(1) as f32).clamp(36.0_f32, 64.0_f32);
            for (i, tr) in audio_tracks.iter().enumerate() {
                let ry = t_rect.top() + 8.0_f32 + i as f32 * row_h;
                tp.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(t_rect.left(), ry),
                        Vec2::new(3.0_f32, row_h - 2.0_f32),
                    ),
                    CornerRadius::ZERO,
                    theme::ACCENT_GREEN,
                );
                tp.text(
                    Pos2::new(t_rect.left() + 10.0_f32, ry + row_h * 0.5_f32),
                    Align2::LEFT_CENTER,
                    &tr.name,
                    FontId::proportional(10.5_f32),
                    theme::TEXT_SECONDARY,
                );
                tp.line_segment(
                    [
                        Pos2::new(t_rect.left(), ry + row_h),
                        Pos2::new(t_rect.right(), ry + row_h),
                    ],
                    Stroke::new(1.0_f32, theme::BORDER),
                );
                for clip in &tr.clips {
                    let x0 = lane_left + (clip.start_frame as f32 / total_frames) * lane_w;
                    let cw = ((clip.duration_frames as f32 / total_frames) * lane_w).max(12.0_f32);
                    let crect = Rect::from_min_size(
                        Pos2::new(x0, ry + 3.0_f32),
                        Vec2::new(cw, row_h - 6.0_f32),
                    );
                    let fill = if tr.muted {
                        Color32::from_rgb(38, 60, 50)
                    } else {
                        Color32::from_rgb(46, 125, 91)
                    };
                    tp.rect_filled(crect, CornerRadius::same(2), fill);
                    let bars_target = ((crect.width() / 2.0_f32) as usize).clamp(8, 256);
                    let per_clip = clip
                        .asset_id
                        .map(|aid| {
                            engine.clip_waveform(
                                aid,
                                clip.source_in_frame,
                                clip.duration_frames,
                                bars_target,
                            )
                        })
                        .unwrap_or_default();
                    let wf = if !per_clip.is_empty() {
                        per_clip.as_slice()
                    } else {
                        snap.waveform_samples.as_slice()
                    };
                    if !wf.is_empty() {
                        let top = crect.top() + 13.0_f32;
                        let bot = crect.bottom() - 2.0_f32;
                        let mid = (top + bot) * 0.5_f32;
                        let half_max = ((bot - top) * 0.48_f32).max(2.0_f32);
                        let bars = ((crect.width() / 2.0_f32) as usize).clamp(1, wf.len());
                        let step = crect.width() / bars as f32;
                        for bi in 0..bars {
                            let sidx = bi * wf.len() / bars.max(1);
                            let h = (wf[sidx].clamp(0.0_f32, 1.0_f32) * half_max).max(0.75_f32);
                            let bx = crect.left() + bi as f32 * step + step * 0.5_f32;
                            tp.line_segment(
                                [Pos2::new(bx, mid - h), Pos2::new(bx, mid + h)],
                                Stroke::new(1.5_f32, Color32::from_rgb(168, 232, 198)),
                            );
                        }
                    }
                    tp.text(
                        Pos2::new(crect.left() + 4.0_f32, crect.top() + 1.5_f32),
                        Align2::LEFT_TOP,
                        &clip.name,
                        FontId::proportional(9.0_f32),
                        Color32::WHITE,
                    );
                }
            }
            let ph_x =
                lane_left + (snap.project.timeline.playhead_frame as f32 / total_frames) * lane_w;
            tp.line_segment(
                [
                    Pos2::new(ph_x, t_rect.top()),
                    Pos2::new(ph_x, t_rect.bottom()),
                ],
                Stroke::new(1.5_f32, theme::ACCENT_RED),
            );
        }

        if state.show_mixer {
            draw_v_splitter(ui, body_h, |dx| {
                state.mixer_width =
                    (state.mixer_width - dx).clamp(110.0_f32, (avail.x * 0.40_f32).max(160.0_f32));
            });
            ui.allocate_ui_with_layout(
                Vec2::new(mix_w, body_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::Frame::NONE
                        .fill(theme::BG_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(mix_w - 12.0_f32, body_h - 12.0_f32));
                            ui.label(
                                egui::RichText::new("Mixer")
                                    .strong()
                                    .size(11.0_f32)
                                    .color(theme::TEXT_SECONDARY),
                            );
                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(egui::RichText::new("Bus 1").strong().size(10.0_f32));
                                    let _ = ui
                                        .add(
                                            egui::Slider::new(
                                                &mut state.master_db,
                                                -60.0_f32..=10.0_f32,
                                            )
                                            .vertical()
                                            .show_value(false),
                                        )
                                        .on_hover_text("Master Bus 1 gain fader (dB)");
                                    ui.label(
                                        egui::RichText::new(format!("{:.1} dB", state.master_db))
                                            .monospace()
                                            .size(9.5_f32)
                                            .color(theme::TEXT_MUTED),
                                    );
                                });
                                for tr in snap
                                    .project
                                    .timeline
                                    .tracks
                                    .iter()
                                    .filter(|t| t.kind == TrackKind::Audio)
                                {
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
                },
            );
        }
    });
}

fn draw_v_splitter(ui: &mut egui::Ui, height: f32, mut on_drag: impl FnMut(f32)) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(5.0_f32, height), Sense::drag());
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, theme::BORDER_STRONG);
    }
    if resp.dragged() {
        on_drag(resp.drag_delta().x);
    }
}

fn draw_h_splitter(ui: &mut egui::Ui, width: f32, mut on_drag: impl FnMut(f32)) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 5.0_f32), Sense::drag());
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, theme::BORDER_STRONG);
    }
    if resp.dragged() {
        on_drag(resp.drag_delta().y);
    }
}
