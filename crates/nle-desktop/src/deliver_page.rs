use crate::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Sense, Stroke, StrokeKind, Vec2,
};
use nle_core::{BitDepth, CodecFamily, ContainerFormat, EditorEngine, EditorSnapshot, probe_ffmpeg_version};

#[derive(Debug)]
pub struct DeliverPageState {
    pub file_name: String,
    pub location: String,
    pub settings_tab: usize, // 0=Video, 1=Audio, 2=File
    pub container: ContainerFormat,
    pub codec: CodecFamily,
    pub bit_depth: BitDepth,
    pub resolution: &'static str,
    pub render_queue: Vec<String>,
    pub status_msg: String,
    pub left_ratio: f32,
    pub right_ratio: f32,
    pub viewer_ratio: f32,
    pub ffmpeg_version: Option<String>,
}

impl Default for DeliverPageState {
    fn default() -> Self {
        Self::new()
    }
}

impl DeliverPageState {
    pub fn new() -> Self {
        Self {
            file_name: "Untitled".to_owned(),
            location: r"C:\Users\varun\Videos".to_owned(),
            settings_tab: 0,
            container: ContainerFormat::Mov,
            codec: CodecFamily::ProRes,
            bit_depth: BitDepth::Bit10,
            resolution: "3840 x 2160",
            render_queue: Vec::new(),
            status_msg: String::new(),
            left_ratio: 0.28_f32,
            right_ratio: 0.24_f32,
            viewer_ratio: 0.58_f32,
            ffmpeg_version: probe_ffmpeg_version(),
        }
    }
}

pub fn draw_deliver_toolbar(ui: &mut egui::Ui, snap: &EditorSnapshot) {
    ui.horizontal_centered(|ui| {
        let _ = ui
            .selectable_label(true, "Render Settings")
            .on_hover_text("Configure container, codec, bit depth, and output path");
        let _ = ui
            .selectable_label(false, "Tape")
            .on_hover_text("Tape output");
        let _ = ui
            .selectable_label(false, "Clips")
            .on_hover_text("Individual clip export list");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let _ = ui
                .selectable_label(true, "Render Queue")
                .on_hover_text("Queued export jobs");
            ui.separator();
            ui.label(egui::RichText::new(&snap.project.name).size(11.0_f32).color(theme::TEXT_SECONDARY));
        });
    });
}

