use crate::icons::{self, TransportIcon};
use crate::preview::PreviewTexture;
use crate::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Stroke, StrokeKind, Vec2,
};
use nle_core::{Action, EditorEngine, EditorSnapshot, MediaAsset, TrackKind};
use std::path::Path;

#[derive(Debug)]
pub struct MediaPageState {
    pub selected_asset_id: Option<u64>,
    pub audio_tab: usize, // 0 = Meters, 1 = Waveform
    pub show_audio: bool,
    pub show_metadata: bool,
    pub selected_folder: String,
    pub folder_search: String,
    pub bins: Vec<String>,
    pub active_bin: usize,
    pub new_bin_name: String,
    pub folders: Vec<(String, String)>,
    pub storage_ratio: f32,
    pub audio_ratio: f32,
    pub top_ratio: f32,
    pub bins_ratio: f32,
    pub meta_ratio: f32,
    pub status_msg: String,
    pub preview: PreviewTexture,
}

impl Default for MediaPageState {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaPageState {
    pub fn new() -> Self {
        let default_dir = nle_core::paths::default_media_dir();
        let mut folders = vec![(
            default_dir.to_string_lossy().into_owned(),
            "Videos".to_owned(),
        )];
        #[cfg(windows)]
        for letter in b'C'..=b'Z' {
            let root = format!("{}:\\", letter as char);
            let root_path = Path::new(&root);
            if root_path.is_dir() {
                let label = match nle_core::paths::disk_usage_percent(root_path) {
                    Some(pct) => format!("Drive ({}:) (Usage: {pct}%)", letter as char),
                    None => format!("Drive ({}:)", letter as char),
                };
                folders.push((root, label));
            }
        }
        if let Ok(entries) = std::fs::read_dir(&default_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    folders.push((path.to_string_lossy().into_owned(), format!("  {name}")));
                }
            }
        }
        Self {
            selected_asset_id: None,
            audio_tab: 0,
            show_audio: true,
            show_metadata: true,
            selected_folder: default_dir.to_string_lossy().into_owned(),
            folder_search: String::new(),
            bins: vec!["Master".to_owned()],
            active_bin: 0,
            new_bin_name: String::new(),
            folders,
            storage_ratio: 0.27_f32,
            audio_ratio: 0.25_f32,
            top_ratio: 0.56_f32,
            bins_ratio: 0.14_f32,
            meta_ratio: 0.25_f32,
            status_msg: String::new(),
            preview: PreviewTexture::default(),
        }
    }
}

