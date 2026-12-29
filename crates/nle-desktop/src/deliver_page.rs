use crate::preview::PreviewTexture;
use crate::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Sense, Stroke, StrokeKind, Vec2,
};
use nle_core::{
    BitDepth, CodecFamily, ContainerFormat, EditorEngine, EditorSnapshot, ExportJob, ExportPreset,
    ExportSourceMode, JobState, probe_ffmpeg_version,
};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug)]
pub struct DeliverPageState {
    pub file_name: String,
    pub location: String,
    pub settings_tab: usize, // 0=Video, 1=Audio, 2=File
    pub container: ContainerFormat,
    pub codec: CodecFamily,
    pub bit_depth: BitDepth,
    pub resolution: &'static str,
    pub entire_timeline: bool,
    pub render_mode: nle_core::RenderMode,
    pub status_msg: String,
    pub left_ratio: f32,
    pub right_ratio: f32,
    pub viewer_ratio: f32,
    pub ffmpeg_version: Option<String>,
    pub preview: PreviewTexture,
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
            location: nle_core::paths::default_export_dir()
                .to_string_lossy()
                .into_owned(),
            settings_tab: 0,
            container: ContainerFormat::Mp4,
            codec: CodecFamily::H264,
            bit_depth: BitDepth::Bit8,
            resolution: "1920 x 1080",
            entire_timeline: true,
            render_mode: nle_core::RenderMode::SingleClip,
            status_msg: String::new(),
            left_ratio: 0.28_f32,
            right_ratio: 0.24_f32,
            viewer_ratio: 0.58_f32,
            ffmpeg_version: probe_ffmpeg_version(),
            preview: PreviewTexture::default(),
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
            ui.label(
                egui::RichText::new(&snap.project.name)
                    .size(11.0_f32)
                    .color(theme::TEXT_SECONDARY),
            );
        });
    });
}

/// Parses the display resolution label (e.g. `"3840 x 2160"`) into pixel dimensions.
fn parse_resolution(label: &str) -> Option<(u32, u32)> {
    let (w, h) = label.split_once('x').or_else(|| label.split_once('X'))?;
    let width = w.trim().parse::<u32>().ok()?;
    let height = h.trim().parse::<u32>().ok()?;
    (width > 0 && height > 0).then_some((width, height))
}

const fn container_extension(container: ContainerFormat) -> &'static str {
    match container {
        ContainerFormat::Mov => "mov",
        ContainerFormat::Mp4 => "mp4",
        ContainerFormat::Mxf => "mxf",
        ContainerFormat::Mkv => "mkv",
        ContainerFormat::Avi => "avi",
        ContainerFormat::Wav => "wav",
        ContainerFormat::PngSequence => "png",
        ContainerFormat::Unknown => "mov",
    }
}