pub fn draw_deliver_page(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    state: &mut DeliverPageState,
) {
    let avail = ui.available_size();
    let left_w = (avail.x * state.left_ratio).clamp(210.0_f32, (avail.x * 0.42_f32).max(240.0_f32));
    let right_w = (avail.x * state.right_ratio).clamp(170.0_f32, (avail.x * 0.36_f32).max(190.0_f32));
    let mid_w = (avail.x - left_w - right_w - 12.0_f32).max(220.0_f32);

    ui.horizontal(|ui| {
        // ── LEFT: Render Settings - Custom Export ────────────────────────────
        ui.allocate_ui_with_layout(Vec2::new(left_w, avail.y), egui::Layout::top_down(egui::Align::Min), |ui| {
            egui::Frame::NONE
                .fill(theme::BG_PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_size(Vec2::new(left_w - 16.0_f32, avail.y - 16.0_f32));
                    ui.label(egui::RichText::new("Render Settings - Custom Export").strong().size(11.5_f32));
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("File Name");
                        ui.add(egui::TextEdit::singleline(&mut state.file_name).desired_width((left_w - 92.0_f32).max(90.0_f32)));
                    });
                    ui.horizontal(|ui| {
                        ui.label("Location");
                        ui.add(egui::TextEdit::singleline(&mut state.location).desired_width((left_w - 92.0_f32).max(90.0_f32)));
                    });
                    ui.separator();
                    ui.horizontal(|ui| {
                        for (i, t) in ["Video", "Audio", "File"].iter().enumerate() {
                            if ui.selectable_label(state.settings_tab == i, *t).on_hover_text(format!("{t} export options")).clicked() {
                                state.settings_tab = i;
                            }
                        }
                    });
                    ui.separator();
                    match state.settings_tab {
                        0 => {
                            egui::ComboBox::from_label("Format")
                                .selected_text(format!("{:?}", state.container))
                                .show_ui(ui, |ui| {
                                    for c in [ContainerFormat::Mov, ContainerFormat::Mp4, ContainerFormat::Mkv, ContainerFormat::Mxf] {
                                        ui.selectable_value(&mut state.container, c, format!("{c:?}"));
                                    }
                                });
                            egui::ComboBox::from_label("Codec")
                                .selected_text(format!("{:?}", state.codec))
                                .show_ui(ui, |ui| {
                                    for c in [CodecFamily::ProRes, CodecFamily::DnxHr, CodecFamily::Hevc, CodecFamily::H264, CodecFamily::Av1, CodecFamily::Raw] {
                                        ui.selectable_value(&mut state.codec, c, format!("{c:?}"));
                                    }
                                });
                            egui::ComboBox::from_label("Bit Depth")
                                .selected_text(format!("{}-bit", state.bit_depth.bits()))
                                .show_ui(ui, |ui| {
                                    for bd in [BitDepth::Bit8, BitDepth::Bit10, BitDepth::Bit12, BitDepth::Float16, BitDepth::Float32] {
                                        ui.selectable_value(&mut state.bit_depth, bd, format!("{}-bit", bd.bits()));
                                    }
                                });
                            egui::ComboBox::from_label("Resolution")
                                .selected_text(state.resolution)
                                .show_ui(ui, |ui| {
                                    for res in ["1920 x 1080", "2560 x 1440", "3840 x 2160", "7680 x 4320"] {
                                        ui.selectable_value(&mut state.resolution, res, res);
                                    }
                                });
                            ui.label(egui::RichText::new(format!("Frame rate: {} fps", snap.project.timeline.fps)).monospace().size(10.5_f32).color(theme::TEXT_MUTED));
                        }
                        1 => {
                            ui.label("Codec: Linear PCM");
                            ui.label("Sample Rate: 48 kHz");
                            ui.label("Bit Depth: 24-bit");
                        }
                        _ => {
                            ui.label("Filename Uses: Custom name");
                            ui.label("Lossless Smart Copy: Enabled when matched");
                        }
                    }

                    ui.add_space(10.0_f32);
                    let add_btn = egui::Button::new(egui::RichText::new("Add to Render Queue").strong().color(Color32::WHITE))
                        .fill(theme::ACCENT_RED)
                        .stroke(Stroke::NONE);
                    if ui.add(add_btn).on_hover_text("Queue this export configuration").clicked() {
                        let idx = state.render_queue.len() + 1;
                        state.render_queue.push(format!(
                            "Job {idx} — {} ({:?} · {:?} · {}-bit · {})",
                            state.file_name,
                            state.container,
                            state.codec,
                            state.bit_depth.bits(),
                            state.resolution
                        ));
                        if let Ok(json) = engine.export_project_json() {
                            let _ = std::fs::write("render_job.json", json);
                        }
                    }
                    ui.add_space(6.0_f32);
                    let ff_label = state
                        .ffmpeg_version
                        .as_deref()
                        .unwrap_or("ffmpeg not detected on PATH");
                    ui.label(egui::RichText::new(ff_label).monospace().size(9.5_f32).color(theme::TEXT_MUTED));
                });
        });

        draw_v_splitter(ui, avail.y, |dx| {
            state.left_ratio = (state.left_ratio + dx / avail.x.max(1.0_f32)).clamp(0.18_f32, 0.42_f32);
        });

        // ── CENTER: Preview Viewer + Timeline Range ──────────────────────────
        ui.allocate_ui_with_layout(Vec2::new(mid_w, avail.y), egui::Layout::top_down(egui::Align::Min), |ui| {
            let v_h = (avail.y * state.viewer_ratio).clamp(140.0_f32, (avail.y - 120.0_f32).max(160.0_f32));
            let tl_h = (avail.y - v_h - 32.0_f32).max(80.0_f32);
            ui.label(
                egui::RichText::new(format!(
                    "IN  {}   OUT  {}   DURATION  {}",
                    snap.timecode,
                    snap.total_timecode,
                    snap.total_timecode
                ))
                .monospace()
                .size(10.0_f32)
                .color(theme::TEXT_SECONDARY),
            );
            let (v_rect, _) = ui.allocate_exact_size(Vec2::new(mid_w, v_h), Sense::hover());
            let vp = ui.painter_at(v_rect);
            vp.rect_filled(v_rect, CornerRadius::ZERO, theme::BG_VIEWER);
            vp.rect_stroke(v_rect, CornerRadius::ZERO, Stroke::new(1.0_f32, theme::BORDER), StrokeKind::Inside);
            vp.text(v_rect.center(), Align2::CENTER_CENTER, &snap.total_timecode, FontId::monospace(18.0_f32), Color32::WHITE);

            draw_h_splitter(ui, mid_w, |dy| {
                state.viewer_ratio = (state.viewer_ratio + dy / avail.y.max(1.0_f32)).clamp(0.32_f32, 0.78_f32);
            });

            let (t_rect, _) = ui.allocate_exact_size(Vec2::new(mid_w, tl_h), Sense::hover());
            let tp = ui.painter_at(t_rect);
            tp.rect_filled(t_rect, CornerRadius::ZERO, theme::BG_LANE);
            tp.rect_stroke(t_rect, CornerRadius::ZERO, Stroke::new(1.0_f32, theme::BORDER), StrokeKind::Inside);
            tp.text(Pos2::new(t_rect.left() + 12.0_f32, t_rect.top() + 14.0_f32), Align2::LEFT_TOP, &snap.timecode, FontId::monospace(13.5_f32), Color32::WHITE);
        });

        draw_v_splitter(ui, avail.y, |dx| {
            state.right_ratio = (state.right_ratio - dx / avail.x.max(1.0_f32)).clamp(0.14_f32, 0.36_f32);
        });

        // ── RIGHT: Render Queue ──────────────────────────────────────────────
        ui.allocate_ui_with_layout(Vec2::new(right_w, avail.y), egui::Layout::top_down(egui::Align::Min), |ui| {
            egui::Frame::NONE
                .fill(theme::BG_PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_size(Vec2::new(right_w - 16.0_f32, avail.y - 16.0_f32));
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Render Queue").strong().size(11.5_f32));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Clear").on_hover_text("Clear all queued jobs").clicked() {
                                state.render_queue.clear();
                            }
                        });
                    });
                    ui.separator();
                    let mut remove_idx: Option<usize> = None;
                    if state.render_queue.is_empty() {
                        ui.add_space(36.0_f32);
                        ui.vertical_centered(|ui| {
                            ui.label(egui::RichText::new("No jobs in queue").color(theme::TEXT_MUTED));
                        });
                    } else {
                        for (i, job) in state.render_queue.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(job).size(10.0_f32));
                                if ui.small_button("×").on_hover_text("Remove job").clicked() {
                                    remove_idx = Some(i);
                                }
                            });
                        }
                    }
                    if let Some(ri) = remove_idx {
                        state.render_queue.remove(ri);
                    }
                    ui.add_space(12.0_f32);
                    if ui.button("Render All").on_hover_text("Execute queued render jobs via ffmpeg backend").clicked() {
                        state.status_msg = if state.ffmpeg_version.is_some() {
                            "Render backend ready".to_owned()
                        } else {
                            "Install ffmpeg on PATH to encode output".to_owned()
                        };
                    }
                    if !state.status_msg.is_empty() {
                        ui.add_space(4.0_f32);
                        ui.label(egui::RichText::new(&state.status_msg).size(10.0_f32).color(theme::ACCENT_AMBER));
                    }
                });
        });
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
