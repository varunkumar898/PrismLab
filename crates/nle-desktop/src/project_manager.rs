use crate::theme;
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PmLibraryTab {
    Local,
    Network,
    Cloud,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudProviderKind {
    LocalFolder,
    GoogleDrive,
    OneDrive,
    S3Compatible,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectEntry {
    pub name: String,
    pub path: String,
    pub fps: u32,
    pub resolution: String,
}

#[derive(Debug)]
pub struct ProjectManagerState {
    pub open: bool,
    pub library_tab: PmLibraryTab,
    pub grid_view: bool,
    pub card_zoom: f32,
    pub new_name: String,
    pub creating_new: bool,
    pub search: String,
    pub projects: Vec<ProjectEntry>,
    pub selected_idx: Option<usize>,
    pub index_path: PathBuf,
    // Network collaboration fields (shown directly on intro page)
    pub network_url: String,
    pub network_token: String,
    pub network_user: String,
    pub network_status: String,
    // Cloud storage fields (shown directly on intro page)
    pub cloud_provider: CloudProviderKind,
    pub cloud_folder: String,
    pub cloud_endpoint: String,
    pub cloud_bucket: String,
    pub cloud_status: String,
    pub cloud_projects: Vec<ProjectEntry>,
}

impl ProjectManagerState {
    pub fn load() -> Self {
        let index_path = nle_core::paths::project_index_path();
        let projects: Vec<ProjectEntry> = std::fs::read_to_string(&index_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        Self {
            open: true,
            library_tab: PmLibraryTab::Local,
            grid_view: true,
            card_zoom: 1.0_f32,
            new_name: String::new(),
            creating_new: false,
            search: String::new(),
            projects,
            selected_idx: None,
            index_path,
            network_url: "https://localhost:8443".to_owned(),
            network_token: String::new(),
            network_user: "Editor 1".to_owned(),
            network_status: "Disconnected — enter a host URL and token to connect.".to_owned(),
            cloud_provider: CloudProviderKind::LocalFolder,
            cloud_folder: nle_core::paths::projects_dir().to_string_lossy().into_owned(),
            cloud_endpoint: String::new(),
            cloud_bucket: String::new(),
            cloud_status: "Select a provider to browse or sync projects.".to_owned(),
            cloud_projects: Vec::new(),
        }
    }

    pub fn scan_cloud_folder(&mut self) {
        let dir = PathBuf::from(self.cloud_folder.trim().trim_matches('"'));
        if !dir.is_dir() {
            self.cloud_projects.clear();
            self.cloud_status = format!("Folder not found: {}", dir.display());
            return;
        }
        let mut found = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file()
                    && p.extension().and_then(|e| e.to_str()) == Some("json")
                {
                    let name = p
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Project")
                        .trim_end_matches(".plp")
                        .to_owned();
                    found.push(ProjectEntry {
                        name,
                        path: p.to_string_lossy().into_owned(),
                        fps: 24,
                        resolution: "1920x1080".to_owned(),
                    });
                }
            }
        }
        found.sort_by(|a, b| a.name.cmp(&b.name));
        self.cloud_status = format!("Found {} project file(s) in {}", found.len(), dir.display());
        self.cloud_projects = found;
    }

    pub fn save_index(&self) {
        if let Some(parent) = self.index_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.projects) {
            let tmp = self.index_path.with_extension("tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, &self.index_path);
            }
        }
    }

    pub fn create_project(&mut self, name: &str) -> ProjectEntry {
        let clean = if name.trim().is_empty() {
            format!("Untitled Project {}", self.projects.len() + 1)
        } else {
            name.trim().to_owned()
        };
        let stem = nle_core::paths::sanitize_filename_stem(&clean);
        let full_path = nle_core::paths::projects_dir().join(format!("{stem}.plp.json"));
        if let Ok(mut engine) = nle_core::EditorEngine::new_empty_named(&clean) {
            let _ = engine.save_project_atomic(&full_path);
        }
        let entry = ProjectEntry {
            name: clean,
            path: full_path.to_string_lossy().into_owned(),
            fps: 24,
            resolution: "1920x1080".to_owned(),
        };
        self.projects.insert(0, entry.clone());
        self.selected_idx = Some(0);
        self.new_name.clear();
        self.creating_new = false;
        self.save_index();
        entry
    }
}