pub fn draw_media_toolbar(ui: &mut egui::Ui, state: &mut MediaPageState, snap: &EditorSnapshot) {
    ui.horizontal_centered(|ui| {
        ui.label(
            egui::RichText::new("Media Storage")
                .strong()
                .size(11.5_f32)
                .color(Color32::WHITE),
        )
        .on_hover_text("Browse local drives and folders to ingest media");
        ui.separator();
        ui.label(
            egui::RichText::new("Clone Tool")
                .size(11.5_f32)
                .color(theme::TEXT_MUTED),
        )
        .on_hover_text("Checksum-verified media backup and card cloning");

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new("Capture")
                    .size(11.0_f32)
                    .color(theme::TEXT_MUTED),
            )
            .on_hover_text("Deck / live signal capture controls");
            ui.separator();
            ui.selectable_label(state.show_metadata, "Metadata")
                .on_hover_text("Toggle selected clip metadata inspector")
                .clicked()
                .then(|| state.show_metadata = !state.show_metadata);
            ui.selectable_label(state.show_audio, "Audio")
                .on_hover_text("Toggle 16-channel embedded audio meters and waveform")
                .clicked()
                .then(|| state.show_audio = !state.show_audio);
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

pub fn draw_media_page(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    state: &mut MediaPageState,
) {
    let avail = ui.available_size();
    let top_h = (avail.y * state.top_ratio).clamp(150.0_f32, (avail.y - 140.0_f32).max(150.0_f32));
    let bottom_h = (avail.y - top_h - 10.0_f32).max(120.0_f32);

    let storage_w =
        (avail.x * state.storage_ratio).clamp(160.0_f32, (avail.x * 0.45_f32).max(180.0_f32));
    let audio_w = if state.show_audio {
        (avail.x * state.audio_ratio).clamp(160.0_f32, (avail.x * 0.40_f32).max(180.0_f32))
    } else {
        0.0_f32
    };
    let viewer_w =
        (avail.x - storage_w - audio_w - if state.show_audio { 20.0_f32 } else { 10.0_f32 })
            .max(180.0_f32);

    let selected_asset: Option<MediaAsset> = state
        .selected_asset_id
        .and_then(|id| snap.project.media_pool.iter().find(|a| a.id == id))
        .cloned();

    // ── UPPER ROW: Media Storage | Preview Viewer | Embedded Audio ───────────
    ui.horizontal(|ui| {
        // Top-Left: Media Storage Browser
        ui.allocate_ui_with_layout(
            Vec2::new(storage_w, top_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                egui::Frame::NONE
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(storage_w - 12.0_f32, top_h - 12.0_f32));
                        ui.label(egui::RichText::new("Media Storage").strong().size(11.0_f32).color(theme::TEXT_SECONDARY));
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut state.selected_folder)
                                    .hint_text("folder path")
                                    .desired_width((storage_w - 92.0_f32).max(60.0_f32)),
                            );
                            if ui.small_button("Import Folder").on_hover_text("Probe and import supported media from this folder into the Media Pool").clicked() {
                                engine.start_import_folder(Path::new(state.selected_folder.trim()), false);
                                state.status_msg = engine.snapshot().last_status;
                            }
                        });
                        if !state.status_msg.is_empty() {
                            ui.label(egui::RichText::new(&state.status_msg).size(9.5_f32).color(theme::ACCENT_AMBER));
                        }
                        ui.separator();
                        egui::ScrollArea::vertical().id_salt("media_storage_scroll").show(ui, |ui| {
                            for (full, label) in &state.folders {
                                let active = &state.selected_folder == full;
                                if ui.selectable_label(active, egui::RichText::new(label).size(11.0_f32)).clicked() {
                                    state.selected_folder = full.clone();
                                }
                            }
                            ui.add_space(6.0_f32);
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new("Files").size(10.0_f32).color(theme::TEXT_MUTED));
                                ui.add(
                                    egui::TextEdit::singleline(&mut state.folder_search)
                                        .hint_text("filter...")
                                        .desired_width((storage_w - 64.0_f32).max(50.0_f32)),
                                );
                            });
                            ui.separator();
                            let fq = state.folder_search.to_ascii_lowercase();
                            if let Ok(entries) = std::fs::read_dir(&state.selected_folder) {
                                let mut files: Vec<_> = entries
                                    .flatten()
                                    .map(|e| e.path())
                                    .filter(|p| p.is_file())
                                    .filter(|p| {
                                        fq.is_empty()
                                            || p.file_name()
                                                .map(|n| n.to_string_lossy().to_ascii_lowercase().contains(&fq))
                                                .unwrap_or(false)
                                    })
                                    .collect();
                                files.sort();
                                if files.is_empty() {
                                    ui.label(egui::RichText::new("(empty)").size(10.0_f32).color(theme::TEXT_MUTED));
                                } else {
                                    for file_path in files {
                                        let name = file_path
                                            .file_name()
                                            .map(|n| n.to_string_lossy().into_owned())
                                            .unwrap_or_default();
                                        ui.horizontal(|ui| {
                                            if ui
                                                .small_button("+")
                                                .on_hover_text("Import this file into Media Pool")
                                                .clicked()
                                            {
                                                engine.start_import_paths(vec![file_path.clone()], false);
                                                state.status_msg = engine.snapshot().last_status;
                                            }
                                            ui.label(egui::RichText::new(name).monospace().size(10.0_f32).color(theme::TEXT_MUTED));
                                        });
                                    }
                                }
                            }
                        });
                    });
            },
        );

        // Draggable vertical splitter: Storage | Viewer
        let (sp1_rect, sp1_resp) = ui.allocate_exact_size(Vec2::new(5.0_f32, top_h), egui::Sense::drag());
        if sp1_resp.hovered() || sp1_resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            ui.painter().rect_filled(sp1_rect, CornerRadius::ZERO, theme::BORDER_STRONG);
        }
        if sp1_resp.dragged() {
            state.storage_ratio = (state.storage_ratio + sp1_resp.drag_delta().x / avail.x.max(1.0_f32)).clamp(0.14_f32, 0.45_f32);
        }

        // Top-Center: Preview Viewer + Transport Bar
        ui.allocate_ui_with_layout(
            Vec2::new(viewer_w, top_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                let hdr_h = 20.0_f32;
                let tr_h = 26.0_f32;
                let screen_h = (top_h - hdr_h - tr_h - 4.0_f32).max(100.0_f32);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("29%").monospace().size(10.0_f32).color(theme::TEXT_MUTED));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(egui::RichText::new(&snap.timecode).monospace().strong().size(10.5_f32).color(theme::TEXT_PRIMARY));
                    });
                });
                let (rect, _) = ui.allocate_exact_size(Vec2::new(viewer_w, screen_h), egui::Sense::hover());
                let p = ui.painter_at(rect);
                p.rect_filled(rect, CornerRadius::ZERO, theme::BG_VIEWER);
                let c = rect.center();
                if let Some(asset) = &selected_asset {
                    let max_src = asset.duration_frames.saturating_sub(1).max(0);
                    let src_frame = snap.project.timeline.playhead_frame.clamp(0, max_src);
                    if asset.width > 0 && asset.height > 0 {
                        let req_w = asset.width.clamp(16, 1920);
                        let req_h = asset.height.clamp(16, 1080);
                        if let Some(frame_img) = engine.clip_thumbnail(asset.id, src_frame, req_w, req_h) {
                            state.preview.paint_with_source(
                                ui,
                                rect,
                                &frame_img,
                                (
                                    snap.revision,
                                    src_frame,
                                    asset.id,
                                    "media_pool_viewer",
                                ),
                            );
                        } else {
                            p.text(
                                c,
                                Align2::CENTER_CENTER,
                                "Cannot decode frame for selected clip",
                                FontId::proportional(11.5_f32),
                                theme::TEXT_MUTED,
                            );
                        }
                    } else {
                        p.text(
                            c,
                            Align2::CENTER_CENTER,
                            "Audio-only clip",
                            FontId::proportional(12.0_f32),
                            theme::TEXT_SECONDARY,
                        );
                    }
                    let tag = format!("{}  ·  {}  ·  {}f", asset.resolution, asset.codec, asset.duration_frames);
                    let tag_pos = Pos2::new(rect.left() + 8.0_f32, rect.bottom() - 8.0_f32);
                    p.text(Pos2::new(rect.left() + 8.0_f32, rect.top() + 8.0_f32), Align2::LEFT_TOP, &asset.name, FontId::proportional(12.5_f32), Color32::WHITE);
                    p.text(tag_pos, Align2::LEFT_BOTTOM, tag, FontId::monospace(9.5_f32), theme::TEXT_SECONDARY);
                    p.text(
                        Pos2::new(rect.right() - 8.0_f32, rect.top() + 8.0_f32),
                        Align2::RIGHT_TOP,
                        format!("Source frame {src_frame}"),
                        FontId::monospace(9.0_f32),
                        theme::TEXT_SECONDARY,
                    );
                } else {
                    p.text(c, Align2::CENTER_CENTER, "No Clip Selected", FontId::proportional(12.0_f32), theme::TEXT_SECONDARY);
                }
                p.rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0_f32, theme::BORDER), StrokeKind::Inside);
                ui.horizontal(|ui| {
                    if transport_glyph_button(ui, "Jump to start (Home)", false, |p, c, s, col| {
                        icons::draw_transport_icon(p, TransportIcon::JumpStart, c, s, col);
                    })
                    .clicked()
                    {
                        engine.apply_action(Action::JumpBoundary { to_end: false });
                    }
                    if transport_glyph_button(ui, "Step back 1 frame", false, |p, c, s, col| {
                        draw_aux_transport_icon(p, AuxTransportIcon::StepBack, c, s, col);
                    })
                    .clicked()
                    {
                        engine.apply_action(Action::StepFrame { delta: -1 });
                    }
                    if transport_glyph_button(ui, "Stop (K)", false, |p, c, s, col| {
                        icons::draw_transport_icon(p, TransportIcon::Stop, c, s, col);
                    })
                    .clicked()
                    {
                        engine.apply_action(Action::ShuttleStop);
                    }
                    let play_icon = if snap.playing {
                        TransportIcon::Pause
                    } else {
                        TransportIcon::Play
                    };
                    if transport_glyph_button(
                        ui,
                        if snap.playing {
                            "Pause (Space)"
                        } else {
                            "Play (Space)"
                        },
                        snap.playing,
                        |p, c, s, col| {
                            icons::draw_transport_icon(p, play_icon, c, s, col);
                        },
                    )
                    .clicked()
                    {
                        engine.apply_action(Action::TogglePlayPause);
                    }
                    if transport_glyph_button(ui, "Shuttle forward (L)", false, |p, c, s, col| {
                        draw_aux_transport_icon(p, AuxTransportIcon::ShuttleForward, c, s, col);
                    })
                    .clicked()
                    {
                        engine.apply_action(Action::ShuttleForward);
                    }
                    if transport_glyph_button(ui, "Jump to end (End)", false, |p, c, s, col| {
                        icons::draw_transport_icon(p, TransportIcon::JumpEnd, c, s, col);
                    })
                    .clicked()
                    {
                        engine.apply_action(Action::JumpBoundary { to_end: true });
                    }
                    let looping = engine.is_looping();
                    if icon_text_button(
                        ui,
                        AuxTransportIcon::Loop,
                        "Loop",
                        "Toggle loop playback",
                        looping,
                    )
                    .clicked()
                    {
                        engine.set_loop(!looping);
                    }
                    ui.separator();
                    let in_mark = snap.project.timeline.mark_in;
                    let in_tip = in_mark.map_or_else(
                        || "Mark In (I)".to_owned(),
                        |frame| format!("Mark In (I) — currently frame {frame}"),
                    );
                    if icon_text_button(
                        ui,
                        AuxTransportIcon::MarkIn,
                        "In",
                        &in_tip,
                        in_mark.is_some(),
                    )
                    .clicked()
                    {
                        engine.apply_action(Action::MarkIn);
                    }
                    let out_mark = snap.project.timeline.mark_out;
                    let out_tip = out_mark.map_or_else(
                        || "Mark Out (O)".to_owned(),
                        |frame| format!("Mark Out (O) — currently frame {frame}"),
                    );
                    if icon_text_button(
                        ui,
                        AuxTransportIcon::MarkOut,
                        "Out",
                        &out_tip,
                        out_mark.is_some(),
                    )
                    .clicked()
                    {
                        engine.apply_action(Action::MarkOut);
                    }
                });
            },
        );

        // Top-Right: Embedded Audio (16-Channel Meters | Waveform)
        if state.show_audio {
            let (sp2_rect, sp2_resp) = ui.allocate_exact_size(Vec2::new(5.0_f32, top_h), egui::Sense::drag());
            if sp2_resp.hovered() || sp2_resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                ui.painter().rect_filled(sp2_rect, CornerRadius::ZERO, theme::BORDER_STRONG);
            }
            if sp2_resp.dragged() {
                state.audio_ratio = (state.audio_ratio - sp2_resp.drag_delta().x / avail.x.max(1.0_f32)).clamp(0.14_f32, 0.40_f32);
            }
            ui.allocate_ui_with_layout(
                Vec2::new(audio_w, top_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::Frame::NONE
                        .fill(theme::BG_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(audio_w - 12.0_f32, top_h - 12.0_f32));
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new("Embedded Audio").strong().size(11.0_f32).color(theme::TEXT_SECONDARY));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    let wf_resp = ui.selectable_label(state.audio_tab == 1, "Waveform");
                                    if wf_resp.clicked() {
                                        state.audio_tab = 1;
                                    }
                                    if state.audio_tab == 1 {
                                        ui.painter().line_segment(
                                            [Pos2::new(wf_resp.rect.left(), wf_resp.rect.bottom() + 1.0_f32), Pos2::new(wf_resp.rect.right(), wf_resp.rect.bottom() + 1.0_f32)],
                                            Stroke::new(2.0_f32, theme::ACCENT_RED),
                                        );
                                    }
                                    let mt_resp = ui.selectable_label(state.audio_tab == 0, "Meters");
                                    if mt_resp.clicked() {
                                        state.audio_tab = 0;
                                    }
                                    if state.audio_tab == 0 {
                                        ui.painter().line_segment(
                                            [Pos2::new(mt_resp.rect.left(), mt_resp.rect.bottom() + 1.0_f32), Pos2::new(mt_resp.rect.right(), mt_resp.rect.bottom() + 1.0_f32)],
                                            Stroke::new(2.0_f32, theme::ACCENT_RED),
                                        );
                                    }
                                });
                            });
                            ui.separator();
                            let m_size = Vec2::new(audio_w - 16.0_f32, (top_h - 54.0_f32).max(80.0_f32));
                            let (m_rect, _) = ui.allocate_exact_size(m_size, egui::Sense::hover());
                            let p = ui.painter_at(m_rect);
                            p.rect_filled(m_rect, CornerRadius::ZERO, theme::BG_VIEWER);

                            if state.audio_tab == 0 {
                                // 16 numbered vertical channel bars + Monitor column
                                let cols = 17_usize;
                                let col_w = (m_rect.width() - 28.0_f32) / cols as f32;
                                let bar_top = m_rect.top() + 18.0_f32;
                                let bar_bot = m_rect.bottom() - 8.0_f32;
                                let bar_h = (bar_bot - bar_top).max(20.0_f32);

                                for db in ["0", "-10", "-20", "-30", "-40", "-50"] {
                                    let idx = match db { "0" => 0.0_f32, "-10" => 0.2_f32, "-20" => 0.4_f32, "-30" => 0.6_f32, "-40" => 0.8_f32, _ => 0.96_f32 };
                                    p.text(Pos2::new(m_rect.left() + 3.0_f32, bar_top + bar_h * idx), Align2::LEFT_CENTER, db, FontId::monospace(8.0_f32), theme::TEXT_MUTED);
                                }

                                for ch in 0..16_usize {
                                    let bx = m_rect.left() + 24.0_f32 + (ch as f32) * col_w;
                                    let bw = (col_w - 3.0_f32).max(3.0_f32);
                                    p.text(Pos2::new(bx + bw * 0.5_f32, m_rect.top() + 9.0_f32), Align2::CENTER_CENTER, format!("{}", ch + 1), FontId::monospace(8.0_f32), theme::TEXT_MUTED);
                                    let ch_rect = Rect::from_min_size(Pos2::new(bx, bar_top), Vec2::new(bw, bar_h));
                                    p.rect_stroke(ch_rect, CornerRadius::ZERO, Stroke::new(1.0_f32, theme::BORDER_STRONG), StrokeKind::Inside);
                                    if snap.playing && ch < 2 {
                                        let lvl = if ch == 0 {
                                            snap.meter_levels.0
                                        } else {
                                            snap.meter_levels.1
                                        };
                                        if lvl > 0.001_f32 {
                                            let fh = bar_h * lvl.clamp(0.0_f32, 1.0_f32);
                                            p.rect_filled(Rect::from_min_size(Pos2::new(bx + 1.0_f32, bar_bot - fh), Vec2::new((bw - 2.0_f32).max(1.0_f32), fh)), CornerRadius::ZERO, theme::ACCENT_GREEN);
                                        }
                                    }
                                }
                                let mon_x = m_rect.left() + 24.0_f32 + 16.0_f32 * col_w;
                                p.text(Pos2::new(mon_x + col_w * 0.45_f32, m_rect.top() + 9.0_f32), Align2::CENTER_CENTER, "M", FontId::monospace(8.0_f32), theme::TEXT_SECONDARY);
                                p.rect_stroke(Rect::from_min_size(Pos2::new(mon_x, bar_top), Vec2::new((col_w - 2.0_f32).max(4.0_f32), bar_h)), CornerRadius::ZERO, Stroke::new(1.0_f32, theme::BORDER_STRONG), StrokeKind::Inside);
                            } else {
                                let bars = snap.waveform_samples.len().max(1);
                                let step = m_rect.width() / bars as f32;
                                for (i, v) in snap.waveform_samples.iter().enumerate() {
                                    let h = v * (m_rect.height() - 16.0_f32);
                                    let x = m_rect.left() + i as f32 * step + step * 0.5_f32;
                                    p.line_segment([Pos2::new(x, m_rect.center().y - h * 0.5_f32), Pos2::new(x, m_rect.center().y + h * 0.5_f32)], Stroke::new(1.5_f32, theme::ACCENT_GREEN));
                                }
                            }
                        });
                },
            );
        }
    });

    // Draggable horizontal splitter: Upper | Lower
    let (hsp_rect, hsp_resp) =
        ui.allocate_exact_size(Vec2::new(avail.x, 5.0_f32), egui::Sense::drag());
    if hsp_resp.hovered() || hsp_resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        ui.painter()
            .rect_filled(hsp_rect, CornerRadius::ZERO, theme::BORDER_STRONG);
    }
    if hsp_resp.dragged() {
        state.top_ratio = (state.top_ratio + hsp_resp.drag_delta().y / avail.y.max(1.0_f32))
            .clamp(0.30_f32, 0.72_f32);
    }

    // ── LOWER ROW: Bins/Smart Bins | Master Media Pool | Metadata ────────────
    let bins_w = (avail.x * state.bins_ratio).clamp(110.0_f32, (avail.x * 0.30_f32).max(140.0_f32));
    let meta_w = if state.show_metadata {
        (avail.x * state.meta_ratio).clamp(160.0_f32, (avail.x * 0.40_f32).max(180.0_f32))
    } else {
        0.0_f32
    };
    let pool_w = (avail.x
        - bins_w
        - meta_w
        - if state.show_metadata {
            20.0_f32
        } else {
            10.0_f32
        })
    .max(180.0_f32);

    ui.horizontal(|ui| {
        // Bottom-Left: Bins & Smart Bins
        ui.allocate_ui_with_layout(
            Vec2::new(bins_w, bottom_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                egui::Frame::NONE
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(bins_w - 12.0_f32, bottom_h - 12.0_f32));
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Bins").strong().size(11.0_f32).color(theme::TEXT_SECONDARY));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("+").on_hover_text("Create new bin").clicked() {
                                    let idx = state.bins.len() + 1;
                                    let name = if state.new_bin_name.trim().is_empty() {
                                        format!("Bin {idx}")
                                    } else {
                                        state.new_bin_name.trim().to_owned()
                                    };
                                    state.bins.push(name);
                                    state.active_bin = state.bins.len() - 1;
                                    state.new_bin_name.clear();
                                }
                            });
                        });
                        ui.separator();
                        let mut remove_bin: Option<usize> = None;
                        for (bi, bname) in state.bins.iter().enumerate() {
                            let resp = ui.selectable_label(state.active_bin == bi, bname.as_str());
                            if resp.clicked() {
                                state.active_bin = bi;
                            }
                            if bi > 0 {
                                resp.context_menu(|ui| {
                                    if ui.button("Delete Bin").clicked() {
                                        remove_bin = Some(bi);
                                        ui.close_menu();
                                    }
                                });
                            }
                        }
                        if let Some(bi) = remove_bin {
                            state.bins.remove(bi);
                            state.active_bin = 0;
                        }
                        ui.add_space(12.0_f32);
                        ui.label(egui::RichText::new("Smart Bins").strong().size(11.0_f32).color(theme::TEXT_SECONDARY));
                        ui.separator();
                        ui.label(egui::RichText::new("Keywords").size(10.5_f32).color(theme::TEXT_MUTED));
                        ui.label(egui::RichText::new("Collections").size(10.5_f32).color(theme::TEXT_MUTED));
                    });
            },
        );

        // Draggable vertical splitter: Bins | Master
        let (bsp_rect, bsp_resp) = ui.allocate_exact_size(Vec2::new(5.0_f32, bottom_h), egui::Sense::drag());
        if bsp_resp.hovered() || bsp_resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            ui.painter().rect_filled(bsp_rect, CornerRadius::ZERO, theme::BORDER_STRONG);
        }
        if bsp_resp.dragged() {
            state.bins_ratio = (state.bins_ratio + bsp_resp.drag_delta().x / avail.x.max(1.0_f32)).clamp(0.08_f32, 0.30_f32);
        }

        // Bottom-Center: Master Media Pool List
        ui.allocate_ui_with_layout(
            Vec2::new(pool_w, bottom_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                egui::Frame::NONE
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(pool_w - 12.0_f32, bottom_h - 12.0_f32));
                        ui.label(egui::RichText::new("Master").strong().size(11.0_f32).color(theme::TEXT_SECONDARY));
                        ui.separator();
                        egui::Grid::new("media_pool_table").striped(true).min_col_width(70.0_f32).show(ui, |ui| {
                            ui.strong("Clip Name");
                            ui.strong("Resolution");
                            ui.strong("Codec");
                            ui.strong("Frames");
                            ui.strong("Timeline");
                            ui.end_row();
                            for asset in &snap.project.media_pool {
                                let is_sel = state.selected_asset_id == Some(asset.id);
                                let is_offline = asset.path.as_deref().is_some_and(|p| !p.is_file());
                                let usage_count = snap.project.usage_count_for_asset(asset.id);
                                let is_used = usage_count > 0;
                                let audio_badge = if asset.has_audio { "♪ " } else { "" };
                                let kind_badge = if asset.width == 0 && asset.height == 0 && asset.has_audio {
                                    "[A]"
                                } else if asset.codec.to_ascii_lowercase().contains("still") {
                                    "[I]"
                                } else {
                                    "[V]"
                                };
                                let display_name = if is_offline {
                                    format!("[OFFLINE] {audio_badge}{kind_badge} {}", asset.name)
                                } else {
                                    format!("{audio_badge}{kind_badge} {}", asset.name)
                                };
                                let label = if is_offline {
                                    egui::RichText::new(display_name).color(theme::ACCENT_RED)
                                } else {
                                    egui::RichText::new(display_name)
                                };
                                let resp = ui.selectable_label(is_sel, label);
                                if is_sel {
                                    ui.painter().line_segment(
                                        [
                                            Pos2::new(resp.rect.left() + 1.0_f32, resp.rect.top() + 1.0_f32),
                                            Pos2::new(resp.rect.left() + 1.0_f32, resp.rect.bottom() - 1.0_f32),
                                        ],
                                        Stroke::new(2.0_f32, theme::ACCENT_ORANGE),
                                    );
                                }
                                if asset.has_audio {
                                    crate::icons::draw_badge_audio_note(
                                        ui.painter(),
                                        Pos2::new(resp.rect.right() - 8.0_f32, resp.rect.center().y),
                                        9.0_f32,
                                        theme::ACCENT_GREEN,
                                    );
                                }
                                if is_used {
                                    ui.painter().line_segment(
                                        [
                                            Pos2::new(resp.rect.left(), resp.rect.bottom()),
                                            Pos2::new(resp.rect.right(), resp.rect.bottom()),
                                        ],
                                        Stroke::new(1.5_f32, theme::ACCENT_RED),
                                    );
                                }
                                if let Some(p) = &asset.path
                                    && is_offline
                                    && resp.clone().on_hover_text(format!("Missing: {}", p.display())).clicked()
                                {
                                    state.selected_asset_id = Some(asset.id);
                                } else if resp.clicked() {
                                    state.selected_asset_id = Some(asset.id);
                                }
                                ui.label(egui::RichText::new(&asset.resolution).monospace().size(10.5_f32));
                                ui.label(egui::RichText::new(&asset.codec).color(theme::TEXT_MUTED));
                                ui.label(egui::RichText::new(format!("{}f", asset.duration_frames)).monospace());
                                ui.horizontal(|ui| {
                                    if is_offline
                                        && ui
                                            .small_button("Relink")
                                            .on_hover_text("Search the current Media Storage folder for this missing file")
                                            .clicked()
                                    {
                                        let dir = Path::new(state.selected_folder.trim()).to_path_buf();
                                        engine.relink_offline_media(&[dir]);
                                        state.status_msg = engine.snapshot().last_status;
                                    }
                                    if ui.small_button("Add").clicked() {
                                        let kind = if asset.has_audio && asset.width == 0 && asset.height == 0 {
                                            TrackKind::Audio
                                        } else {
                                            TrackKind::Video
                                        };
                                        let tid = snap
                                            .project
                                            .timeline
                                            .tracks
                                            .iter()
                                            .find(|t| t.kind == kind && !t.locked)
                                            .map(|t| t.id);
                                        if let Some(tid) = tid {
                                            engine.append_media_asset(asset.id, tid, None);
                                        }
                                    }
                                });
                                ui.end_row();
                            }
                        });
                    });
            },
        );

        // Bottom-Right: Metadata Inspector
        if state.show_metadata {
            let (msp_rect, msp_resp) = ui.allocate_exact_size(Vec2::new(5.0_f32, bottom_h), egui::Sense::drag());
            if msp_resp.hovered() || msp_resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                ui.painter().rect_filled(msp_rect, CornerRadius::ZERO, theme::BORDER_STRONG);
            }
            if msp_resp.dragged() {
                state.meta_ratio = (state.meta_ratio - msp_resp.drag_delta().x / avail.x.max(1.0_f32)).clamp(0.14_f32, 0.40_f32);
            }
            ui.allocate_ui_with_layout(
                Vec2::new(meta_w, bottom_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::Frame::NONE
                        .fill(theme::BG_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(meta_w - 12.0_f32, bottom_h - 12.0_f32));
                            ui.horizontal(|ui| {
                                let (icon_rect, _) = ui.allocate_exact_size(
                                    Vec2::splat(14.0_f32),
                                    egui::Sense::hover(),
                                );
                                let p = ui.painter();
                                let c = icon_rect.center();
                                p.circle_stroke(
                                    c,
                                    5.5_f32,
                                    Stroke::new(1.1_f32, theme::TEXT_SECONDARY),
                                );
                                p.line_segment(
                                    [
                                        Pos2::new(c.x, c.y - 0.4_f32),
                                        Pos2::new(c.x, c.y + 3.0_f32),
                                    ],
                                    Stroke::new(1.3_f32, theme::TEXT_SECONDARY),
                                );
                                p.circle_filled(
                                    Pos2::new(c.x, c.y - 2.8_f32),
                                    0.85_f32,
                                    theme::TEXT_SECONDARY,
                                );
                                ui.label(
                                    egui::RichText::new("Metadata")
                                        .strong()
                                        .size(11.0_f32)
                                        .color(theme::TEXT_SECONDARY),
                                );
                            });
                            ui.separator();
                            egui::ScrollArea::vertical()
                                .id_salt("media_metadata_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    if let Some(asset) = &selected_asset {
                                        let usage_count =
                                            snap.project.usage_count_for_asset(asset.id);
                                        egui::Frame::NONE
                                            .fill(theme::BG_VIEWER)
                                            .stroke(Stroke::new(1.0_f32, theme::BORDER))
                                            .corner_radius(CornerRadius::same(2))
                                            .inner_margin(egui::Margin::same(7))
                                            .show(ui, |ui| {
                                                ui.set_min_width(ui.available_width());
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(&asset.name)
                                                            .strong()
                                                            .size(11.0_f32)
                                                            .color(theme::TEXT_PRIMARY),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(&asset.name);
                                                ui.add_space(3.0_f32);
                                                ui.horizontal_wrapped(|ui| {
                                                    if asset.is_online() {
                                                        meta_badge(ui, "ONLINE", theme::ACCENT_GREEN);
                                                    } else {
                                                        meta_badge(ui, "OFFLINE", theme::ACCENT_RED);
                                                    }
                                                    let kind = if asset.width == 0
                                                        && asset.height == 0
                                                        && asset.has_audio
                                                    {
                                                        "AUDIO"
                                                    } else if asset
                                                        .codec
                                                        .to_ascii_lowercase()
                                                        .contains("still")
                                                    {
                                                        "STILL"
                                                    } else {
                                                        "VIDEO"
                                                    };
                                                    meta_badge(ui, kind, theme::TEXT_SECONDARY);
                                                    if asset.has_audio {
                                                        meta_badge(
                                                            ui,
                                                            "EMBEDDED AUDIO",
                                                            theme::ACCENT_GREEN,
                                                        );
                                                    }
                                                    if usage_count > 0 {
                                                        meta_badge(
                                                            ui,
                                                            &format!("USED ×{usage_count}"),
                                                            theme::ACCENT_RED,
                                                        );
                                                    }
                                                });
                                            });

                                        draw_meta_section_header(ui, "Clip Properties");
                                        meta_row(ui, "Resolution", &asset.resolution, true);
                                        meta_row(ui, "Codec", &asset.codec, false);
                                        meta_row(
                                            ui,
                                            "Frame Rate",
                                            &format!("{} fps", asset.fps),
                                            true,
                                        );
                                        meta_row(
                                            ui,
                                            "Duration",
                                            &format!("{} frames", asset.duration_frames),
                                            true,
                                        );
                                        if let Some(fps) = asset.fps_rational {
                                            meta_row(
                                                ui,
                                                "Rational FPS",
                                                &format!("{}/{}", fps.num, fps.den),
                                                true,
                                            );
                                        }
                                        if asset.width > 0 && asset.height > 0 {
                                            meta_row(
                                                ui,
                                                "Raster",
                                                &format!("{} × {} px", asset.width, asset.height),
                                                true,
                                            );
                                        }

                                        if let Some(color) = &asset.color {
                                            draw_meta_section_header(ui, "Color");
                                            meta_row(
                                                ui,
                                                "Primaries",
                                                &format!("{:?}", color.primaries),
                                                false,
                                            );
                                            meta_row(
                                                ui,
                                                "Transfer",
                                                &format!("{:?}", color.transfer),
                                                false,
                                            );
                                            meta_row(
                                                ui,
                                                "Matrix",
                                                &format!("{:?}", color.matrix),
                                                false,
                                            );
                                            meta_row(
                                                ui,
                                                "Range",
                                                &format!("{:?}", color.range),
                                                false,
                                            );
                                        }

                                        draw_meta_section_header(ui, "Audio");
                                        if asset.has_audio {
                                            ui.horizontal(|ui| {
                                                let (note_rect, _) = ui.allocate_exact_size(
                                                    Vec2::splat(11.0_f32),
                                                    egui::Sense::hover(),
                                                );
                                                icons::draw_badge_audio_note(
                                                    ui.painter(),
                                                    note_rect.center(),
                                                    11.0_f32,
                                                    theme::ACCENT_GREEN,
                                                );
                                                ui.label(
                                                    egui::RichText::new("Embedded audio")
                                                        .size(9.5_f32)
                                                        .color(theme::TEXT_SECONDARY),
                                                );
                                            });
                                            meta_row(
                                                ui,
                                                "Sample Rate",
                                                &format!("{} Hz", asset.sample_rate_hz),
                                                true,
                                            );
                                            meta_row(
                                                ui,
                                                "Channels",
                                                &format!("{} ch", asset.channels),
                                                true,
                                            );
                                        } else {
                                            ui.label(
                                                egui::RichText::new("No embedded audio stream")
                                                    .size(9.5_f32)
                                                    .color(theme::TEXT_MUTED),
                                            );
                                        }

                                        draw_meta_section_header(ui, "Media Pool");
                                        meta_row(
                                            ui,
                                            "Timeline Uses",
                                            &usage_count.to_string(),
                                            true,
                                        );
                                        if let Some(proxy) = &asset.proxy_path {
                                            meta_row(
                                                ui,
                                                "Proxy",
                                                &proxy.display().to_string(),
                                                true,
                                            );
                                        }

                                        draw_meta_section_header(ui, "File");
                                        if let Some(path) = &asset.path {
                                            let path_text = path.display().to_string();
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&path_text)
                                                        .monospace()
                                                        .size(9.0_f32)
                                                        .color(theme::TEXT_SECONDARY),
                                                )
                                                .wrap(),
                                            );
                                        } else {
                                            ui.label(
                                                egui::RichText::new("No backing file path")
                                                    .size(9.5_f32)
                                                    .color(theme::TEXT_MUTED),
                                            );
                                        }
                                    } else {
                                        ui.add_space(16.0_f32);
                                        ui.vertical_centered(|ui| {
                                            let (icon_rect, _) = ui.allocate_exact_size(
                                                Vec2::splat(28.0_f32),
                                                egui::Sense::hover(),
                                            );
                                            let p = ui.painter();
                                            let frame_rect = Rect::from_center_size(
                                                icon_rect.center(),
                                                Vec2::new(24.0_f32, 16.0_f32),
                                            );
                                            p.rect_stroke(
                                                frame_rect,
                                                CornerRadius::same(2),
                                                Stroke::new(1.1_f32, theme::TEXT_MUTED),
                                                StrokeKind::Inside,
                                            );
                                            p.line_segment(
                                                [
                                                    Pos2::new(
                                                        frame_rect.left() + 3.0_f32,
                                                        frame_rect.center().y,
                                                    ),
                                                    Pos2::new(
                                                        frame_rect.right() - 3.0_f32,
                                                        frame_rect.center().y,
                                                    ),
                                                ],
                                                Stroke::new(0.9_f32, theme::TEXT_MUTED),
                                            );
                                            ui.add_space(2.0_f32);
                                            ui.label(
                                                egui::RichText::new("Nothing to inspect")
                                                    .size(11.0_f32)
                                                    .color(theme::TEXT_SECONDARY),
                                            );
                                            ui.label(
                                                egui::RichText::new(
                                                    "Select a clip in the Media Pool to view its properties.",
                                                )
                                                .size(9.5_f32)
                                                .color(theme::TEXT_MUTED),
                                            );
                                        });
                                    }
                                });
                        });
                },
            );
        }
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuxTransportIcon {
    StepBack,
    ShuttleForward,
    Loop,
    MarkIn,
    MarkOut,
}