pub fn draw_deliver_page(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    state: &mut DeliverPageState,
) {
    let avail = ui.available_size();
    let left_w = (avail.x * state.left_ratio).clamp(210.0_f32, (avail.x * 0.42_f32).max(240.0_f32));
    let right_w =
        (avail.x * state.right_ratio).clamp(170.0_f32, (avail.x * 0.36_f32).max(190.0_f32));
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
                    egui::ScrollArea::vertical().id_salt("deliver_settings_scroll").max_height((avail.y - 190.0_f32).max(120.0_f32)).show(ui, |ui| {
                        match state.settings_tab {
                            0 => {
                                egui::ComboBox::from_label("Format")
                                    .selected_text(format!("{:?}", state.container))
                                    .show_ui(ui, |ui| {
                                        for c in [
                                            ContainerFormat::Mov,
                                            ContainerFormat::Mp4,
                                            ContainerFormat::Mkv,
                                            ContainerFormat::Mxf,
                                            ContainerFormat::PngSequence,
                                            ContainerFormat::Wav,
                                        ] {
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
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new("Mode:").size(10.5_f32).color(theme::TEXT_SECONDARY));
                                    ui.radio_value(&mut state.render_mode, nle_core::RenderMode::SingleClip, "Single clip");
                                    ui.radio_value(&mut state.render_mode, nle_core::RenderMode::IndividualClips, "Individual clips");
                                });
                                egui::ComboBox::from_label("Render")
                                    .selected_text(if state.entire_timeline { "Entire Timeline" } else { "In/Out Range" })
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut state.entire_timeline, true, "Entire Timeline");
                                        ui.selectable_value(&mut state.entire_timeline, false, "In/Out Range");
                                    });
                                if state.container == ContainerFormat::PngSequence {
                                    ui.label(egui::RichText::new("PNG sequence: output is a folder of frame_000000.png files").size(9.5_f32).color(theme::TEXT_MUTED));
                                }
                            }
                            1 => {
                                ui.label("Codec: AAC (MP4/MOV) / Linear PCM (WAV)");
                                ui.label("Sample Rate: 48 kHz");
                                ui.label("Channels: Stereo (2 ch)");
                                ui.label("Bit Depth: 24-bit (PCM)");
                            }
                            _ => {
                                ui.label(format!("Target: {}.{}", state.file_name.trim(), container_extension(state.container)));
                                ui.label(format!("Folder: {}", state.location.trim()));
                                ui.label("Atomic write: uses temporary file renamed on success");
                                ui.label("Lossless Smart Copy: Enabled when matched");
                            }
                        }
                    });

                    ui.add_space(8.0_f32);
                    let add_btn = egui::Button::new(egui::RichText::new("Add to Render Queue").strong().color(Color32::WHITE))
                        .fill(theme::ACCENT_RED)
                        .stroke(Stroke::NONE);
                    if ui.add(add_btn).on_hover_text("Queue this export on the real render pool").clicked() {
                        let name = state.file_name.trim().to_owned();
                        let location = state.location.trim().to_owned();
                        if name.is_empty() {
                            state.status_msg = "File name must not be empty".to_owned();
                        } else if location.is_empty() {
                            state.status_msg = "Output location must not be empty".to_owned();
                        } else if let Some((width, height)) = parse_resolution(state.resolution) {
                            let total = snap.project.timeline.total_duration_frames().max(1);
                            let (start, end) = if state.entire_timeline {
                                (0, total - 1)
                            } else {
                                let mi = snap.project.timeline.mark_in.unwrap_or(0).clamp(0, total - 1);
                                let mo = snap.project.timeline.mark_out.unwrap_or(total - 1).clamp(mi, total - 1);
                                (mi, mo)
                            };
                            let base = PathBuf::from(&location);
                            let output = if state.container == ContainerFormat::PngSequence {
                                base.join(&name)
                            } else {
                                base.join(format!("{name}.{}", container_extension(state.container)))
                            };
                            let preset = ExportPreset {
                                name: format!("{name} ({:?})", state.container),
                                container: state.container,
                                codec: state.codec,
                                bit_depth: state.bit_depth,
                                width,
                                height,
                                fps: snap.project.timeline.fps.clamp(1, 240),
                                video_bitrate_kbps: 24_000,
                                sample_rate: 48_000,
                                channels: 2,
                                color: None,
                                prefer_smart_copy: true,
                            };
                            // Always export from the real project media (never synthetic test patterns).
                            let source_mode = ExportSourceMode::Media;
                            let codec_label = format!("{:?}", state.codec);
                            let ext_upper = container_extension(state.container).to_ascii_uppercase();
                            let label = format!(
                                "{name} — {ext_upper} · {codec_label} · {}-bit · {width}x{height}",
                                state.bit_depth.bits(),
                            );
                            let job = ExportJob {
                                label,
                                project: (*snap.project).clone(),
                                preset,
                                output,
                                start_frame: start,
                                end_frame: end,
                                source_mode,
                            };
                            match engine.queue_export(job) {
                                Ok(id) => state.status_msg = format!("Queued job #{id} (frames {start}..={end})"),
                                Err(err) => state.status_msg = format!("Queue rejected: {err}"),
                            }
                        } else {
                            state.status_msg = format!("Invalid resolution '{}'", state.resolution);
                        }
                    }
                    ui.add_space(6.0_f32);
                    let est_dur_secs = {
                        let fps = f64::from(snap.project.timeline.fps.max(1));
                        let (s, e) = if state.entire_timeline {
                            (0, snap.project.timeline.total_duration_frames())
                        } else {
                            let mi = snap.project.timeline.mark_in.unwrap_or(0);
                            let mo = snap
                                .project
                                .timeline
                                .mark_out
                                .unwrap_or(snap.project.timeline.total_duration_frames());
                            (mi, mo)
                        };
                        (e.saturating_sub(s).max(0) as f64) / fps
                    };
                    let est_bytes = nle_core::estimate_export_bytes(est_dur_secs, 24_000, 192);
                    ui.label(
                        egui::RichText::new(format!(
                            "Estimated File Size: {}",
                            nle_core::format_bytes_human(est_bytes)
                        ))
                        .monospace()
                        .size(10.5_f32)
                        .color(theme::TEXT_SECONDARY),
                    );
                    ui.add_space(4.0_f32);
                    let ff_label = state
                        .ffmpeg_version
                        .as_deref()
                        .unwrap_or("Using native Media Foundation for MP4/MOV H.264/HEVC; PNG sequences enabled (install ffmpeg for ProRes/DNxHR/MKV)");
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
            let (pw, ph) = engine.preview_dimensions(960, 540);
            let frame_img = engine.preview_frame(pw, ph);
            state.preview.paint_with_source(
                ui,
                v_rect,
                &frame_img,
                (
                    snap.revision,
                    snap.project.timeline.playhead_frame,
                    engine.lut_name().map_or(0_u64, |n| n.len() as u64),
                    "deliver_preview",
                ),
            );
            vp.text(
                Pos2::new(v_rect.left() + 8.0_f32, v_rect.bottom() - 8.0_f32),
                Align2::LEFT_BOTTOM,
                &snap.timecode,
                FontId::monospace(12.0_f32),
                Color32::WHITE,
            );

            draw_h_splitter(ui, mid_w, |dy| {
                state.viewer_ratio = (state.viewer_ratio + dy / avail.y.max(1.0_f32)).clamp(0.32_f32, 0.78_f32);
            });

            let (t_rect, _) = ui.allocate_exact_size(Vec2::new(mid_w, tl_h), Sense::hover());
            let tp = ui.painter_at(t_rect);
            tp.rect_filled(t_rect, CornerRadius::ZERO, theme::BG_LANE);
            tp.rect_stroke(t_rect, CornerRadius::ZERO, Stroke::new(1.0_f32, theme::BORDER), StrokeKind::Inside);
            tp.text(Pos2::new(t_rect.left() + 10.0_f32, t_rect.top() + 8.0_f32), Align2::LEFT_TOP, &snap.timecode, FontId::monospace(11.5_f32), Color32::WHITE);
            let total = snap.project.timeline.total_duration_frames().max(1) as f32;
            let t_hdr = 42.0_f32;
            let lane_l = t_rect.left() + t_hdr;
            let lane_w = (t_rect.width() - t_hdr - 8.0_f32).max(40.0_f32);
            let row_h = ((tl_h - 30.0_f32) / snap.project.timeline.tracks.len().max(1) as f32).clamp(12.0_f32, 26.0_f32);
            let mut v_n = 0_usize;
            let mut a_n = 0_usize;
            for (ti, tr) in snap.project.timeline.tracks.iter().enumerate() {
                let ry = t_rect.top() + 26.0_f32 + ti as f32 * row_h;
                let badge = if tr.kind == nle_core::TrackKind::Video {
                    v_n += 1;
                    format!("V{v_n}")
                } else {
                    a_n += 1;
                    format!("A{a_n}")
                };
                tp.text(Pos2::new(t_rect.left() + 8.0_f32, ry + row_h * 0.5_f32), Align2::LEFT_CENTER, badge, FontId::monospace(8.5_f32), theme::TEXT_SECONDARY);
                for clip in &tr.clips {
                    let x0 = lane_l + (clip.start_frame as f32 / total) * lane_w;
                    let cw = ((clip.duration_frames as f32 / total) * lane_w).max(4.0_f32);
                    let col = if tr.kind == nle_core::TrackKind::Audio {
                        Color32::from_rgb(46, 125, 91)
                    } else {
                        theme::parse_hex_color(&clip.color_hex, Color32::from_rgb(66, 86, 118))
                    };
                    tp.rect_filled(egui::Rect::from_min_size(Pos2::new(x0, ry + 1.0_f32), Vec2::new(cw, (row_h - 2.0_f32).max(4.0_f32))), CornerRadius::same(1), col);
                }
            }
            let frac = (snap.project.timeline.playhead_frame as f32 / total).clamp(0.0_f32, 1.0_f32);
            let x = lane_l + frac * lane_w;
            tp.line_segment(
                [Pos2::new(x, t_rect.top() + 22.0_f32), Pos2::new(x, t_rect.bottom() - 2.0_f32)],
                Stroke::new(1.6_f32, theme::ACCENT_RED),
            );
            let scrub_resp = ui.interact(
                egui::Rect::from_min_size(Pos2::new(lane_l, t_rect.top() + 20.0_f32), Vec2::new(lane_w, (tl_h - 20.0_f32).max(16.0_f32))),
                ui.id().with("deliver_mini_tl"),
                Sense::click_and_drag(),
            );
            if (scrub_resp.clicked() || scrub_resp.dragged())
                && let Some(pos) = scrub_resp.interact_pointer_pos()
            {
                let ratio = ((pos.x - lane_l) / lane_w).clamp(0.0_f32, 1.0_f32);
                engine.set_playhead((ratio * total).round() as i64);
            }
        });

        draw_v_splitter(ui, avail.y, |dx| {
            state.right_ratio = (state.right_ratio - dx / avail.x.max(1.0_f32)).clamp(0.14_f32, 0.36_f32);
        });

        // ── RIGHT: Render Queue (real bounded worker pool) ───────────────────
        ui.allocate_ui_with_layout(Vec2::new(right_w, avail.y), egui::Layout::top_down(egui::Align::Min), |ui| {
            egui::Frame::NONE
                .fill(theme::BG_PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_size(Vec2::new(right_w - 16.0_f32, avail.y - 16.0_f32));
                    let jobs = engine.render_queue().all_jobs();
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(format!("Render Queue ({})", jobs.len())).strong().size(11.5_f32));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Cancel Active").on_hover_text("Cancel all queued or running jobs").clicked() {
                                let mut cancelled = 0_usize;
                                for job in &jobs {
                                    if matches!(job.state, JobState::Queued | JobState::Running)
                                        && engine.render_queue().cancel(job.id)
                                    {
                                        cancelled += 1;
                                    }
                                }
                                state.status_msg = format!("Cancelled {cancelled} active job(s)");
                            }
                        });
                    });
                    ui.separator();
                    egui::ScrollArea::vertical().id_salt("render_queue_scroll").show(ui, |ui| {
                        if jobs.is_empty() {
                            ui.add_space(36.0_f32);
                            ui.vertical_centered(|ui| {
                                ui.label(egui::RichText::new("No jobs in queue").color(theme::TEXT_MUTED));
                            });
                        }
                        for job in &jobs {
                            egui::Frame::NONE
                                .fill(theme::BG_VIEWER)
                                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                                .inner_margin(egui::Margin::same(6))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(format!("#{}", job.id)).monospace().size(10.0_f32).color(theme::ACCENT_AMBER));
                                        ui.label(egui::RichText::new(&job.label).size(10.0_f32).strong());
                                    });
                                    let (state_label, state_color) = match job.state {
                                        JobState::Queued => ("Queued", theme::TEXT_MUTED),
                                        JobState::Running => ("Running", theme::ACCENT_AMBER),
                                        JobState::Done => ("Done", theme::ACCENT_GREEN),
                                        JobState::Failed => ("Failed", theme::ACCENT_RED),
                                        JobState::Cancelled => ("Cancelled", theme::ACCENT_RED),
                                    };
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(state_label).size(9.5_f32).color(state_color));
                                        ui.label(egui::RichText::new(format!("{}/{} frames", job.frames_done, job.total_frames)).monospace().size(9.5_f32).color(theme::TEXT_MUTED));
                                        if matches!(job.state, JobState::Queued | JobState::Running)
                                            && ui.small_button("Cancel").clicked()
                                        {
                                            engine.render_queue().cancel(job.id);
                                        }
                                    });
                                    ui.add(egui::ProgressBar::new(job.progress.clamp(0.0_f32, 1.0_f32)).desired_height(6.0_f32));
                                    if let Some(output) = &job.output
                                        && job.state == JobState::Done
                                    {
                                        ui.label(egui::RichText::new(output.display().to_string()).monospace().size(8.5_f32).color(theme::TEXT_MUTED));
                                    }
                                    if let Some(err) = &job.error {
                                        ui.label(egui::RichText::new(err).size(9.0_f32).color(theme::ACCENT_RED));
                                    }
                                });
                            ui.add_space(4.0_f32);
                        }
                    });
                    if jobs.iter().any(|j| matches!(j.state, JobState::Queued | JobState::Running)) {
                        ui.ctx().request_repaint_after(Duration::from_millis(100));
                    }
                    ui.add_space(8.0_f32);
                    if !state.status_msg.is_empty() {
                        ui.label(egui::RichText::new(&state.status_msg).size(10.0_f32).color(theme::ACCENT_AMBER));
                    }
                    if !snap.last_status.is_empty() {
                        ui.label(egui::RichText::new(&snap.last_status).size(9.5_f32).color(theme::TEXT_MUTED));
                    }
                });
        });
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