pub enum PmAction {
    OpenProject(ProjectEntry),
    Close,
}

/// Renders PrismLab's centered ~75%-screen Project Manager modal over a dimmed scrim.
pub fn draw_project_manager(ctx: &egui::Context, state: &mut ProjectManagerState) -> Option<PmAction> {
    if !state.open {
        return None;
    }

    let screen = ctx.screen_rect();
    let mut action = None;

    // Dark scrim behind modal
    egui::Area::new(egui::Id::new("pm_scrim"))
        .fixed_pos(screen.min)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(
                rect,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(10, 10, 12, 190),
            );
        });

    let modal_w = (screen.width() * 0.75_f32).clamp(620.0_f32, 1140.0_f32);
    let modal_h = (screen.height() * 0.75_f32).clamp(420.0_f32, 740.0_f32);

    egui::Window::new("PrismLab Project Manager")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(modal_w, modal_h))
        .order(egui::Order::Foreground)
        .frame(
            egui::Frame::NONE
                .fill(theme::BG_CANVAS)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_STRONG))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(egui::Margin::same(0)),
        )
        .show(ctx, |ui| {
            // ── TOP HEADER BAR: × | Local | Network | Cloud  ···  PrismLab ──
            egui::Frame::NONE
                .fill(theme::BG_BAR)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .inner_margin(egui::Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("×").on_hover_text("Close Project Manager").clicked() {
                            state.open = false;
                            action = Some(PmAction::Close);
                        }
                        ui.add_space(6.0_f32);
                        for (tab, label, tip) in [
                            (PmLibraryTab::Local, "Local", "Projects stored locally on this device"),
                            (PmLibraryTab::Network, "Network", "Self-hosted PrismLab collaboration server (Step 4)"),
                            (PmLibraryTab::Cloud, "Cloud", "Cloud storage providers (Step 5)"),
                        ] {
                            let active = state.library_tab == tab;
                            let resp = ui
                                .selectable_label(
                                    active,
                                    egui::RichText::new(label)
                                        .size(12.0_f32)
                                        .strong()
                                        .color(if active { Color32::WHITE } else { theme::TEXT_SECONDARY }),
                                )
                                .on_hover_text(tip);
                            if resp.clicked() {
                                state.library_tab = tab;
                            }
                            if active {
                                ui.painter().line_segment(
                                    [
                                        Pos2::new(resp.rect.left() - 2.0_f32, resp.rect.bottom() + 6.0_f32),
                                        Pos2::new(resp.rect.right() + 2.0_f32, resp.rect.bottom() + 6.0_f32),
                                    ],
                                    Stroke::new(2.0_f32, theme::ACCENT_RED),
                                );
                            }
                            ui.add_space(8.0_f32);
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new("PrismLab")
                                    .strong()
                                    .size(13.0_f32)
                                    .color(Color32::WHITE),
                            );
                            let (pr, _) = ui.allocate_exact_size(Vec2::splat(16.0_f32), Sense::hover());
                            draw_prism_glyph(ui.painter(), pr.center(), 7.0_f32, theme::TEXT_PRIMARY);
                        });
                    });
                });

            // ── SUB-HEADER: Projects  ···  Zoom | Grid/List | Search ─────────
            egui::Frame::NONE
                .fill(theme::BG_PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .inner_margin(egui::Margin::symmetric(14, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Projects")
                                .strong()
                                .size(11.5_f32)
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut state.search)
                                    .desired_width(150.0_f32)
                                    .hint_text("Search..."),
                            );
                            if ui
                                .selectable_label(!state.grid_view, "List")
                                .on_hover_text("Table list view")
                                .clicked()
                            {
                                state.grid_view = false;
                            }
                            if ui
                                .selectable_label(state.grid_view, "Grid")
                                .on_hover_text("Thumbnail card grid view")
                                .clicked()
                            {
                                state.grid_view = true;
                            }
                            ui.add(
                                egui::Slider::new(&mut state.card_zoom, 0.75_f32..=1.35_f32)
                                    .show_value(false),
                            )
                            .on_hover_text("Thumbnail size");
                        });
                    });
                });

            // ── MAIN CONTENT AREA ────────────────────────────────────────────
            let body_h = (modal_h - 126.0_f32).max(200.0_f32);
            egui::Frame::NONE
                .fill(theme::BG_CANVAS)
                .inner_margin(egui::Margin::same(18))
                .show(ui, |ui| {
                    ui.set_min_size(Vec2::new(modal_w - 36.0_f32, body_h));
                    if state.library_tab == PmLibraryTab::Network {
                        draw_network_panel(ui, state);
                        return;
                    }
                    if state.library_tab == PmLibraryTab::Cloud {
                        if let Some(open_entry) = draw_cloud_panel(ui, state) {
                            state.open = false;
                            action = Some(PmAction::OpenProject(open_entry));
                        }
                        return;
                    }

                    let q = state.search.to_ascii_lowercase();
                    let matches: Vec<(usize, ProjectEntry)> = state
                        .projects
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| q.is_empty() || p.name.to_ascii_lowercase().contains(&q))
                        .map(|(i, p)| (i, p.clone()))
                        .collect();

                    egui::ScrollArea::vertical()
                        .id_salt("pm_body_scroll")
                        .max_height(body_h - 24.0_f32)
                        .show(ui, |ui| {
                            if state.grid_view {
                                let card_w = 186.0_f32 * state.card_zoom;
                                let card_h = 104.0_f32 * state.card_zoom;
                                let gap = 18.0_f32;
                                let cols = (((modal_w - 40.0_f32) + gap) / (card_w + gap)).floor().max(1.0_f32) as usize;

                                let mut delete_idx: Option<usize> = None;
                                egui::Grid::new("pm_card_grid")
                                    .spacing(Vec2::new(gap, 22.0_f32))
                                    .show(ui, |ui| {
                                        // First card: New Project
                                        let new_clicked = draw_project_card(
                                            ui,
                                            card_w,
                                            card_h,
                                            "New Project",
                                            true,
                                            state.selected_idx.is_none(),
                                        );
                                        if new_clicked.clicked() {
                                            state.selected_idx = None;
                                            state.creating_new = true;
                                        }
                                        if new_clicked.double_clicked() {
                                            let created = state.create_project(&state.new_name.clone());
                                            state.open = false;
                                            action = Some(PmAction::OpenProject(created));
                                        }
                                        let mut col = 1_usize;
                                        for (idx, entry) in matches {
                                            if col >= cols {
                                                ui.end_row();
                                                col = 0;
                                            }
                                            let is_sel = state.selected_idx == Some(idx);
                                            let resp = draw_project_card(
                                                ui,
                                                card_w,
                                                card_h,
                                                &entry.name,
                                                false,
                                                is_sel,
                                            );
                                            resp.context_menu(|ui| {
                                                if ui.button("Open").clicked() {
                                                    state.open = false;
                                                    action = Some(PmAction::OpenProject(entry.clone()));
                                                    ui.close_menu();
                                                }
                                                if ui.button("Delete").clicked() {
                                                    delete_idx = Some(idx);
                                                    ui.close_menu();
                                                }
                                            });
                                            if resp.clicked() {
                                                state.selected_idx = Some(idx);
                                                state.creating_new = false;
                                            }
                                            if resp.double_clicked() {
                                                state.open = false;
                                                action = Some(PmAction::OpenProject(entry));
                                            }
                                            col += 1;
                                        }
                                        ui.end_row();
                                    });
                                if let Some(di) = delete_idx {
                                    state.projects.remove(di);
                                    state.selected_idx = None;
                                    state.save_index();
                                }
                            } else {
                                let mut delete_idx: Option<usize> = None;
                                egui::Grid::new("pm_list_table")
                                    .striped(true)
                                    .num_columns(4)
                                    .min_col_width(110.0_f32)
                                    .show(ui, |ui| {
                                        ui.strong("Project Name");
                                        ui.strong("Resolution");
                                        ui.strong("FPS");
                                        ui.strong("Action");
                                        ui.end_row();
                                        for (idx, entry) in matches {
                                            let is_sel = state.selected_idx == Some(idx);
                                            let resp = ui.selectable_label(is_sel, &entry.name);
                                            if resp.clicked() {
                                                state.selected_idx = Some(idx);
                                            }
                                            if resp.double_clicked() {
                                                state.open = false;
                                                action = Some(PmAction::OpenProject(entry.clone()));
                                            }
                                            ui.label(egui::RichText::new(&entry.resolution).monospace().size(10.5_f32));
                                            ui.label(egui::RichText::new(format!("{} fps", entry.fps)).monospace().size(10.5_f32));
                                            ui.horizontal(|ui| {
                                                if ui.small_button("Open").clicked() {
                                                    state.open = false;
                                                    action = Some(PmAction::OpenProject(entry));
                                                }
                                                if ui.small_button("Delete").clicked() {
                                                    delete_idx = Some(idx);
                                                }
                                            });
                                            ui.end_row();
                                        }
                                    });
                                if let Some(di) = delete_idx {
                                    state.projects.remove(di);
                                    state.selected_idx = None;
                                    state.save_index();
                                }
                            }
                        });
                });

            // ── FOOTER BAR: Export | Import  ···  New Project | Open ─────────
            egui::Frame::NONE
                .fill(theme::BG_BAR)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .inner_margin(egui::Margin::symmetric(14, 9))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let _ = ui.button("Export").on_hover_text("Export selected project file (.plp.json)");
                        let _ = ui.button("Import").on_hover_text("Import an existing project file");
                        if state.creating_new {
                            ui.separator();
                            let name_resp = ui.add(
                                egui::TextEdit::singleline(&mut state.new_name)
                                    .desired_width(180.0_f32)
                                    .hint_text("Project name..."),
                            );
                            if name_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                let created = state.create_project(&state.new_name.clone());
                                state.open = false;
                                action = Some(PmAction::OpenProject(created));
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let can_open = state.selected_idx.is_some();
                            if ui.add_enabled(can_open, egui::Button::new("Open")).clicked()
                                && let Some(idx) = state.selected_idx
                                && let Some(entry) = state.projects.get(idx).cloned()
                            {
                                state.open = false;
                                action = Some(PmAction::OpenProject(entry));
                            }
                            if ui.button("New Project").on_hover_text("Create a fresh empty PrismLab project").clicked() {
                                let created = state.create_project(&state.new_name.clone());
                                state.open = false;
                                action = Some(PmAction::OpenProject(created));
                            }
                        });
                    });
                });
        });

    action
}

