mod branch_page;
mod color_page;
mod cut_page;
mod deliver_page;
mod edit_page;
mod fairlight_page;
mod fusion_page;
mod icons;
mod media_page;
mod menus;
mod nodes;
mod pixel_lab;
mod preview;
mod project_manager;
mod theme;
mod versions;

use eframe::egui::{self, Color32, Pos2, Stroke, Vec2};
use nle_core::{
    Action, EditorEngine, EditorSnapshot, KeyEvent, Page, resolve_shortcut, shortcut_catalog,
};
use std::process::ExitCode;
use std::time::{Duration, Instant};

fn main() -> ExitCode {
    let engine = match EditorEngine::new_empty() {
        Ok(e) => e,
        Err(err) => {
            eprintln!("failed to start editor engine: {err}");
            return ExitCode::FAILURE;
        }
    };

    let icon = egui::IconData {
        rgba: include_bytes!("../assets/app_icon.rgba").to_vec(),
        width: 128,
        height: 128,
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("PrismLab")
            .with_icon(icon)
            .with_inner_size([1360.0_f32, 840.0_f32])
            .with_min_inner_size([960.0_f32, 620.0_f32]),
        ..Default::default()
    };

    let res = eframe::run_native(
        "PrismLab",
        options,
        Box::new(move |cc| {
            theme::install_studio_fonts(&cc.egui_ctx);
            cc.egui_ctx.set_style(theme::studio_style());
            let initial_snapshot = engine.snapshot();
            let version_book = versions::VersionBook::from_snapshot(&initial_snapshot);
            Ok(Box::new(StudioApp {
                engine,
                show_shortcuts: false,
                show_settings: false,
                show_media_pool: true,
                show_inspector: true,
                media_state: media_page::MediaPageState::new(),
                cut_state: cut_page::CutPageState::new(),
                edit_state: edit_page::EditPageState::new(),
                fusion_state: fusion_page::FusionPageState::new(),
                color_state: color_page::ColorPageState::new(),
                fairlight_state: fairlight_page::FairlightPageState::new(),
                deliver_state: deliver_page::DeliverPageState::new(),
                pixel_lab_state: pixel_lab::PixelLabState::new(),
                branch_state: branch_page::BranchPageState::new(),
                version_book,
                show_branch_page: false,
                pm_state: project_manager::ProjectManagerState::load(),
                fusion_graph: nodes::NodeGraph::fusion_default(),
                color_graph: nodes::NodeGraph::color_default(),
                last_playback_tick: Instant::now(),
                last_autosave: Instant::now(),
                report_state: ReportState::default(),
                update_state: UpdateState::spawn_check(),
            }))
        }),
    );

    if let Err(err) = res {
        eprintln!("desktop runtime error: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

struct StudioApp {
    engine: EditorEngine,
    show_shortcuts: bool,
    show_settings: bool,
    show_media_pool: bool,
    show_inspector: bool,
    media_state: media_page::MediaPageState,
    cut_state: cut_page::CutPageState,
    edit_state: edit_page::EditPageState,
    fusion_state: fusion_page::FusionPageState,
    color_state: color_page::ColorPageState,
    fairlight_state: fairlight_page::FairlightPageState,
    deliver_state: deliver_page::DeliverPageState,
    pixel_lab_state: pixel_lab::PixelLabState,
    branch_state: branch_page::BranchPageState,
    version_book: versions::VersionBook,
    show_branch_page: bool,
    pm_state: project_manager::ProjectManagerState,
    fusion_graph: nodes::NodeGraph,
    color_graph: nodes::NodeGraph,
    last_playback_tick: Instant,
    last_autosave: Instant,
    report_state: ReportState,
    update_state: UpdateState,
}

struct UpdateInfo {
    version: String,
    notes: String,
    url: String,
}

struct UpdateState {
    open: bool,
    info: Option<UpdateInfo>,
    status: String,
    rx: Option<std::sync::mpsc::Receiver<Option<UpdateInfo>>>,
}

impl UpdateState {
    fn spawn_check() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let output = std::process::Command::new("curl")
                .args([
                    "-fsSL",
                    "--max-time",
                    "4",
                    "-H",
                    "Accept: application/vnd.github+json",
                    "https://api.github.com/repos/varunkumar898/PrismLab/releases/latest",
                ])
                .output();
            let parsed = output.ok().and_then(|out| {
                if !out.status.success() {
                    return None;
                }
                let json: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
                let tag = json.get("tag_name")?.as_str()?.trim_start_matches('v');
                let cur = env!("CARGO_PKG_VERSION");
                if tag.is_empty() || tag == cur {
                    return None;
                }
                let notes = json
                    .get("body")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("New improvements and bug fixes.")
                    .to_owned();
                let url = json
                    .get("html_url")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("https://github.com/varunkumar898/PrismLab/releases/latest")
                    .to_owned();
                Some(UpdateInfo {
                    version: tag.to_owned(),
                    notes,
                    url,
                })
            });
            let _ = tx.send(parsed);
        });
        Self {
            open: false,
            info: None,
            status: String::new(),
            rx: Some(rx),
        }
    }

    fn poll(&mut self) {
        if let Some(rx) = &self.rx
            && let Ok(result) = rx.try_recv()
        {
            self.rx = None;
            if let Some(info) = result {
                self.info = Some(info);
                self.open = true;
            }
        }
    }
}

