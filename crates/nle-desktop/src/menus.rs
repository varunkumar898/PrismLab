use crate::nodes::NodeGraph;
use crate::theme;
use eframe::egui::{self, Color32, Stroke, Ui};
use nle_core::{Action, ColorGrade, EditorEngine, EditorSnapshot, Page, Tool};

pub struct MenuCtx<'a> {
    pub engine: &'a mut EditorEngine,
    pub snap: &'a EditorSnapshot,
    pub show_shortcuts: &'a mut bool,
    pub show_media_pool: &'a mut bool,
    pub show_inspector: &'a mut bool,
    pub show_project_manager: &'a mut bool,
    pub show_settings: &'a mut bool,
    pub show_report: &'a mut bool,
    pub show_branch_page: &'a mut bool,
    pub fusion_graph: &'a mut NodeGraph,
    pub color_graph: &'a mut NodeGraph,
}

fn menu_row(ui: &mut Ui, label: &str, shortcut: &str, enabled: bool) -> bool {
    let row_w = ui.available_width().max(210.0_f32);
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(row_w, 19.0_f32),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let hovered = enabled && resp.hovered();
    if hovered {
        ui.painter().rect_filled(
            rect,
            egui::CornerRadius::same(1),
            Color32::from_rgb(18, 18, 22),
        );
    }
    let text_col = if hovered {
        Color32::WHITE
    } else if enabled {
        theme::TEXT_PRIMARY
    } else {
        theme::TEXT_MUTED
    };
    let sc_col = if hovered {
        Color32::WHITE
    } else if enabled {
        theme::TEXT_SECONDARY
    } else {
        theme::TEXT_MUTED
    };
    ui.painter().text(
        egui::pos2(rect.left() + 8.0_f32, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(11.5_f32),
        text_col,
    );
    if !shortcut.is_empty() {
        ui.painter().text(
            egui::pos2(rect.right() - 8.0_f32, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            shortcut,
            egui::FontId::proportional(10.5_f32),
            sc_col,
        );
    }
    enabled && resp.clicked()
}

pub fn draw_menu_bar(ctx: &egui::Context, mc: &mut MenuCtx<'_>) {
    let has_clip = mc.snap.selected_clip_id.is_some();
    let clip_id = mc.snap.selected_clip_id;

    egui::TopBottomPanel::top("menu_bar")
        .exact_height(24.0_f32)
        .frame(
            egui::Frame::NONE
                .fill(theme::BG_BAR)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .inner_margin(egui::Margin::symmetric(8, 2)),
        )
        .show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                // 1. File
                ui.menu_button("File", |ui| {
                    ui.set_min_width(220.0_f32);
                    if menu_row(ui, "New Project...", "", true) {
                        *mc.show_project_manager = true;
                        ui.close_menu();
                    }
                    if menu_row(ui, "Open Recent Project", ">", true) {
                        *mc.show_project_manager = true;
                        ui.close_menu();
                    }
                    if menu_row(ui, "New Bin", "Ctrl+Shift+N", true) {
                        mc.engine
                            .apply_action(Action::SwitchPage { page: Page::Media });
                        ui.close_menu();
                    }
                    if menu_row(ui, "New Smart Bin...", "", true) {
                        mc.engine
                            .apply_action(Action::SwitchPage { page: Page::Media });
                        ui.close_menu();
                    }
                    if menu_row(ui, "New Timeline...", "Ctrl+N", true) {
                        mc.engine.create_timeline(None);
                        ui.close_menu();
                    }
                    let can_close_tl = mc.engine.timeline_names().len() > 1;
                    if menu_row(ui, "Close Timeline", "", can_close_tl) {
                        mc.engine.close_active_timeline();
                        ui.close_menu();
                    }
                    if menu_row(ui, "Close Project", "", true) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_row(ui, "Save Project", "Ctrl+S", true) {
                        let target = mc
                            .engine
                            .current_project_path()
                            .map(std::path::Path::to_path_buf)
                            .unwrap_or_else(|| {
                                let stem =
                                    nle_core::paths::sanitize_filename_stem(&mc.snap.project.name);
                                nle_core::paths::projects_dir().join(format!("{stem}.plp.json"))
                            });
                        let _ = mc.engine.save_project_atomic(&target);
                        ui.close_menu();
                    }
                    if menu_row(ui, "Save Project As...", "Ctrl+Shift+S", true) {
                        let stem = nle_core::paths::sanitize_filename_stem(&mc.snap.project.name);
                        let target =
                            nle_core::paths::projects_dir().join(format!("{stem}.copy.plp.json"));
                        let _ = mc.engine.save_project_atomic(&target);
                        ui.close_menu();
                    }
                    if menu_row(ui, "Create Timeline Backup...", "Ctrl+Alt+S", true) {
                        let _ = mc.engine.autosave_to(&nle_core::paths::autosave_dir());
                        ui.close_menu();
                    }
                    ui.separator();
                    let has_path = mc.engine.current_project_path().is_some();
                    if menu_row(ui, "Revert to Last Saved Version...", "", has_path) {
                        if let Some(p) = mc
                            .engine
                            .current_project_path()
                            .map(std::path::Path::to_path_buf)
                        {
                            let _ = mc.engine.load_project_from_file(&p);
                        }
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_row(ui, "Import", ">", true) {
                        mc.engine
                            .apply_action(Action::SwitchPage { page: Page::Media });
                        ui.close_menu();
                    }
                    if menu_row(ui, "Import Project...", "", true) {
                        *mc.show_project_manager = true;
                        ui.close_menu();
                    }
                    let _ = menu_row(ui, "Import Metadata To", ">", false);
                    ui.separator();
                    if menu_row(ui, "Export", ">", true) {
                        mc.engine.apply_action(Action::SwitchPage {
                            page: Page::Deliver,
                        });
                        ui.close_menu();
                    }
                    if menu_row(ui, "Export Project...", "Ctrl+E", true) {
                        if let Ok(json) = mc.engine.export_project_json() {
                            let _ = std::fs::write("project_export.json", json);
                        }
                        ui.close_menu();
                    }
                    let _ = menu_row(ui, "Export Metadata From", ">", false);
                    ui.separator();
                    if menu_row(ui, "Quick Export...", "", true) {
                        mc.engine.apply_action(Action::SwitchPage {
                            page: Page::Deliver,
                        });
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_row(ui, "Project Manager...", "Shift+0", true) {
                        *mc.show_project_manager = true;
                        ui.close_menu();
                    }
                    if menu_row(ui, "Project Settings...", "Shift+9", true) {
                        *mc.show_settings = true;
                        ui.close_menu();
                    }
                    if menu_row(ui, "Project Notes...", "", true) {
                        *mc.show_settings = true;
                        ui.close_menu();
                    }
                    ui.separator();
                    let _ = menu_row(ui, "Media Management...", "", false);
                    let _ = menu_row(ui, "Reconform from Bins...", "", false);
                });

                // 2. Edit
                ui.menu_button("Edit", |ui| {
                    ui.set_min_width(220.0_f32);
                    if menu_row(ui, "Undo", "Ctrl+Z", mc.snap.undo_depth > 0) {
                        mc.engine.apply_action(Action::Undo);
                        ui.close_menu();
                    }
                    if menu_row(ui, "Redo", "Ctrl+Shift+Z", mc.snap.redo_depth > 0) {
                        mc.engine.apply_action(Action::Redo);
                        ui.close_menu();
                    }
                    let _ = menu_row(ui, "History", ">", false);
                    ui.separator();
                    if menu_row(ui, "Cut", "Ctrl+X", has_clip) {
                        let _ = mc.engine.copy_selected_clip();
                        mc.engine.apply_action(Action::DeleteClip { ripple: false });
                        ui.close_menu();
                    }
                    if menu_row(ui, "Ripple Cut", "Ctrl+Shift+X", has_clip) {
                        let _ = mc.engine.copy_selected_clip();
                        mc.engine.apply_action(Action::DeleteClip { ripple: true });
                        ui.close_menu();
                    }
                    if menu_row(ui, "Copy", "Ctrl+C", has_clip) {
                        let _ = mc.engine.copy_selected_clip();
                        ui.close_menu();
                    }
                    if menu_row(ui, "Paste", "Ctrl+V", true) {
                        let _ = mc.engine.paste_clip_at_playhead();
                        ui.close_menu();
                    }
                    if menu_row(ui, "Paste Insert", "Ctrl+Shift+V", true) {
                        let _ = mc.engine.paste_clip_at_playhead();
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_row(ui, "Delete Selected", "Backspace", has_clip) {
                        mc.engine.apply_action(Action::DeleteClip { ripple: false });
                        ui.close_menu();
                    }
                    if menu_row(ui, "Ripple Delete", "Shift+Backspace", has_clip) {
                        mc.engine.apply_action(Action::DeleteClip { ripple: true });
                        ui.close_menu();
                    }
                    if menu_row(ui, "Delete Gaps", "", true) {
                        mc.engine.delete_gaps();
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_row(ui, "Select All", "Ctrl+A", true) {
                        if let Some(first_cid) = mc
                            .snap
                            .project
                            .timeline
                            .tracks
                            .iter()
                            .flat_map(|t| t.clips.iter())
                            .next()
                            .map(|c| c.id)
                        {
                            mc.engine.select_clip(Some(first_cid));
                        }
                        ui.close_menu();
                    }
                    if menu_row(ui, "Deselect All", "Ctrl+Shift+A", has_clip) {
                        mc.engine.select_clip(None);
                        ui.close_menu();
                    }
                    ui.separator();
                    let first_asset = mc.snap.project.media_pool.first().map(|a| a.id);
                    if menu_row(ui, "Insert", "F9", first_asset.is_some())
                        && let Some(aid) = first_asset
                    {
                        mc.engine.insert_media_asset(
                            aid,
                            1,
                            mc.snap.project.timeline.playhead_frame,
                        );
                        ui.close_menu();
                    }
                    if menu_row(ui, "Overwrite", "F10", first_asset.is_some())
                        && let Some(aid) = first_asset
                    {
                        mc.engine.overwrite_media_asset(
                            aid,
                            1,
                            mc.snap.project.timeline.playhead_frame,
                        );
                        ui.close_menu();
                    }
                    if menu_row(ui, "Replace", "F11", first_asset.is_some())
                        && let Some(aid) = first_asset
                    {
                        mc.engine.overwrite_media_asset(
                            aid,
                            1,
                            mc.snap.project.timeline.playhead_frame,
                        );
                        ui.close_menu();
                    }
                    if menu_row(ui, "Place on Top", "F12", first_asset.is_some())
                        && let Some(aid) = first_asset
                    {
                        if let Some(top_v) = mc
                            .snap
                            .project
                            .timeline
                            .tracks
                            .iter()
                            .rev()
                            .find(|t| t.kind == nle_core::TrackKind::Video && !t.locked)
                            .map(|t| t.id)
                        {
                            mc.engine.append_media_asset(
                                aid,
                                top_v,
                                Some(mc.snap.project.timeline.playhead_frame),
                            );
                        }
                        ui.close_menu();
                    }
                    if menu_row(ui, "Ripple Overwrite", "Shift+F10", first_asset.is_some())
                        && let Some(aid) = first_asset
                    {
                        mc.engine.overwrite_media_asset(
                            aid,
                            1,
                            mc.snap.project.timeline.playhead_frame,
                        );
                        ui.close_menu();
                    }
                    if menu_row(ui, "Fit to Fill", "Shift+F11", first_asset.is_some())
                        && let Some(aid) = first_asset
                    {
                        mc.engine.insert_media_asset(
                            aid,
                            1,
                            mc.snap.project.timeline.playhead_frame,
                        );
                        ui.close_menu();
                    }
                    if menu_row(
                        ui,
                        "Append to End of Timeline",
                        "Shift+F12",
                        first_asset.is_some(),
                    ) && let Some(aid) = first_asset
                    {
                        mc.engine.append_media_asset(aid, 1, None);
                        ui.close_menu();
                    }
                });

                // 3. Trim
                ui.menu_button("Trim", |ui| {
                    ui.set_min_width(220.0_f32);
                    if menu_row(ui, "Normal Edit Mode", "A", true) {
                        mc.engine
                            .apply_action(Action::SelectTool { tool: Tool::Select });
                        ui.close_menu();
                    }
                    let _ = menu_row(ui, "Trim Mode", "T", false);
                    let _ = menu_row(ui, "Range Selection Mode", "R", false);
                    let _ = menu_row(ui, "Dynamic Trim Mode", "W", false);
                    let _ = menu_row(ui, "Toggle Slip/Slide Mode", "S", false);
                    if menu_row(ui, "Blade Edit Mode", "B", true) {
                        mc.engine
                            .apply_action(Action::SelectTool { tool: Tool::Blade });
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_row(ui, "Trim Left -1f", "", has_clip)
                        && let Some(id) = clip_id
                    {
                        mc.engine.trim_clip(id, "left", -1);
                        ui.close_menu();
                    }
                    if menu_row(ui, "Trim Left +1f", "", has_clip)
                        && let Some(id) = clip_id
                    {
                        mc.engine.trim_clip(id, "left", 1);
                        ui.close_menu();
                    }
                    if menu_row(ui, "Trim Right -1f", "", has_clip)
                        && let Some(id) = clip_id
                    {
                        mc.engine.trim_clip(id, "right", -1);
                        ui.close_menu();
                    }
                    if menu_row(ui, "Trim Right +1f", "", has_clip)
                        && let Some(id) = clip_id
                    {
                        mc.engine.trim_clip(id, "right", 1);
                        ui.close_menu();
                    }
                    ui.separator();
                    let _ = menu_row(ui, "Trim Start", "Shift+[", false);
                    let _ = menu_row(ui, "Trim End", "Shift+]", false);
                    if menu_row(ui, "Extend Edit", "E", has_clip)
                        && let Some(id) = clip_id
                    {
                        mc.engine.trim_clip(id, "right", 12);
                        ui.close_menu();
                    }
                    ui.separator();
                    let _ = menu_row(ui, "Fade In to Playhead", "Alt+Shift+D", false);
                    let _ = menu_row(ui, "Fade Out to Playhead", "Alt+Shift+G", false);
                    if menu_row(ui, "Crossfade Selection", "", has_clip)
                        && let Some(id) = clip_id
                    {
                        if let Some((tid, start)) =
                            mc.snap.project.timeline.tracks.iter().find_map(|t| {
                                t.clips
                                    .iter()
                                    .find(|c| c.id == id)
                                    .map(|c| (t.id, c.start_frame))
                            })
                        {
                            mc.engine.add_transition(tid, start, "Cross Dissolve", 12);
                        }
                        ui.close_menu();
                    }
                });

                // 4. Timeline
                ui.menu_button("Timeline", |ui| {
                    ui.set_min_width(220.0_f32);
                    if menu_row(ui, "Add Transition", "Ctrl+T", true) {
                        mc.engine.add_transition(
                            1,
                            mc.snap.project.timeline.playhead_frame,
                            "Cross Dissolve",
                            12,
                        );
                        ui.close_menu();
                    }
                    if menu_row(ui, "Add Video Only Transition", "Alt+T", true) {
                        if let Some(vid) = mc
                            .snap
                            .project
                            .timeline
                            .tracks
                            .iter()
                            .find(|t| t.kind == nle_core::TrackKind::Video && !t.locked)
                            .map(|t| t.id)
                        {
                            mc.engine.add_transition(
                                vid,
                                mc.snap.project.timeline.playhead_frame,
                                "Cross Dissolve",
                                12,
                            );
                        }
                        ui.close_menu();
                    }
                    if menu_row(ui, "Add Audio Only Transition", "Shift+T", true) {
                        if let Some(aid) = mc
                            .snap
                            .project
                            .timeline
                            .tracks
                            .iter()
                            .find(|t| t.kind == nle_core::TrackKind::Audio && !t.locked)
                            .map(|t| t.id)
                        {
                            mc.engine.add_transition(
                                aid,
                                mc.snap.project.timeline.playhead_frame,
                                "Cross Fade",
                                12,
                            );
                        }
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_row(ui, "Razor", "Ctrl+B", true) {
                        mc.engine.apply_action(Action::SplitAtPlayhead);
                        ui.close_menu();
                    }
                    if menu_row(ui, "Split Clips", "Ctrl+\\", true) {
                        mc.engine.apply_action(Action::SplitAtPlayhead);
                        ui.close_menu();
                    }
                    let _ = menu_row(ui, "Join Clips", "Alt+\\", false);
                    let _ = menu_row(ui, "Detect Scene Cuts", "", false);
                    ui.separator();
                    let _ = menu_row(ui, "Multicam Editing", "Ctrl+Shift+\\", false);
                    let _ = menu_row(ui, "Record Voiceover...", "", false);
                    ui.separator();
                    let _ = menu_row(ui, "Match Frame", "F", false);
                    let snap_on = mc.engine.is_snapping();
                    if menu_row(
                        ui,
                        if snap_on {
                            "Snapping [ON]"
                        } else {
                            "Snapping [OFF]"
                        },
                        "N",
                        true,
                    ) {
                        mc.engine.set_snapping(!snap_on);
                        ui.close_menu();
                    }
                    let link_on = mc.engine.is_linked_selection();
                    if menu_row(
                        ui,
                        if link_on {
                            "Linked Selection [ON]"
                        } else {
                            "Linked Selection [OFF]"
                        },
                        "Ctrl+Shift+L",
                        true,
                    ) {
                        mc.engine.set_linked_selection(!link_on);
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_row(ui, "Track Lock", ">", true) {
                        let any_locked = mc.snap.project.timeline.tracks.iter().any(|t| t.locked);
                        let tids: Vec<u64> = mc
                            .snap
                            .project
                            .timeline
                            .tracks
                            .iter()
                            .filter(|t| t.locked == any_locked)
                            .map(|t| t.id)
                            .collect();
                        for tid in tids {
                            mc.engine.toggle_track_lock(tid);
                        }
                        ui.close_menu();
                    }
                    let _ = menu_row(ui, "Sync Lock", ">", false);
                });

                // 5. Clip
                ui.menu_button("Clip", |ui| {
                    ui.set_min_width(220.0_f32);
                    let _ = menu_row(ui, "New Compound Clip...", "", false);
                    if menu_row(ui, "New Compose Clip...", "", true) {
                        mc.engine
                            .apply_action(Action::SwitchPage { page: Page::Fusion });
                        ui.close_menu();
                    }
                    ui.separator();
                    let _ = menu_row(ui, "Enable/Disable Clip", "D", has_clip);
                    let _ = menu_row(ui, "Link Clips", "Ctrl+Alt+L", false);
                    if menu_row(ui, "Change Clip Duration...", "Ctrl+D", has_clip)
                        && let Some(id) = clip_id
                    {
                        mc.engine.trim_clip(id, "right", 24);
                        ui.close_menu();
                    }
                    let _ = menu_row(ui, "Clip Speed", ">", false);
                    ui.separator();
                    let _ = menu_row(ui, "Auto Align Clips", "", false);
                    let _ = menu_row(ui, "Audio Operations", ">", false);
                    let _ = menu_row(ui, "Render Cache", ">", false);
                    ui.separator();
                    if menu_row(ui, "Find Clip in Media Pool", "Alt+F", has_clip) {
                        mc.engine
                            .apply_action(Action::SwitchPage { page: Page::Media });
                        ui.close_menu();
                    }
                });

                // 6. Mark
                ui.menu_button("Mark", |ui| {
                    ui.set_min_width(220.0_f32);
                    if menu_row(ui, "Mark In", "I", true) {
                        mc.engine.apply_action(Action::MarkIn);
                        ui.close_menu();
                    }
                    if menu_row(ui, "Mark Out", "O", true) {
                        mc.engine.apply_action(Action::MarkOut);
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_row(ui, "Clear In", "Alt+I", true) {
                        mc.engine.clear_mark_in();
                        ui.close_menu();
                    }
                    if menu_row(ui, "Clear Out", "Alt+O", true) {
                        mc.engine.clear_mark_out();
                        ui.close_menu();
                    }
                    if menu_row(ui, "Clear In and Out", "Alt+X", true) {
                        mc.engine.apply_action(Action::ClearMarks);
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_row(ui, "Mark Clip", "X", has_clip) {
                        mc.engine.mark_selected_clip();
                        ui.close_menu();
                    }
                    let _ = menu_row(ui, "Create Subclip", "Alt+B", false);
                    ui.separator();
                    if menu_row(ui, "Add Marker", "M", true) {
                        mc.engine.apply_action(Action::AddMarker);
                        ui.close_menu();
                    }
                    let _ = menu_row(ui, "Modify Marker...", "Shift+M", false);
                    let has_marker = !mc.snap.project.timeline.markers.is_empty();
                    if menu_row(ui, "Delete Marker", "Alt+M", has_marker) {
                        let playhead = mc.snap.project.timeline.playhead_frame;
                        let target_id = mc
                            .snap
                            .project
                            .timeline
                            .markers
                            .iter()
                            .min_by_key(|m| (m.frame - playhead).abs())
                            .map(|m| m.id);
                        if let Some(mid) = target_id {
                            mc.engine.delete_marker(mid);
                        }
                        ui.close_menu();
                    }
                    ui.separator();
                    let _ = menu_row(ui, "Add Flag", ">", false);
                    let _ = menu_row(ui, "Set Clip Color", ">", false);
                });

                // 7. View
                ui.menu_button("View", |ui| {
                    ui.set_min_width(220.0_f32);
                    let _ = menu_row(ui, "Bypass Color and Fusion", ">", false);
                    if menu_row(ui, "Source/Timeline Viewer", "Q", true) {
                        mc.engine.apply_action(Action::ToggleViewerFocus);
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_row(ui, "Zoom to Fit", "Shift+Z", true) {
                        mc.engine.apply_action(Action::ZoomToFit);
                        ui.close_menu();
                    }
                    let _ = menu_row(ui, "Safe Area", ">", false);
                    let _ = menu_row(ui, "Rulers", ">", false);
                    let _ = menu_row(ui, "Guides", ">", false);
                    ui.separator();
                    let _ = menu_row(ui, "Show File Names", "", true);
                    let _ = menu_row(ui, "Show Markers", ">", true);
                    let _ = menu_row(ui, "Show Flags", ">", true);
                });

                // 8. Playback
                ui.menu_button("Playback", |ui| {
                    ui.set_min_width(220.0_f32);
                    let _ = menu_row(ui, "Use Optimized Media if Available", "", true);
                    let _ = menu_row(ui, "Proxy Handling", ">", false);
                    let _ = menu_row(ui, "Timeline Playback Resolution", ">", false);
                    let _ = menu_row(ui, "Render Cache", ">", false);
                    ui.separator();
                    if menu_row(ui, "Play Reverse", "J", true) {
                        mc.engine.apply_action(Action::ShuttleReverse);
                        ui.close_menu();
                    }
                    if menu_row(ui, "Stop", "K", true) {
                        mc.engine.apply_action(Action::ShuttleStop);
                        ui.close_menu();
                    }
                    if menu_row(ui, "Play Forward", "L", true) {
                        mc.engine.apply_action(Action::ShuttleForward);
                        ui.close_menu();
                    }
                    if menu_row(ui, "Pause/Start Playback", "Space", true) {
                        mc.engine.apply_action(Action::TogglePlayPause);
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_row(ui, "Go to Start", "Home", true) {
                        mc.engine
                            .apply_action(Action::JumpBoundary { to_end: false });
                        ui.close_menu();
                    }
                    if menu_row(ui, "Go to End", "End", true) {
                        mc.engine
                            .apply_action(Action::JumpBoundary { to_end: true });
                        ui.close_menu();
                    }
                    let is_loop = mc.engine.is_looping();
                    if menu_row(
                        ui,
                        if is_loop {
                            "Loop/Unloop [ON]"
                        } else {
                            "Loop/Unloop [OFF]"
                        },
                        "Ctrl+/",
                        true,
                    ) {
                        mc.engine.set_loop(!is_loop);
                        ui.close_menu();
                    }
                });

                // 9. Compose
                ui.menu_button("Compose", |ui| {
                    ui.set_min_width(200.0_f32);
                    let _ = menu_row(ui, "Show Toolbar", "", true);
                    let _ = menu_row(ui, "Compose Settings...", "", false);
                    if menu_row(ui, "Reset Composition", "", true) {
                        *mc.fusion_graph = NodeGraph::fusion_default();
                        ui.close_menu();
                    }
                    let _ = menu_row(ui, "Macro Editor...", "", false);
                    let _ = menu_row(ui, "Import", ">", false);
                    let _ = menu_row(ui, "Render All Savers", "", false);
                });

                // 10. Color
                ui.menu_button("Color", |ui| {
                    ui.set_min_width(220.0_f32);
                    let _ = menu_row(ui, "Nodes", ">", true);
                    if menu_row(ui, "Reset Selected Grade", "", has_clip) {
                        mc.engine.update_selected_grade(ColorGrade::default());
                        ui.close_menu();
                    }
                    if menu_row(ui, "Reset Node Graph", "", true) {
                        *mc.color_graph = NodeGraph::color_default();
                        ui.close_menu();
                    }
                    ui.separator();
                    let _ = menu_row(ui, "Stills", ">", false);
                    let _ = menu_row(ui, "Apply Grade", "", false);
                    let _ = menu_row(ui, "Append Node Graph", "", false);
                    ui.separator();
                    let _ = menu_row(ui, "Auto Color", "Alt+Shift+C", false);
                    let _ = menu_row(ui, "Printer Light Hotkeys", "Ctrl+Alt+`", false);
                });

                // 11. Audio
                ui.menu_button("Audio", |ui| {
                    ui.set_min_width(220.0_f32);
                    let _ = menu_row(ui, "Bus Format...", "", false);
                    let _ = menu_row(ui, "Bus Assign...", "", false);
                    let _ = menu_row(ui, "Presets Library...", "", false);
                    let _ = menu_row(ui, "Link Group...", "", false);
                    let _ = menu_row(ui, "VCA Assign...", "", false);
                    let _ = menu_row(ui, "Patch Input/Output...", "", false);
                    ui.separator();
                    let _ = menu_row(ui, "Monitoring", ">", true);
                    let _ = menu_row(ui, "Exclusive Solo", "", true);
                    let _ = menu_row(ui, "Automation", ">", false);
                    let _ = menu_row(ui, "Show Clip Gain Line", "", true);
                });

                // 12. Workspace
                ui.menu_button("Workspace", |ui| {
                    ui.set_min_width(220.0_f32);
                    ui.menu_button("Switch to Page", |ui| {
                        for page in Page::ALL {
                            if ui
                                .button(format!("{}    {}", page.label(), page.shortcut_hint()))
                                .clicked()
                            {
                                mc.engine.apply_action(Action::SwitchPage { page });
                                ui.close_menu();
                            }
                        }
                    });
                    ui.separator();
                    if menu_row(ui, "Toggle Media Pool", "", true) {
                        *mc.show_media_pool = !*mc.show_media_pool;
                        ui.close_menu();
                    }
                    if menu_row(ui, "Toggle Inspector", "", true) {
                        *mc.show_inspector = !*mc.show_inspector;
                        ui.close_menu();
                    }
                    if menu_row(ui, "Reset UI Layout", "", true) {
                        *mc.show_media_pool = true;
                        *mc.show_inspector = true;
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_row(ui, "Video Scopes", ">", true) {
                        mc.engine
                            .apply_action(Action::SwitchPage { page: Page::Color });
                        ui.close_menu();
                    }
                    let _ = menu_row(ui, "Console", "F6", false);
                    let _ = menu_row(ui, "Scripts", ">", false);
                });

                // 13. Help
                ui.menu_button("Help", |ui| {
                    if menu_row(ui, "Keyboard Shortcuts", "?", true) {
                        *mc.show_shortcuts = true;
                        ui.close_menu();
                    }
                    if menu_row(ui, "Report Bug / Issue...", "", true) {
                        *mc.show_report = true;
                        ui.close_menu();
                    }
                });

                // Far-right capsule Report button (opens GitHub issue reporter modal)
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn_size = egui::vec2(66.0_f32, 18.0_f32);
                    let (r, resp) = ui.allocate_exact_size(btn_size, egui::Sense::click());
                    let p = ui.painter_at(r);
                    let fill = if *mc.show_report || resp.hovered() {
                        Color32::from_rgb(56, 32, 34)
                    } else {
                        Color32::from_rgb(36, 26, 28)
                    };
                    let stroke_col = if *mc.show_report || resp.hovered() {
                        theme::ACCENT_RED
                    } else {
                        Color32::from_rgb(120, 66, 72)
                    };
                    p.rect_filled(r, egui::CornerRadius::same(9), fill);
                    p.rect_stroke(
                        r,
                        egui::CornerRadius::same(9),
                        Stroke::new(1.0_f32, stroke_col),
                        egui::StrokeKind::Inside,
                    );
                    p.circle_filled(
                        egui::pos2(r.left() + 10.0_f32, r.center().y),
                        2.8_f32,
                        theme::ACCENT_RED,
                    );
                    p.text(
                        egui::pos2(r.left() + 18.0_f32, r.center().y),
                        egui::Align2::LEFT_CENTER,
                        "Report",
                        egui::FontId::proportional(10.5_f32),
                        Color32::WHITE,
                    );
                    if resp
                        .on_hover_text("Report a bug, crash, or feedback to GitHub Issues")
                        .clicked()
                    {
                        *mc.show_report = true;
                    }

                    // Global active-version badge shown in every workspace.
                    let badge_text = mc.snap.project.active_version_badge();
                    let badge_w = (badge_text.chars().count() as f32 * 6.3_f32 + 22.0_f32)
                        .clamp(92.0_f32, 190.0_f32);
                    let (br, bresp) =
                        ui.allocate_exact_size(egui::vec2(badge_w, 18.0_f32), egui::Sense::click());
                    let bp = ui.painter_at(br);
                    let bfill = if bresp.hovered() {
                        Color32::from_rgb(28, 44, 52)
                    } else {
                        Color32::from_rgb(24, 34, 40)
                    };
                    let bstroke = if bresp.hovered() {
                        theme::ACCENT_CYAN
                    } else {
                        Color32::from_rgb(54, 92, 108)
                    };
                    bp.rect_filled(br, egui::CornerRadius::same(9), bfill);
                    bp.rect_stroke(
                        br,
                        egui::CornerRadius::same(9),
                        Stroke::new(1.0_f32, bstroke),
                        egui::StrokeKind::Inside,
                    );
                    bp.circle_filled(
                        egui::pos2(br.left() + 9.0_f32, br.center().y),
                        2.6_f32,
                        theme::ACCENT_CYAN,
                    );
                    bp.text(
                        egui::pos2(br.left() + 16.0_f32, br.center().y),
                        egui::Align2::LEFT_CENTER,
                        &badge_text,
                        egui::FontId::monospace(9.5_f32),
                        theme::TEXT_PRIMARY,
                    );
                    if bresp
                        .on_hover_text(
                            "Active version across all workspaces - click to open Versions",
                        )
                        .clicked()
                    {
                        mc.engine.apply_action(Action::SwitchPage {
                            page: Page::Plugins,
                        });
                        *mc.show_branch_page = true;
                        ui.close_menu();
                    }
                });
            });
        });
}