fn draw_project_card(
    ui: &mut egui::Ui,
    w: f32,
    h: f32,
    label: &str,
    is_new: bool,
    selected: bool,
) -> egui::Response {
    let total_size = Vec2::new(w, h + 24.0_f32);
    let (full_rect, resp) = ui.allocate_exact_size(total_size, Sense::click());
    let card_rect = Rect::from_min_size(full_rect.min, Vec2::new(w, h));
    let p = ui.painter_at(full_rect);

    p.rect_filled(card_rect, CornerRadius::same(2), theme::BG_PANEL);
    let stroke = if selected {
        Stroke::new(1.5_f32, theme::ACCENT_RED)
    } else if resp.hovered() {
        Stroke::new(1.0_f32, theme::TEXT_SECONDARY)
    } else {
        Stroke::new(1.0_f32, theme::BORDER_STRONG)
    };
    p.rect_stroke(card_rect, CornerRadius::same(2), stroke, StrokeKind::Inside);

    // PrismLab's own geometric prism glyph centered inside thumbnail card
    let center = card_rect.center();
    draw_prism_glyph(
        &p,
        center,
        (h * 0.24_f32).clamp(16.0_f32, 30.0_f32),
        if is_new { theme::TEXT_SECONDARY } else { theme::TEXT_MUTED },
    );

    if is_new {
        let plus_c = Pos2::new(center.x + 22.0_f32, center.y + 16.0_f32);
        p.circle_filled(plus_c, 9.0_f32, Color32::from_rgb(76, 78, 86));
        p.text(
            plus_c,
            Align2::CENTER_CENTER,
            "+",
            FontId::proportional(13.0_f32),
            theme::BG_CANVAS,
        );
    }

    p.text(
        Pos2::new(card_rect.center().x, card_rect.bottom() + 13.0_f32),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(11.5_f32),
        if selected { Color32::WHITE } else { theme::TEXT_PRIMARY },
    );
    resp
}