#[derive(Default)]
struct ReportState {
    open: bool,
    kind: u8, // 0 = Bug, 1 = Crash, 2 = Feedback
    location: String,
    title: String,
    description: String,
    status: String,
}

fn url_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push_str(&format!("{b:02X}"));
        }
    }
    out
}

impl StudioApp {
    /// Imports files or folders dragged onto the window on a background thread (Task 1.3).
    /// On Edit or Cut, imported clips are also placed directly on the timeline.
    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let paths: Vec<std::path::PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if paths.is_empty() {
            return;
        }
        let append_to_timeline =
            matches!(self.engine.snapshot().active_page, Page::Edit | Page::Cut);
        if paths.len() == 1 && paths[0].is_dir() {
            self.engine
                .start_import_folder(&paths[0], append_to_timeline);
        } else {
            let mut expanded = Vec::new();
            for path in paths {
                if path.is_dir() {
                    if let Ok(entries) = std::fs::read_dir(&path) {
                        for entry in entries.flatten() {
                            let p = entry.path();
                            if p.is_file() {
                                expanded.push(p);
                            }
                        }
                    }
                } else {
                    expanded.push(path);
                }
            }
            self.engine.start_import_paths(expanded, append_to_timeline);
        }
        self.media_state.status_msg = self.engine.snapshot().last_status;
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let typing_in_field = ctx.wants_keyboard_input();
        let mut events = Vec::new();
        ctx.input(|input| {
            for evt in &input.events {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } = evt
                {
                    let ctrl = modifiers.ctrl || modifiers.command;
                    if typing_in_field {
                        // Do not hijack bare keys or text-editing shortcuts while a TextEdit has focus.
                        let allow_while_typing = ctrl
                            && !modifiers.alt
                            && !modifiers.shift
                            && matches!(*key, egui::Key::S | egui::Key::N);
                        if !allow_while_typing {
                            continue;
                        }
                    }
                    if *key == egui::Key::Escape {
                        self.engine.apply_action(Action::SelectTool {
                            tool: nle_core::Tool::Select,
                        });
                        continue;
                    }
                    if *key == egui::Key::Slash && modifiers.shift {
                        self.show_shortcuts = !self.show_shortcuts;
                        continue;
                    }
                    if *key == egui::Key::Num0 && modifiers.shift {
                        self.pm_state.open = !self.pm_state.open;
                        continue;
                    }
                    if ctrl && !modifiers.alt && !modifiers.shift && *key == egui::Key::N {
                        self.engine.create_timeline(None);
                        continue;
                    }
                    if ctrl && !modifiers.alt && !modifiers.shift && *key == egui::Key::Slash {
                        let on = self.engine.is_looping();
                        self.engine.set_loop(!on);
                        continue;
                    }
                    if ctrl && !modifiers.alt && !modifiers.shift && *key == egui::Key::S {
                        let snap = self.engine.snapshot();
                        let target = self
                            .engine
                            .current_project_path()
                            .map(std::path::Path::to_path_buf)
                            .unwrap_or_else(|| {
                                let stem =
                                    nle_core::paths::sanitize_filename_stem(&snap.project.name);
                                nle_core::paths::projects_dir().join(format!("{stem}.plp.json"))
                            });
                        let _ = self.engine.save_project_atomic(&target);
                        continue;
                    }
                    if ctrl && !modifiers.alt && !modifiers.shift && *key == egui::Key::Z {
                        self.engine.apply_action(Action::Undo);
                        continue;
                    }
                    if ctrl
                        && !modifiers.alt
                        && ((*key == egui::Key::Y && !modifiers.shift)
                            || (*key == egui::Key::Z && modifiers.shift))
                    {
                        self.engine.apply_action(Action::Redo);
                        continue;
                    }
                    if ctrl && !modifiers.alt && !modifiers.shift && *key == egui::Key::C {
                        let _ = self.engine.copy_selected_clip();
                        continue;
                    }
                    if ctrl && !modifiers.alt && !modifiers.shift && *key == egui::Key::V {
                        let _ = self.engine.paste_clip_at_playhead();
                        continue;
                    }
                    if ctrl && !modifiers.alt && *key == egui::Key::X {
                        let _ = self.engine.copy_selected_clip();
                        self.engine.apply_action(Action::DeleteClip {
                            ripple: modifiers.shift,
                        });
                        continue;
                    }
                    if ctrl && !modifiers.alt && !modifiers.shift && *key == egui::Key::T {
                        let ph = self.engine.snapshot().project.timeline.playhead_frame;
                        self.engine.add_transition(1, ph, "Cross Dissolve", 12);
                        continue;
                    }
                    if ctrl && modifiers.shift && !modifiers.alt && *key == egui::Key::L {
                        let on = self.engine.is_linked_selection();
                        self.engine.set_linked_selection(!on);
                        continue;
                    }
                    if !ctrl && !modifiers.alt && !modifiers.shift && *key == egui::Key::N {
                        let on = self.engine.is_snapping();
                        self.engine.set_snapping(!on);
                        continue;
                    }
                    if !ctrl && modifiers.alt && !modifiers.shift && *key == egui::Key::M {
                        let snap = self.engine.snapshot();
                        let ph = snap.project.timeline.playhead_frame;
                        if let Some(mid) = snap
                            .project
                            .timeline
                            .markers
                            .iter()
                            .min_by_key(|m| (m.frame - ph).abs())
                            .map(|m| m.id)
                        {
                            self.engine.delete_marker(mid);
                        }
                        continue;
                    }
                    if !ctrl && !modifiers.alt && !modifiers.shift && *key == egui::Key::F9 {
                        let snap = self.engine.snapshot();
                        if let Some(a) = snap.project.media_pool.first() {
                            self.engine.insert_media_asset(
                                a.id,
                                1,
                                snap.project.timeline.playhead_frame,
                            );
                        }
                        continue;
                    }
                    if !ctrl && !modifiers.alt && !modifiers.shift && *key == egui::Key::F10 {
                        let snap = self.engine.snapshot();
                        if let Some(a) = snap.project.media_pool.first() {
                            self.engine.overwrite_media_asset(
                                a.id,
                                1,
                                snap.project.timeline.playhead_frame,
                            );
                        }
                        continue;
                    }
                    if !ctrl && !modifiers.alt && modifiers.shift && *key == egui::Key::F12 {
                        let snap = self.engine.snapshot();
                        if let Some(a) = snap.project.media_pool.first() {
                            self.engine.append_media_asset(a.id, 1, None);
                        }
                        continue;
                    }
                    if let Some(name) = map_egui_key(*key) {
                        events.push(KeyEvent {
                            key: name.to_owned(),
                            ctrl: modifiers.ctrl || modifiers.command,
                            shift: modifiers.shift,
                            alt: modifiers.alt,
                        });
                    }
                }
            }
        });

        for ke in events {
            if let Some(action) = resolve_shortcut(&ke) {
                self.engine.apply_action(action);
            }
        }
    }

    fn draw_top_bars(&mut self, ctx: &egui::Context, snap: &EditorSnapshot) {
        let mut mc = menus::MenuCtx {
            engine: &mut self.engine,
            snap,
            show_shortcuts: &mut self.show_shortcuts,
            show_media_pool: &mut self.show_media_pool,
            show_inspector: &mut self.show_inspector,
            show_project_manager: &mut self.pm_state.open,
            show_settings: &mut self.show_settings,
            show_report: &mut self.report_state.open,
            show_branch_page: &mut self.show_branch_page,
            fusion_graph: &mut self.fusion_graph,
            color_graph: &mut self.color_graph,
        };
        menus::draw_menu_bar(ctx, &mut mc);

        egui::TopBottomPanel::top("page_toolbar")
            .exact_height(32.0_f32)
            .frame(
                egui::Frame::NONE
                    .fill(theme::BG_HEADER)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::symmetric(10, 4)),
            )
            .show(ctx, |ui| match snap.active_page {
                Page::Media => media_page::draw_media_toolbar(ui, &mut self.media_state, snap),
                Page::Cut => {
                    cut_page::draw_cut_toolbar(ui, &mut self.engine, &mut self.cut_state, snap)
                }
                Page::Edit => {
                    edit_page::draw_edit_toolbar(ui, &mut self.edit_state, snap, &mut self.engine)
                }
                Page::Fusion => fusion_page::draw_fusion_toolbar(ui, &mut self.fusion_state, snap),
                Page::Color => color_page::draw_color_toolbar(ui, &mut self.color_state, snap),
                Page::Fairlight => {
                    fairlight_page::draw_fairlight_toolbar(ui, &mut self.fairlight_state, snap)
                }
                Page::Deliver => deliver_page::draw_deliver_toolbar(ui, snap),
                Page::Plugins => {
                    ui.horizontal_centered(|ui| {
                        ui.label(
                            egui::RichText::new("Pixel Lab")
                                .strong()
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.separator();
                        ui.label(
                            egui::RichText::new(format!(
                                "Version: {}",
                                snap.project.active_version_label
                            ))
                            .monospace()
                            .size(10.5_f32)
                            .color(theme::ACCENT_CYAN),
                        );
                        ui.separator();
                        if ui
                            .selectable_label(!self.show_branch_page, "Editor")
                            .clicked()
                        {
                            self.show_branch_page = false;
                        }
                        if ui
                            .selectable_label(self.show_branch_page, "Versions")
                            .clicked()
                        {
                            self.show_branch_page = true;
                        }
                    });
                }
            });
    }

    fn draw_page_bar(&mut self, ctx: &egui::Context, snap: &EditorSnapshot) {
        egui::TopBottomPanel::bottom("page_bar")
            .exact_height(36.0_f32)
            .frame(
                egui::Frame::NONE
                    .fill(theme::BG_HEADER)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::symmetric(8, 3)),
            )
            .show(ctx, |ui| {
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new("PrismLab")
                            .strong()
                            .size(11.0_f32)
                            .color(theme::TEXT_SECONDARY),
                    );
                    let total_w = ui.available_width();
                    let pad = ((total_w - 640.0_f32) * 0.5_f32).max(0.0_f32);
                    ui.add_space(pad);
                    for page in Page::ALL {
                        let active = snap.active_page == page;
                        let accent = match page {
                            Page::Media => theme::ACCENT_AMBER,
                            Page::Cut => theme::ACCENT_RED,
                            Page::Edit => Color32::from_rgb(190, 190, 198),
                            Page::Fusion => Color32::from_rgb(218, 128, 66),
                            Page::Color => Color32::from_rgb(208, 102, 124),
                            Page::Fairlight => theme::ACCENT_GREEN,
                            Page::Deliver => Color32::from_rgb(176, 176, 186),
                            Page::Plugins => Color32::from_rgb(122, 170, 232),
                        };
                        let tab_size = Vec2::new(76.0_f32, 26.0_f32);
                        let (tab_rect, resp) =
                            ui.allocate_exact_size(tab_size, egui::Sense::click());
                        let fill = if active {
                            theme::BG_TAB_ACTIVE
                        } else if resp.hovered() {
                            theme::BG_PANEL_RAISED
                        } else {
                            Color32::TRANSPARENT
                        };
                        ui.painter()
                            .rect_filled(tab_rect, egui::CornerRadius::ZERO, fill);
                        let fg = if active {
                            Color32::WHITE
                        } else {
                            theme::TEXT_SECONDARY
                        };
                        icons::draw_page_icon(
                            ui.painter(),
                            page,
                            Pos2::new(tab_rect.left() + 14.0_f32, tab_rect.center().y),
                            13.0_f32,
                            if active { accent } else { fg },
                        );
                        ui.painter().text(
                            Pos2::new(tab_rect.left() + 26.0_f32, tab_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            page.label(),
                            egui::FontId::proportional(11.0_f32),
                            fg,
                        );
                        if active {
                            ui.painter().line_segment(
                                [
                                    Pos2::new(tab_rect.left(), tab_rect.top()),
                                    Pos2::new(tab_rect.right(), tab_rect.top()),
                                ],
                                Stroke::new(2.5_f32, accent),
                            );
                        }
                        if resp
                            .on_hover_text(format!(
                                "{} Workspace ({})",
                                page.label(),
                                page.shortcut_hint()
                            ))
                            .clicked()
                        {
                            self.engine.apply_action(Action::SwitchPage { page });
                        }
                        ui.add_space(3.0_f32);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button("Settings")
                            .on_hover_text("Project Settings")
                            .clicked()
                        {
                            self.show_settings = !self.show_settings;
                        }
                        if ui
                            .small_button("Home")
                            .on_hover_text("Project Manager (Shift+0)")
                            .clicked()
                        {
                            self.pm_state.open = true;
                        }
                    });
                });
            });
    }

    fn draw_settings_modal(&mut self, ctx: &egui::Context, snap: &EditorSnapshot) {
        if !self.show_settings {
            return;
        }
        let mut open = self.show_settings;
        egui::Window::new("Project Settings")
            .open(&mut open)
            .resizable(true)
            .default_width(420.0_f32)
            .show(ctx, |ui| {
                egui::Grid::new("proj_settings_grid")
                    .num_columns(2)
                    .striped(true)
                    .show(ui, |ui| {
                        ui.strong("Project Name");
                        ui.label(&snap.project.name);
                        ui.end_row();
                        ui.strong("Status");
                        ui.label(if snap.dirty {
                            "Edited (unsaved changes)"
                        } else {
                            "Saved"
                        });
                        ui.end_row();
                        ui.strong("Frame Rate");
                        ui.label(format!("{} fps", snap.project.timeline.fps));
                        ui.end_row();
                        ui.strong("Tracks");
                        ui.label(format!("{}", snap.project.timeline.tracks.len()));
                        ui.end_row();
                        ui.strong("Media Pool Clips");
                        ui.label(format!("{}", snap.project.media_pool.len()));
                        ui.end_row();
                        ui.strong("Project File");
                        ui.label(self.engine.current_project_path().map_or_else(
                            || "Unsaved project".to_owned(),
                            |p| p.display().to_string(),
                        ));
                        ui.end_row();
                        ui.strong("Active LUT");
                        ui.label(self.engine.lut_name().unwrap_or("None"));
                        ui.end_row();
                        ui.strong("Working Space");
                        ui.label(format!("{:?}", self.engine.color_pipeline().working_space));
                        ui.end_row();
                        ui.strong("Loop Playback");
                        let mut looping = self.engine.is_looping();
                        if ui.checkbox(&mut looping, "Loop timeline").changed() {
                            self.engine.set_loop(looping);
                        }
                        ui.end_row();
                    });
            });
        self.show_settings = open;
    }

    fn handle_trackpad_zoom(
        &mut self,
        ctx: &egui::Context,
        active_page: Page,
        prev_cut_zoom: f32,
        prev_edit_zoom: f32,
        prev_pixel_zoom: f32,
    ) {
        if self.pm_state.open || self.show_shortcuts || self.show_settings {
            return;
        }
        let zoom_delta = ctx.input(egui::InputState::zoom_delta);
        if !zoom_delta.is_finite() || (zoom_delta - 1.0_f32).abs() <= 1e-4_f32 {
            return;
        }
        match active_page {
            // Skip if the active page already handled zoom this frame.
            Page::Cut if (self.cut_state.timeline_zoom - prev_cut_zoom).abs() <= 1e-6_f32 => {
                self.cut_state.timeline_zoom =
                    (self.cut_state.timeline_zoom * zoom_delta).clamp(0.4_f32, 4.0_f32);
            }
            Page::Edit if (self.edit_state.timeline_zoom - prev_edit_zoom).abs() <= 1e-6_f32 => {
                self.edit_state.timeline_zoom =
                    (self.edit_state.timeline_zoom * zoom_delta).clamp(1.0_f32, 16.0_f32);
            }
            Page::Plugins
                if (self.pixel_lab_state.timeline_zoom - prev_pixel_zoom).abs() <= 1e-6_f32 =>
            {
                let snap = self.engine.snapshot();
                let tl = &snap.project.timeline;
                let base = tl.total_duration_frames().max(24) as f32;
                let old_vis =
                    (base / self.pixel_lab_state.timeline_zoom.max(0.25_f32)).max(12.0_f32);
                let ph = tl.playhead_frame as f32;
                let ratio = ((ph - self.pixel_lab_state.timeline_scroll_frames) / old_vis)
                    .clamp(0.0_f32, 1.0_f32);
                self.pixel_lab_state.timeline_zoom =
                    (self.pixel_lab_state.timeline_zoom * zoom_delta).clamp(0.5_f32, 12.0_f32);
                let new_vis =
                    (base / self.pixel_lab_state.timeline_zoom.max(0.25_f32)).max(12.0_f32);
                let max_scroll = (base - new_vis).max(0.0_f32);
                self.pixel_lab_state.timeline_scroll_frames =
                    (ph - ratio * new_vis).clamp(0.0_f32, max_scroll);
            }
            _ => {}
        }
    }

    fn draw_update_modal(&mut self, ctx: &egui::Context) {
        if !self.update_state.open {
            return;
        }
        let Some(info) = self.update_state.info.as_ref() else {
            self.update_state.open = false;
            return;
        };
        let mut open = self.update_state.open;
        let screen = ctx.screen_rect().size();
        let modal_w = (screen.x * 0.35_f32).clamp(300.0_f32, 480.0_f32);
        let modal_h = (screen.y * 0.35_f32).clamp(210.0_f32, 340.0_f32);
        let mut open_url: Option<String> = None;
        let mut dismiss = false;
        egui::Window::new(format!("Update Available — v{}", info.version))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .fixed_size(egui::Vec2::new(modal_w, modal_h))
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "Current: v{}  →  New: v{}",
                        env!("CARGO_PKG_VERSION"),
                        info.version
                    ))
                    .monospace()
                    .size(10.5_f32)
                    .color(theme::ACCENT_CYAN),
                );
                ui.add_space(6.0_f32);
                ui.label(egui::RichText::new("What's updated / added:").strong());
                egui::ScrollArea::vertical()
                    .max_height((modal_h - 115.0_f32).max(70.0_f32))
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(&info.notes)
                                .size(10.5_f32)
                                .color(theme::TEXT_SECONDARY),
                        );
                    });
                ui.add_space(8.0_f32);
                ui.horizontal(|ui| {
                    if ui
                        .button(
                            egui::RichText::new("Update Now")
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .clicked()
                    {
                        open_url = Some(info.url.clone());
                    }
                    if ui.button("Not Now").clicked() {
                        dismiss = true;
                    }
                });
                if !self.update_state.status.is_empty() {
                    ui.label(
                        egui::RichText::new(&self.update_state.status)
                            .size(9.5_f32)
                            .color(theme::ACCENT_GREEN),
                    );
                }
            });
        if let Some(url) = open_url {
            ctx.open_url(egui::OpenUrl::new_tab(url));
            self.update_state.status = "Opened release page in browser.".to_owned();
        }
        if dismiss {
            open = false;
        }
        self.update_state.open = open;
    }

    fn draw_report_modal(&mut self, ctx: &egui::Context, snap: &EditorSnapshot) {
        if !self.report_state.open {
            return;
        }
        if self.report_state.location.is_empty() {
            self.report_state.location = snap.active_page.label().to_owned();
        }
        let mut open = self.report_state.open;
        let screen = ctx.screen_rect().size();
        let modal_w = (screen.x * 0.45_f32).clamp(360.0_f32, 640.0_f32);
        let modal_h = (screen.y * 0.35_f32).clamp(240.0_f32, 380.0_f32);
        egui::Window::new("Report Issue / Feedback")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .fixed_size(egui::Vec2::new(modal_w, modal_h))
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new("Submit bugs, crashes, or feedback straight to GitHub Issues.")
                        .size(11.0_f32)
                        .color(theme::TEXT_SECONDARY),
                );
                ui.add_space(6.0_f32);

                ui.horizontal(|ui| {
                    ui.label("Type:");
                    for (idx, lbl, col) in [
                        (0_u8, "Bug", theme::ACCENT_AMBER),
                        (1_u8, "Crash", theme::ACCENT_RED),
                        (2_u8, "Feedback", theme::ACCENT_CYAN),
                    ] {
                        let sel = self.report_state.kind == idx;
                        if ui
                            .selectable_label(
                                sel,
                                egui::RichText::new(lbl).color(if sel {
                                    col
                                } else {
                                    theme::TEXT_PRIMARY
                                }),
                            )
                            .clicked()
                        {
                            self.report_state.kind = idx;
                        }
                    }
                });

                ui.add_space(4.0_f32);
                ui.horizontal(|ui| {
                    ui.label("Where:");
                    let areas = [
                        "Media",
                        "Cut",
                        "Edit",
                        "Compose",
                        "Color",
                        "Audio",
                        "Export",
                        "Pixel Lab",
                        "Project Manager",
                        "Playback / Audio Engine",
                        "Other",
                    ];
                    egui::ComboBox::from_id_salt("report_area_combo")
                        .selected_text(self.report_state.location.as_str())
                        .show_ui(ui, |ui| {
                            for area in areas {
                                ui.selectable_value(
                                    &mut self.report_state.location,
                                    area.to_owned(),
                                    area,
                                );
                            }
                        });
                });

                ui.add_space(4.0_f32);
                ui.label("Summary:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.report_state.title)
                        .hint_text("Short summary of the issue...")
                        .desired_width(f32::INFINITY),
                );

                ui.add_space(4.0_f32);
                ui.label("Description (steps to reproduce, expected vs actual):");
                ui.add(
                    egui::TextEdit::multiline(&mut self.report_state.description)
                        .hint_text("Describe what happened and how to reproduce it...")
                        .desired_rows(5)
                        .desired_width(f32::INFINITY),
                );

                let (kind_tag, gh_label) = match self.report_state.kind {
                    1 => ("Crash", "crash,bug"),
                    2 => ("Feedback", "enhancement"),
                    _ => ("Bug", "bug"),
                };
                let diag = format!(
                    "PrismLab v{} | {} ({}) | Page: {} | Timeline: {} fps, {} tracks, {} clips",
                    env!("CARGO_PKG_VERSION"),
                    std::env::consts::OS,
                    std::env::consts::ARCH,
                    snap.active_page.label(),
                    snap.project.timeline.fps,
                    snap.project.timeline.tracks.len(),
                    snap.project
                        .timeline
                        .tracks
                        .iter()
                        .map(|t| t.clips.len())
                        .sum::<usize>(),
                );
                ui.add_space(4.0_f32);
                ui.label(
                    egui::RichText::new(format!("Diagnostics: {diag}"))
                        .monospace()
                        .size(9.5_f32)
                        .color(theme::TEXT_MUTED),
                );

                ui.add_space(8.0_f32);
                let issue_title = format!(
                    "[{kind_tag}][{}] {}",
                    self.report_state.location,
                    if self.report_state.title.trim().is_empty() {
                        "Issue report"
                    } else {
                        self.report_state.title.trim()
                    }
                );
                let issue_body = format!(
                    "### Type\n{kind_tag}\n\n### Where\n{}\n\n### Description\n{}\n\n### System Info\n`{diag}`\n",
                    self.report_state.location,
                    if self.report_state.description.trim().is_empty() {
                        "(no description provided)"
                    } else {
                        self.report_state.description.trim()
                    }
                );

                ui.horizontal(|ui| {
                    if ui
                        .button(
                            egui::RichText::new("Submit to GitHub Issues")
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .clicked()
                    {
                        let url = format!(
                            "https://github.com/varunkumar898/PrismLab/issues/new?title={}&labels={}&body={}",
                            url_encode_component(&issue_title),
                            url_encode_component(gh_label),
                            url_encode_component(&issue_body),
                        );
                        ctx.open_url(egui::OpenUrl::new_tab(url));
                        self.report_state.status =
                            "Opened pre-filled GitHub issue in your browser.".to_owned();
                    }
                    if ui.button("Copy Report").clicked() {
                        ctx.copy_text(format!("# {issue_title}\n\n{issue_body}"));
                        self.report_state.status = "Copied report to clipboard.".to_owned();
                    }
                });
                if !self.report_state.status.is_empty() {
                    ui.add_space(4.0_f32);
                    ui.label(
                        egui::RichText::new(&self.report_state.status)
                            .size(10.0_f32)
                            .color(theme::ACCENT_GREEN),
                    );
                }
            });
        self.report_state.open = open;
    }

    fn draw_shortcut_modal(&mut self, ctx: &egui::Context) {
        if !self.show_shortcuts {
            return;
        }
        let mut open = self.show_shortcuts;
        egui::Window::new("Keyboard Shortcuts")
            .open(&mut open)
            .resizable(true)
            .default_width(480.0_f32)
            .show(ctx, |ui| {
                egui::Grid::new("sc_grid").striped(true).show(ui, |ui| {
                    ui.strong("Key");
                    ui.strong("Action");
                    ui.strong("Group");
                    ui.end_row();
                    for doc in shortcut_catalog() {
                        ui.label(
                            egui::RichText::new(doc.binding)
                                .monospace()
                                .color(theme::ACCENT_AMBER),
                        );
                        ui.label(doc.action);
                        ui.label(egui::RichText::new(doc.category).color(theme::TEXT_MUTED));
                        ui.end_row();
                    }
                });
            });
        self.show_shortcuts = open;
    }
}

