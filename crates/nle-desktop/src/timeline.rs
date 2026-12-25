use crate::theme::{
    ACCENT_AMBER, ACCENT_BLUE, ACCENT_GREEN, ACCENT_RED, BG_HEADER, BG_LANE, BG_PANEL_RAISED,
    BORDER, BORDER_STRONG, TEXT_MUTED, TEXT_PRIMARY, parse_hex_color,
};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Shape, Stroke,
    StrokeKind, Ui, Vec2,
};
use nle_core::{Action, EditorEngine, EditorSnapshot, Timecode, Tool, TrackKind};

const HEADER_W: f32 = 84.0;
const RULER_H: f32 = 24.0;
const TRACK_H: f32 = 52.0;
const EDGE_HIT_PX: f32 = 7.0;

pub fn draw_timeline(ui: &mut Ui, engine: &mut EditorEngine, snap: &EditorSnapshot) {
    let tl = &snap.project.timeline;
    let total_frames = tl.total_duration_frames().max(24) as f32;
    let tc = Timecode { fps: tl.fps };

    // Compact studio timeline toolbar
    ui.horizontal(|ui| {
        let sel_active = snap.active_tool == Tool::Select;
        if ui.selectable_label(sel_active, "Select [A]").clicked() {
            engine.apply_action(Action::SelectTool { tool: Tool::Select });
        }
        let blade_active = snap.active_tool == Tool::Blade;
        if ui.selectable_label(blade_active, "Blade [B]").clicked() {
            engine.apply_action(Action::SelectTool { tool: Tool::Blade });
        }
        ui.separator();
        if ui.button("Split").clicked() {
            engine.apply_action(Action::SplitAtPlayhead);
        }
        if ui.button("Marker").clicked() {
            engine.apply_action(Action::AddMarker);
        }
        if ui.button("Mark In").clicked() {
            engine.apply_action(Action::MarkIn);
        }
        if ui.button("Mark Out").clicked() {
            engine.apply_action(Action::MarkOut);
        }
        if ui.button("Clear I/O").clicked() {
            engine.apply_action(Action::ClearMarks);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(format!(
                    "{} · {} fps · {}",
                    if snap.zoom_to_fit { "FIT" } else { "200%" },
                    tl.fps,
                    tc.format_frames(tl.total_duration_frames())
                ))
                .monospace()
                .size(10.5)
                .color(TEXT_MUTED),
            );
            ui.separator();
            ui.label(
                egui::RichText::new(format!(
                    "I: {}  O: {}",
                    tl.mark_in.map_or_else(|| "--".to_owned(), |f| tc.format_frames(f)),
                    tl.mark_out.map_or_else(|| "--".to_owned(), |f| tc.format_frames(f)),
                ))
                .monospace()
                .size(10.5)
                .color(TEXT_MUTED),
            );
        });
    });

    ui.add_space(2.0_f32);

    let available_w = ui.available_width().max(320.0_f32);
    let lane_w = (available_w - HEADER_W).max(200.0_f32);
    let track_count = tl.tracks.len() as f32;
    let total_h = RULER_H + track_count * TRACK_H;

    let (full_rect, _) = ui.allocate_exact_size(Vec2::new(available_w, total_h), Sense::hover());
    let painter = ui.painter_at(full_rect);
    let lane_left = full_rect.left() + HEADER_W;

    // Corner block above track headers
    let corner_rect = Rect::from_min_size(full_rect.left_top(), Vec2::new(HEADER_W, RULER_H));
    painter.rect_filled(corner_rect, CornerRadius::ZERO, BG_HEADER);
    painter.line_segment([corner_rect.left_bottom(), corner_rect.right_bottom()], Stroke::new(1.0_f32, BORDER));
    painter.line_segment([corner_rect.right_top(), corner_rect.right_bottom()], Stroke::new(1.0_f32, BORDER));
    painter.text(
        corner_rect.center(),
        Align2::CENTER_CENTER,
        tc.format_frames(tl.playhead_frame),
        FontId::monospace(9.5_f32),
        ACCENT_RED,
    );

    // Ruler background & scrub interaction
    let ruler_rect = Rect::from_min_size(Pos2::new(lane_left, full_rect.top()), Vec2::new(lane_w, RULER_H));
    painter.rect_filled(ruler_rect, CornerRadius::ZERO, BG_HEADER);
    painter.line_segment(
        [ruler_rect.left_bottom(), ruler_rect.right_bottom()],
        Stroke::new(1.0_f32, BORDER_STRONG),
    );
    let ruler_resp = ui.interact(ruler_rect, ui.id().with("tl_ruler"), Sense::click_and_drag());
    if (ruler_resp.clicked() || ruler_resp.dragged())
        && let Some(pos) = ruler_resp.interact_pointer_pos()
    {
        let ratio = ((pos.x - lane_left) / lane_w).clamp(0.0_f32, 1.0_f32);
        engine.set_playhead((ratio * total_frames).round() as i64);
    }

    // Major & minor timecode ticks
    let fps = i64::from(tl.fps.max(1));
    let step_secs = (total_frames / fps as f32 / 8.0_f32).ceil().max(1.0_f32) as i64;
    let major_step = step_secs * fps;
    let minor_step = (major_step / 4).max(1);
    let mut f = 0_i64;
    while f <= total_frames as i64 {
        let x = lane_left + (f as f32 / total_frames) * lane_w;
        if f % major_step == 0 {
            painter.line_segment(
                [Pos2::new(x, ruler_rect.bottom() - 10.0_f32), Pos2::new(x, ruler_rect.bottom())],
                Stroke::new(1.0_f32, TEXT_MUTED),
            );
            painter.text(
                Pos2::new(x + 3.0_f32, ruler_rect.top() + 3.0_f32),
                Align2::LEFT_TOP,
                tc.format_frames(f),
                FontId::monospace(9.0_f32),
                TEXT_MUTED,
            );
        } else {
            painter.line_segment(
                [Pos2::new(x, ruler_rect.bottom() - 4.0_f32), Pos2::new(x, ruler_rect.bottom())],
                Stroke::new(1.0_f32, BORDER_STRONG),
            );
        }
        f += minor_step;
    }

    // Diamond markers on ruler
    for marker in &tl.markers {
        let mx = lane_left + (marker.frame as f32 / total_frames) * lane_w;
        let my = ruler_rect.bottom() - 7.0_f32;
        let col = parse_hex_color(&marker.color_hex, ACCENT_AMBER);
        painter.add(Shape::convex_polygon(
            vec![
                Pos2::new(mx, my - 4.5_f32),
                Pos2::new(mx + 4.5_f32, my),
                Pos2::new(mx, my + 4.5_f32),
                Pos2::new(mx - 4.5_f32, my),
            ],
            col,
            Stroke::NONE,
        ));
    }

    // Deferred mutations
    let mut clicked_clip: Option<u64> = None;
    let mut blade_frame: Option<i64> = None;
    let mut toggle_mute: Option<u64> = None;
    let mut toggle_lock: Option<u64> = None;
    let mut trim_op: Option<(u64, &'static str, i64)> = None;
    let mut move_op: Option<(u64, i64)> = None;

    for (ti, track) in tl.tracks.iter().enumerate() {
        let y = full_rect.top() + RULER_H + (ti as f32) * TRACK_H;
        let hdr_rect = Rect::from_min_size(Pos2::new(full_rect.left(), y), Vec2::new(HEADER_W, TRACK_H));
        let lane_rect = Rect::from_min_size(Pos2::new(lane_left, y), Vec2::new(lane_w, TRACK_H));

        painter.rect_filled(hdr_rect, CornerRadius::ZERO, BG_PANEL_RAISED);
        painter.rect_filled(lane_rect, CornerRadius::ZERO, BG_LANE);
        painter.line_segment([hdr_rect.left_bottom(), lane_rect.right_bottom()], Stroke::new(1.0_f32, BORDER));
        painter.line_segment([hdr_rect.right_top(), hdr_rect.right_bottom()], Stroke::new(1.0_f32, BORDER_STRONG));

        // Left kind stripe (blue for Video, green for Audio)
        let stripe_col = if track.kind == TrackKind::Video { ACCENT_BLUE } else { ACCENT_GREEN };
        painter.rect_filled(
            Rect::from_min_size(hdr_rect.left_top(), Vec2::new(3.0_f32, TRACK_H - 1.0_f32)),
            CornerRadius::ZERO,
            stripe_col,
        );

        painter.text(
            Pos2::new(hdr_rect.left() + 10.0_f32, hdr_rect.top() + 9.0_f32),
            Align2::LEFT_TOP,
            &track.name,
            FontId::proportional(11.5_f32),
            if track.muted { TEXT_MUTED } else { TEXT_PRIMARY },
        );

        // Mute / Lock toggle pills
        let m_rect = Rect::from_min_size(Pos2::new(hdr_rect.left() + 10.0_f32, hdr_rect.bottom() - 21.0_f32), Vec2::new(22.0_f32, 15.0_f32));
        let l_rect = Rect::from_min_size(Pos2::new(hdr_rect.left() + 36.0_f32, hdr_rect.bottom() - 21.0_f32), Vec2::new(22.0_f32, 15.0_f32));
        painter.rect_filled(m_rect, CornerRadius::same(2), if track.muted { ACCENT_RED } else { Color32::from_rgb(44, 44, 50) });
        painter.text(m_rect.center(), Align2::CENTER_CENTER, "M", FontId::proportional(9.5_f32), Color32::WHITE);
        painter.rect_filled(l_rect, CornerRadius::same(2), if track.locked { ACCENT_AMBER } else { Color32::from_rgb(44, 44, 50) });
        painter.text(l_rect.center(), Align2::CENTER_CENTER, "L", FontId::proportional(9.5_f32), Color32::WHITE);

        if ui.interact(m_rect, ui.id().with(("m", track.id)), Sense::click()).clicked() {
            toggle_mute = Some(track.id);
        }
        if ui.interact(l_rect, ui.id().with(("l", track.id)), Sense::click()).clicked() {
            toggle_lock = Some(track.id);
        }

        // In/Out range overlay
        if let (Some(mi), Some(mo)) = (tl.mark_in, tl.mark_out)
            && mo > mi
        {
            let x0 = lane_left + (mi as f32 / total_frames) * lane_w;
            let x1 = lane_left + (mo as f32 / total_frames) * lane_w;
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(x0, y), Pos2::new(x1, y + TRACK_H)),
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(76, 166, 224, 24),
            );
        }

        // Clips
        for clip in &track.clips {
            let cx0 = lane_left + (clip.start_frame as f32 / total_frames) * lane_w;
            let cw = ((clip.duration_frames as f32 / total_frames) * lane_w).max(10.0_f32);
            let clip_rect = Rect::from_min_size(Pos2::new(cx0, y + 3.0_f32), Vec2::new(cw, TRACK_H - 6.0_f32));
            let base_col = parse_hex_color(&clip.color_hex, Color32::from_rgb(44, 95, 138));
            let fill = if track.muted { base_col.gamma_multiply(0.4_f32) } else { base_col };
            painter.rect_filled(clip_rect, CornerRadius::same(2), fill);

            // Top title bar band inside clip
            let hdr_band = Rect::from_min_size(clip_rect.left_top(), Vec2::new(cw, 15.0_f32));
            painter.rect_filled(
                hdr_band,
                CornerRadius::same(2),
                Color32::from_rgba_unmultiplied(0, 0, 0, 62),
            );

            // Filmstrip ticks for video OR symmetric stereo waveform for audio
            if track.kind == TrackKind::Audio && !snap.waveform_samples.is_empty() {
                let bars = snap.waveform_samples.len().min((cw / 3.0_f32) as usize).max(1);
                let step = cw / bars as f32;
                let mid_y = (hdr_band.bottom() + clip_rect.bottom()) * 0.5_f32;
                let max_half = ((clip_rect.bottom() - hdr_band.bottom()) * 0.44_f32).max(2.0_f32);
                for i in 0..bars {
                    let s = snap.waveform_samples[i % snap.waveform_samples.len()];
                    let half = (s * max_half).max(1.0_f32);
                    let bx = clip_rect.left() + i as f32 * step + step * 0.5_f32;
                    painter.line_segment(
                        [Pos2::new(bx, mid_y - half), Pos2::new(bx, mid_y + half)],
                        Stroke::new(1.5_f32, Color32::from_rgb(154, 230, 192)),
                    );
                }
            } else if track.kind == TrackKind::Video && cw > 48.0_f32 {
                let seg_w = 34.0_f32;
                let mut tx = clip_rect.left() + seg_w;
                while tx < clip_rect.right() - 8.0_f32 {
                    painter.line_segment(
                        [Pos2::new(tx, hdr_band.bottom()), Pos2::new(tx, clip_rect.bottom())],
                        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 18)),
                    );
                    tx += seg_w;
                }
            }

            let selected = snap.selected_clip_id == Some(clip.id);
            let border = if selected {
                Stroke::new(1.8_f32, ACCENT_RED)
            } else {
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 36))
            };
            painter.rect_stroke(clip_rect, CornerRadius::same(2), border, StrokeKind::Inside);

            if cw > 30.0_f32 {
                painter.text(
                    Pos2::new(clip_rect.left() + 5.0_f32, clip_rect.top() + 2.0_f32),
                    Align2::LEFT_TOP,
                    &clip.name,
                    FontId::proportional(10.0_f32),
                    Color32::WHITE,
                );
            }

            // Direct left/right edge trim handles
            let left_edge = Rect::from_min_size(clip_rect.left_top(), Vec2::new(EDGE_HIT_PX.min(cw * 0.25_f32), clip_rect.height()));
            let right_edge = Rect::from_min_size(
                Pos2::new(clip_rect.right() - EDGE_HIT_PX.min(cw * 0.25_f32), clip_rect.top()),
                Vec2::new(EDGE_HIT_PX.min(cw * 0.25_f32), clip_rect.height()),
            );

            let lr = ui.interact(left_edge, ui.id().with(("trim_l", clip.id)), Sense::drag());
            let rr = ui.interact(right_edge, ui.id().with(("trim_r", clip.id)), Sense::drag());
            if lr.hovered() || rr.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            }
            if lr.dragged() {
                let df = (lr.drag_delta().x / lane_w * total_frames).round() as i64;
                if df != 0 {
                    trim_op = Some((clip.id, "left", df));
                }
            } else if rr.dragged() {
                let df = (rr.drag_delta().x / lane_w * total_frames).round() as i64;
                if df != 0 {
                    trim_op = Some((clip.id, "right", df));
                }
            }

            let resp = ui.interact(clip_rect, ui.id().with(("clip", clip.id)), Sense::click_and_drag());
            if resp.clicked() {
                if snap.active_tool == Tool::Blade {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        let ratio = ((pos.x - lane_left) / lane_w).clamp(0.0_f32, 1.0_f32);
                        blade_frame = Some((ratio * total_frames).round() as i64);
                    }
                } else {
                    clicked_clip = Some(clip.id);
                }
            } else if resp.dragged() && snap.active_tool == Tool::Select {
                let df = (resp.drag_delta().x / lane_w * total_frames).round() as i64;
                if df != 0 {
                    move_op = Some((clip.id, (clip.start_frame + df).max(0)));
                }
            }
        }
    }

    // Precision playhead (home-plate cap + hairline stem)
    let ph_x = lane_left + (tl.playhead_frame as f32 / total_frames) * lane_w;
    painter.line_segment(
        [Pos2::new(ph_x, full_rect.top() + 10.0_f32), Pos2::new(ph_x, full_rect.bottom())],
        Stroke::new(1.5_f32, ACCENT_RED),
    );
    painter.add(Shape::convex_polygon(
        vec![
            Pos2::new(ph_x - 6.0_f32, full_rect.top() + 1.0_f32),
            Pos2::new(ph_x + 6.0_f32, full_rect.top() + 1.0_f32),
            Pos2::new(ph_x + 6.0_f32, full_rect.top() + 8.0_f32),
            Pos2::new(ph_x, full_rect.top() + 14.0_f32),
            Pos2::new(ph_x - 6.0_f32, full_rect.top() + 8.0_f32),
        ],
        ACCENT_RED,
        Stroke::NONE,
    ));

    if let Some(tid) = toggle_mute {
        engine.toggle_track_mute(tid);
    }
    if let Some(tid) = toggle_lock {
        engine.toggle_track_lock(tid);
    }
    if let Some(cid) = clicked_clip {
        engine.select_clip(Some(cid));
    }
    if let Some((cid, edge, df)) = trim_op {
        engine.trim_clip(cid, edge, df);
    }
    if let Some((cid, new_start)) = move_op {
        engine.move_clip(cid, new_start, None);
    }
    if let Some(frame) = blade_frame {
        engine.set_playhead(frame);
        engine.apply_action(Action::SplitAtPlayhead);
    }
}