fn draw_prism_glyph(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32) {
    let top = Pos2::new(center.x, center.y - radius);
    let bl = Pos2::new(center.x - radius * 0.92_f32, center.y + radius * 0.72_f32);
    let br = Pos2::new(center.x + radius * 0.92_f32, center.y + radius * 0.72_f32);
    let s = Stroke::new(1.5_f32, color);
    painter.line_segment([top, bl], s);
    painter.line_segment([bl, br], s);
    painter.line_segment([br, top], s);
    // Internal refraction facet line
    painter.line_segment(
        [Pos2::new(center.x - radius * 0.46_f32, center.y - radius * 0.08_f32), br],
        Stroke::new(1.0_f32, color.gamma_multiply(0.55_f32)),
    );
}

fn draw_network_panel(ui: &mut egui::Ui, state: &mut ProjectManagerState) {
    ui.label(
        egui::RichText::new("Host Server & Multi-Device Collaboration")
            .strong()
            .size(13.0_f32)
            .color(Color32::WHITE),
    );
    ui.add_space(4.0_f32);
    ui.label(
        egui::RichText::new(
            "Connect multiple laptops to one self-hosted PrismLab server (`prismlab-server`). Edits sync as small operations with clip locking; raw media stays on proxies/hashes.",
        )
        .size(11.0_f32)
        .color(theme::TEXT_MUTED),
    );
    ui.add_space(14.0_f32);

    egui::Grid::new("pm_network_grid")
        .num_columns(2)
        .spacing(Vec2::new(12.0_f32, 10.0_f32))
        .show(ui, |ui| {
            ui.label(egui::RichText::new("Host URL").color(theme::TEXT_SECONDARY));
            ui.add(
                egui::TextEdit::singleline(&mut state.network_url)
                    .desired_width(300.0_f32)
                    .hint_text("https://192.168.1.10:8443"),
            );
            ui.end_row();

            ui.label(egui::RichText::new("Display Name").color(theme::TEXT_SECONDARY));
            ui.add(egui::TextEdit::singleline(&mut state.network_user).desired_width(300.0_f32));
            ui.end_row();

            ui.label(egui::RichText::new("Auth Token").color(theme::TEXT_SECONDARY));
            ui.add(
                egui::TextEdit::singleline(&mut state.network_token)
                    .password(true)
                    .desired_width(300.0_f32)
                    .hint_text("Bearer token"),
            );
            ui.end_row();
        });

    ui.add_space(14.0_f32);
    if ui.button("Connect to Host").clicked() {
        let url = state.network_url.trim();
        if !url.starts_with("https://") && !url.starts_with("http://") {
            state.network_status = "Invalid URL — start with https:// or http://".to_owned();
        } else if state.network_token.trim().is_empty() {
            state.network_status = "Enter an auth token issued by your PrismLab host server.".to_owned();
        } else {
            state.network_status = format!(
                "Cannot reach {url} — start `prismlab-server` on the host machine (collaboration server crate not yet started)."
            );
        }
    }
    ui.add_space(10.0_f32);
    ui.label(
        egui::RichText::new(&state.network_status)
            .size(10.5_f32)
            .color(theme::ACCENT_AMBER),
    );
}