impl eframe::App for StudioApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_shortcuts(ctx);
        self.handle_dropped_files(ctx);
        if self.engine.poll_import() || self.engine.is_importing() {
            self.media_state.status_msg = self.engine.snapshot().last_status;
        }
        let thumbs_ready = self.engine.poll_thumbnails();
        if self.engine.is_importing() || self.engine.has_pending_thumbnails() || thumbs_ready > 0 {
            ctx.request_repaint_after(Duration::from_millis(32));
        }

        let now = Instant::now();
        let elapsed = now.saturating_duration_since(self.last_playback_tick);
        self.last_playback_tick = now;
        if self.engine.is_dirty()
            && now.saturating_duration_since(self.last_autosave) >= Duration::from_secs(30)
        {
            self.last_autosave = now;
            let _ = self.engine.autosave_to(&nle_core::paths::autosave_dir());
        }
        let snap_before = self.engine.snapshot();
        if snap_before.playing {
            // Zoom-sensitive precision playback: slowing down smoothly when zoomed in
            // on Cut/Edit makes tracking and frame-accurate cutting effortless.
            let active_zoom = match snap_before.active_page {
                Page::Cut => self.cut_state.timeline_zoom,
                Page::Edit => self.edit_state.timeline_zoom,
                Page::Plugins => self.pixel_lab_state.timeline_zoom,
                _ => 1.0_f32,
            };
            let zoom_factor = active_zoom.max(1.0_f32).sqrt().clamp(1.0_f32, 4.0_f32);
            let scaled_elapsed = elapsed.div_f32(zoom_factor);
            self.engine.poll_playback(scaled_elapsed);
            ctx.request_repaint_after(Duration::from_millis(16));
        }

        let snap = self.engine.snapshot();
        self.draw_top_bars(ctx, &snap);
        self.draw_page_bar(ctx, &snap);

        let prev_cut_zoom = self.cut_state.timeline_zoom;
        let prev_edit_zoom = self.edit_state.timeline_zoom;
        let prev_pixel_zoom = self.pixel_lab_state.timeline_zoom;

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(theme::BG_CANVAS)
                    .inner_margin(egui::Margin::same(6)),
            )
            .show(ctx, |ui| match snap.active_page {
                Page::Media => {
                    media_page::draw_media_page(ui, &mut self.engine, &snap, &mut self.media_state);
                }
                Page::Cut => {
                    cut_page::draw_cut_page(ui, &mut self.engine, &snap, &mut self.cut_state);
                }
                Page::Edit => {
                    edit_page::draw_edit_page(ui, &mut self.engine, &snap, &mut self.edit_state);
                }
                Page::Fusion => {
                    fusion_page::draw_fusion_page(
                        ui,
                        &mut self.engine,
                        &snap,
                        &mut self.fusion_graph,
                        &mut self.fusion_state,
                    );
                }
                Page::Color => {
                    color_page::draw_color_page(
                        ui,
                        &mut self.engine,
                        &snap,
                        &mut self.color_graph,
                        &mut self.color_state,
                    );
                }
                Page::Fairlight => {
                    fairlight_page::draw_fairlight_page(
                        ui,
                        &mut self.engine,
                        &snap,
                        &mut self.fairlight_state,
                    );
                }
                Page::Deliver => {
                    deliver_page::draw_deliver_page(
                        ui,
                        &mut self.engine,
                        &snap,
                        &mut self.deliver_state,
                    );
                }
                Page::Plugins => {
                    if self.show_branch_page {
                        if let Some(action) = branch_page::draw_branch_page(
                            ui,
                            &mut self.engine,
                            &mut self.branch_state,
                            &snap,
                            &self.version_book,
                        ) {
                            match action {
                                branch_page::BranchAction::OpenVersion(id) => {
                                    self.version_book.switch_to(&mut self.engine, &id);
                                    self.branch_state.status_message =
                                        self.version_book.status.clone();
                                    self.show_branch_page = false;
                                }
                                branch_page::BranchAction::StartNewVersion(id) => {
                                    self.version_book.create_from(
                                        &mut self.engine,
                                        Some(&id),
                                        None,
                                    );
                                    self.branch_state.status_message =
                                        self.version_book.status.clone();
                                    self.show_branch_page = false;
                                }
                                branch_page::BranchAction::MergeInto {
                                    source_id,
                                    target_id,
                                } => {
                                    if let Err(err) = self.version_book.merge_into(
                                        &mut self.engine,
                                        &source_id,
                                        &target_id,
                                    ) {
                                        self.branch_state.status_message = err;
                                    } else {
                                        self.branch_state.status_message =
                                            self.version_book.status.clone();
                                    }
                                }
                                branch_page::BranchAction::CopySummary(summary) => {
                                    ui.ctx().copy_text(summary);
                                }
                            }
                        }
                    } else {
                        pixel_lab::draw_pixel_lab_page(
                            ui,
                            &mut self.engine,
                            &snap,
                            &mut self.pixel_lab_state,
                            &mut self.version_book,
                        );
                    }
                }
            });

        self.handle_trackpad_zoom(
            ctx,
            snap.active_page,
            prev_cut_zoom,
            prev_edit_zoom,
            prev_pixel_zoom,
        );

        self.version_book.draw_conflict_modal(ctx, &mut self.engine);
        self.update_state.poll();
        self.draw_shortcut_modal(ctx);
        self.draw_settings_modal(ctx, &snap);
        self.draw_report_modal(ctx, &snap);
        self.draw_update_modal(ctx);

        if let Some(project_manager::PmAction::OpenProject(entry)) =
            project_manager::draw_project_manager(ctx, &mut self.pm_state)
        {
            let path = std::path::PathBuf::from(&entry.path);
            if path.is_file() {
                if let Err(err) = self.engine.load_project_from_file(&path) {
                    // Keep the current in-memory project and never overwrite the failed file on disk.
                    self.pm_state.open = true;
                    self.media_state.status_msg =
                        format!("Failed to open {}: {err}", path.display());
                }
            } else if let Ok(mut fresh) = EditorEngine::new_empty_named(&entry.name) {
                let _ = fresh.save_project_atomic(&path);
                self.engine = fresh;
            }
            self.version_book = versions::VersionBook::from_snapshot(&self.engine.snapshot());
            self.branch_state = branch_page::BranchPageState::new();
            self.show_branch_page = false;
        }
    }
}