fn transport_glyph_button(
    ui: &mut egui::Ui,
    tooltip: &str,
    active: bool,
    draw: impl FnOnce(&egui::Painter, Pos2, f32, Color32),
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(24.0_f32, 21.0_f32), egui::Sense::click());
    let resp = resp.on_hover_text(tooltip);
    let hovered = resp.hovered();
    let fill = if active || hovered {
        theme::BG_PANEL_RAISED
    } else {
        theme::BG_BAR
    };
    let border = if active {
        theme::ACCENT_RED
    } else if hovered {
        theme::BORDER_STRONG
    } else {
        theme::BORDER
    };
    let color = if active {
        theme::ACCENT_GREEN
    } else if hovered {
        theme::TEXT_PRIMARY
    } else {
        theme::TEXT_SECONDARY
    };
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::same(2), fill);
    p.rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    draw(&p, rect.center(), 12.0_f32, color);
    if active {
        p.line_segment(
            [
                Pos2::new(rect.left() + 2.0_f32, rect.bottom()),
                Pos2::new(rect.right() - 2.0_f32, rect.bottom()),
            ],
            Stroke::new(1.5_f32, theme::ACCENT_GREEN),
        );
    }
    resp
}

fn icon_text_button(
    ui: &mut egui::Ui,
    icon: AuxTransportIcon,
    label: &str,
    tooltip: &str,
    active: bool,
) -> egui::Response {
    let font = FontId::proportional(10.5_f32);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), theme::TEXT_PRIMARY);
    let pad_x = 7.0_f32;
    let icon_w = 12.0_f32;
    let gap = 5.0_f32;
    let height = 21.0_f32;
    let width = pad_x * 2.0_f32 + icon_w + gap + galley.size().x;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::click());
    let resp = resp.on_hover_text(tooltip);
    let hovered = resp.hovered();
    let fill = if active || hovered {
        theme::BG_PANEL_RAISED
    } else {
        theme::BG_BAR
    };
    let border = if active {
        theme::ACCENT_RED
    } else if hovered {
        theme::BORDER_STRONG
    } else {
        theme::BORDER
    };
    let text_color = if active || hovered {
        theme::TEXT_PRIMARY
    } else {
        theme::TEXT_SECONDARY
    };
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::same(2), fill);
    p.rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    let icon_center = Pos2::new(rect.left() + pad_x + icon_w * 0.5_f32, rect.center().y);
    draw_aux_transport_icon(
        &p,
        icon,
        icon_center,
        11.0_f32,
        if active {
            theme::ACCENT_AMBER
        } else {
            text_color
        },
    );
    p.text(
        Pos2::new(rect.left() + pad_x + icon_w + gap, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        text_color,
    );
    if active {
        p.line_segment(
            [
                Pos2::new(rect.left() + 2.0_f32, rect.bottom()),
                Pos2::new(rect.right() - 2.0_f32, rect.bottom()),
            ],
            Stroke::new(1.5_f32, theme::ACCENT_RED),
        );
    }
    resp
}