fn draw_cloud_panel(ui: &mut egui::Ui, state: &mut ProjectManagerState) -> Option<ProjectEntry> {
    let mut open_entry = None;
    ui.label(
        egui::RichText::new("Cloud Storage Providers")
            .strong()
            .size(13.0_f32)
            .color(Color32::WHITE),
    );
    ui.add_space(8.0_f32);

    ui.horizontal(|ui| {
        for (kind, label) in [
            (CloudProviderKind::LocalFolder, "Local / Synced Folder"),
            (CloudProviderKind::GoogleDrive, "Google Drive"),
            (CloudProviderKind::OneDrive, "OneDrive"),
            (CloudProviderKind::S3Compatible, "S3-Compatible"),
        ] {
            let active = state.cloud_provider == kind;
            if ui.selectable_label(active, label).clicked() {
                state.cloud_provider = kind;
                state.cloud_status = match kind {
                    CloudProviderKind::LocalFolder => {
                        "Browse any local or synced Google Drive / OneDrive mount folder.".to_owned()
                    }
                    CloudProviderKind::GoogleDrive => {
                        "Google Drive OAuth 2.0 + PKCE requires a registered client ID (or use Local / Synced Folder).".to_owned()
                    }
                    CloudProviderKind::OneDrive => {
                        "OneDrive OAuth 2.0 + PKCE requires a registered client ID (or use Local / Synced Folder).".to_owned()
                    }
                    CloudProviderKind::S3Compatible => {
                        "Enter an S3-compatible endpoint and bucket (keys stay in the OS keychain).".to_owned()
                    }
                };
            }
        }
    });

    ui.add_space(12.0_f32);
    match state.cloud_provider {
        CloudProviderKind::LocalFolder => {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Folder").color(theme::TEXT_SECONDARY));
                ui.add(
                    egui::TextEdit::singleline(&mut state.cloud_folder)
                        .desired_width(360.0_f32)
                        .hint_text("Path to synced Google Drive / OneDrive / local folder"),
                );
                if ui.button("Scan Folder").clicked() {
                    state.scan_cloud_folder();
                }
            });
            ui.add_space(8.0_f32);
            ui.label(
                egui::RichText::new(&state.cloud_status)
                    .size(10.5_f32)
                    .color(theme::ACCENT_AMBER),
            );
            ui.add_space(10.0_f32);
            egui::ScrollArea::vertical()
                .id_salt("pm_cloud_list")
                .max_height(220.0_f32)
                .show(ui, |ui| {
                    for entry in &state.cloud_projects {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(&entry.name).color(theme::TEXT_PRIMARY));
                            if ui.small_button("Open").clicked() {
                                open_entry = Some(entry.clone());
                            }
                        });
                    }
                });
        }
        CloudProviderKind::GoogleDrive | CloudProviderKind::OneDrive => {
            let name = if state.cloud_provider == CloudProviderKind::GoogleDrive {
                "Google Drive"
            } else {
                "OneDrive"
            };
            ui.label(
                egui::RichText::new(format!(
                    "{name} direct OAuth 2.0 + PKCE sync is not connected yet. For immediate sync, mount {name} locally and select 'Local / Synced Folder'."
                ))
                .size(11.0_f32)
                .color(theme::TEXT_MUTED),
            );
        }
        CloudProviderKind::S3Compatible => {
            egui::Grid::new("pm_s3_grid")
                .num_columns(2)
                .spacing(Vec2::new(12.0_f32, 10.0_f32))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Endpoint").color(theme::TEXT_SECONDARY));
                    ui.add(
                        egui::TextEdit::singleline(&mut state.cloud_endpoint)
                            .desired_width(300.0_f32)
                            .hint_text("https://s3.amazonaws.com"),
                    );
                    ui.end_row();
                    ui.label(egui::RichText::new("Bucket").color(theme::TEXT_SECONDARY));
                    ui.add(
                        egui::TextEdit::singleline(&mut state.cloud_bucket)
                            .desired_width(300.0_f32)
                            .hint_text("my-prismlab-projects"),
                    );
                    ui.end_row();
                });
            ui.add_space(10.0_f32);
            ui.label(
                egui::RichText::new(&state.cloud_status)
                    .size(10.5_f32)
                    .color(theme::ACCENT_AMBER),
            );
        }
    }
    open_entry
}