fn map_egui_key(key: egui::Key) -> Option<&'static str> {
    match key {
        egui::Key::Space => Some("space"),
        egui::Key::A => Some("a"),
        egui::Key::B => Some("b"),
        egui::Key::I => Some("i"),
        egui::Key::J => Some("j"),
        egui::Key::K => Some("k"),
        egui::Key::L => Some("l"),
        egui::Key::M => Some("m"),
        egui::Key::O => Some("o"),
        egui::Key::Q => Some("q"),
        egui::Key::X => Some("x"),
        egui::Key::Y => Some("y"),
        egui::Key::Z => Some("z"),
        egui::Key::Num2 => Some("2"),
        egui::Key::Num3 => Some("3"),
        egui::Key::Num4 => Some("4"),
        egui::Key::Num5 => Some("5"),
        egui::Key::Num6 => Some("6"),
        egui::Key::Num7 => Some("7"),
        egui::Key::Num8 => Some("8"),
        egui::Key::Num9 => Some("9"),
        egui::Key::ArrowLeft => Some("arrowleft"),
        egui::Key::ArrowRight => Some("arrowright"),
        egui::Key::ArrowUp => Some("arrowup"),
        egui::Key::ArrowDown => Some("arrowdown"),
        egui::Key::Home => Some("home"),
        egui::Key::End => Some("end"),
        egui::Key::Delete => Some("delete"),
        egui::Key::Backspace => Some("backspace"),
        _ => None,
    }
}