fn draw_aux_transport_icon(
    painter: &egui::Painter,
    icon: AuxTransportIcon,
    center: Pos2,
    size: f32,
    color: Color32,
) {
    let r = size * 0.38_f32;
    let stroke = Stroke::new(1.2_f32, color);
    match icon {
        AuxTransportIcon::StepBack => {
            painter.rect_filled(
                Rect::from_center_size(
                    Pos2::new(center.x - r * 0.85_f32, center.y),
                    Vec2::new(1.8_f32, r * 1.9_f32),
                ),
                CornerRadius::ZERO,
                color,
            );
            let pts = vec![
                Pos2::new(center.x + r * 0.75_f32, center.y - r * 0.85_f32),
                Pos2::new(center.x - r * 0.45_f32, center.y),
                Pos2::new(center.x + r * 0.75_f32, center.y + r * 0.85_f32),
            ];
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        AuxTransportIcon::ShuttleForward => {
            for offset in [-r * 0.85_f32, r * 0.1_f32] {
                let pts = vec![
                    Pos2::new(center.x + offset, center.y - r * 0.8_f32),
                    Pos2::new(center.x + offset + r * 1.0_f32, center.y),
                    Pos2::new(center.x + offset, center.y + r * 0.8_f32),
                ];
                painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
            }
        }
        AuxTransportIcon::Loop => {
            let rect = Rect::from_center_size(center, Vec2::new(r * 2.25_f32, r * 1.35_f32));
            painter.rect_stroke(rect, CornerRadius::same(3), stroke, StrokeKind::Inside);
            let arrow = vec![
                Pos2::new(center.x + r * 0.75_f32, rect.top() - r * 0.25_f32),
                Pos2::new(center.x + r * 0.3_f32, rect.top() + r * 0.02_f32),
                Pos2::new(center.x + r * 0.78_f32, rect.top() + r * 0.32_f32),
            ];
            painter.add(egui::Shape::convex_polygon(arrow, color, Stroke::NONE));
        }
        AuxTransportIcon::MarkIn => {
            let top = center.y - r * 0.88_f32;
            let bottom = center.y + r * 0.88_f32;
            let x = center.x - r * 0.22_f32;
            painter.line_segment(
                [
                    Pos2::new(x - r * 0.18_f32, top),
                    Pos2::new(x + r * 0.55_f32, top),
                ],
                stroke,
            );
            painter.line_segment([Pos2::new(x, top), Pos2::new(x, bottom)], stroke);
            painter.line_segment(
                [
                    Pos2::new(x - r * 0.18_f32, bottom),
                    Pos2::new(x + r * 0.55_f32, bottom),
                ],
                stroke,
            );
            let tri = vec![
                Pos2::new(center.x + r * 0.25_f32, center.y),
                Pos2::new(center.x + r * 0.85_f32, center.y - r * 0.45_f32),
                Pos2::new(center.x + r * 0.85_f32, center.y + r * 0.45_f32),
            ];
            painter.add(egui::Shape::convex_polygon(tri, color, Stroke::NONE));
        }
        AuxTransportIcon::MarkOut => {
            let top = center.y - r * 0.88_f32;
            let bottom = center.y + r * 0.88_f32;
            let x = center.x + r * 0.22_f32;
            painter.line_segment(
                [
                    Pos2::new(x - r * 0.55_f32, top),
                    Pos2::new(x + r * 0.18_f32, top),
                ],
                stroke,
            );
            painter.line_segment([Pos2::new(x, top), Pos2::new(x, bottom)], stroke);
            painter.line_segment(
                [
                    Pos2::new(x - r * 0.55_f32, bottom),
                    Pos2::new(x + r * 0.18_f32, bottom),
                ],
                stroke,
            );
            let tri = vec![
                Pos2::new(center.x - r * 0.25_f32, center.y),
                Pos2::new(center.x - r * 0.85_f32, center.y - r * 0.45_f32),
                Pos2::new(center.x - r * 0.85_f32, center.y + r * 0.45_f32),
            ];
            painter.add(egui::Shape::convex_polygon(tri, color, Stroke::NONE));
        }
    }
}

fn draw_meta_section_header(ui: &mut egui::Ui, title: &str) {
    ui.add_space(5.0_f32);
    ui.label(
        egui::RichText::new(title)
            .strong()
            .size(9.5_f32)
            .color(theme::TEXT_SECONDARY),
    );
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), 2.0_f32),
        egui::Sense::hover(),
    );
    ui.painter().line_segment(
        [
            Pos2::new(rect.left(), rect.center().y),
            Pos2::new(rect.right(), rect.center().y),
        ],
        Stroke::new(1.0_f32, theme::BORDER),
    );
    ui.add_space(2.0_f32);
}

fn meta_row(ui: &mut egui::Ui, label: &str, value: &str, monospace: bool) {
    let row_width = ui.available_width();
    ui.horizontal(|ui| {
        ui.set_width(row_width);
        let label_width = (row_width * 0.42_f32).clamp(52.0_f32, 86.0_f32);
        ui.allocate_ui_with_layout(
            Vec2::new(label_width, 16.0_f32),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(label)
                            .size(9.0_f32)
                            .color(theme::TEXT_MUTED),
                    )
                    .truncate(),
                );
            },
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut text = egui::RichText::new(value)
                .size(9.5_f32)
                .color(theme::TEXT_PRIMARY);
            if monospace {
                text = text.monospace();
            }
            ui.add(egui::Label::new(text).truncate())
                .on_hover_text(value);
        });
    });
}

fn meta_badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    let fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 32);
    egui::Frame::NONE
        .fill(fill)
        .corner_radius(CornerRadius::same(2))
        .inner_margin(egui::Margin::symmetric(5, 2))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .strong()
                    .size(8.5_f32)
                    .color(color),
            );
        });
}
