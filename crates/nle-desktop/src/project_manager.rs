use crate::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2,
};
use nle_core::mesh::{
    DriveKind, MeshConfig, MeshOp, MeshServer, MeshState, Role, StorageDrive, UserPermission,
    generate_lan_token, mesh_fetch_state, mesh_ping_ms,
};
use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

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
}

/// Active file-transfer prompt in the Project Manager footer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PmTransferMode {
    Export,
    Import,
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
    // Network collaboration & standalone LAN mesh host (shown directly on intro page)
    pub network_url: String,
    pub network_token: String,
    pub network_user: String,
    pub network_status: String,
    pub network_latency_ms: Option<f64>,
    pub host_port: u16,
    pub host_running: bool,
    pub show_token: bool,
    pub mesh_state: Arc<RwLock<MeshState>>,
    pub mesh_server: Option<MeshServer>,
    // RBAC user form fields (Admin management)
    pub new_user_id: String,
    pub new_user_name: String,
    pub new_user_role: Role,
    pub new_user_token: String,
    // Cloud & custom Wi-Fi/network drive registry fields
    pub cloud_provider: CloudProviderKind,
    pub cloud_folder: String,
    pub drive_name_input: String,
    pub cloud_status: String,
    pub cloud_projects: Vec<ProjectEntry>,
    // Project export/import prompt state
    pub transfer_mode: Option<PmTransferMode>,
    pub transfer_path: String,
    pub transfer_status: String,
}

impl ProjectManagerState {
    pub fn load() -> Self {
        let index_path = nle_core::paths::project_index_path();
        let projects: Vec<ProjectEntry> = std::fs::read_to_string(&index_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        let mesh_cfg_path = MeshConfig::default_path();
        let mesh_cfg = MeshConfig::load_or_default(&mesh_cfg_path);
        let host_port = mesh_cfg.port;
        let admin_token = mesh_cfg
            .users
            .iter()
            .find(|u| u.role == Role::Admin)
            .map(|u| u.token.clone())
            .unwrap_or_default();
        let lan_ip = nle_core::mesh::discover_lan_ipv4();
        let mesh_state = Arc::new(RwLock::new(MeshState::from_config(
            mesh_cfg,
            Some(mesh_cfg_path),
        )));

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
            network_url: format!("http://{lan_ip}:{host_port}"),
            network_token: admin_token,
            network_user: "Host Admin".to_owned(),
            network_status: "Mesh server stopped — click 'Start Local Host' or connect to a LAN server.".to_owned(),
            network_latency_ms: None,
            host_port,
            host_running: false,
            show_token: false,
            mesh_state,
            mesh_server: None,
            new_user_id: String::new(),
            new_user_name: String::new(),
            new_user_role: Role::Editor,
            new_user_token: generate_lan_token(),
            cloud_provider: CloudProviderKind::LocalFolder,
            cloud_folder: nle_core::paths::projects_dir().to_string_lossy().into_owned(),
            drive_name_input: String::new(),
            cloud_status: "Register Local Host, Google Drive, OneDrive, or Wi-Fi / Network Drives into the mesh.".to_owned(),
            cloud_projects: Vec::new(),
            transfer_mode: None,
            transfer_path: String::new(),
            transfer_status: String::new(),
        }
    }

    /// Opens the export prompt for the selected project, defaulting to an `exports` folder
    /// beside the managed project library.
    pub fn begin_export(&mut self) {
        let Some(entry) = self
            .selected_idx
            .and_then(|idx| self.projects.get(idx))
            .cloned()
        else {
            self.transfer_status = "Select a project in the list before exporting.".to_owned();
            return;
        };
        let source = PathBuf::from(&entry.path);
        let export_dir = nle_core::paths::projects_dir().join("exports");
        let destination = default_export_path(&source, &export_dir);
        self.transfer_mode = Some(PmTransferMode::Export);
        self.transfer_path = destination.to_string_lossy().into_owned();
        self.transfer_status = format!("Exporting '{}' from {}", entry.name, source.display());
    }

    /// Opens the import prompt for an existing `.plp.json` project file.
    pub fn begin_import(&mut self) {
        self.transfer_mode = Some(PmTransferMode::Import);
        self.transfer_path.clear();
        self.transfer_status =
            "Enter the path of a PrismLab .plp.json project file to import.".to_owned();
    }

    /// Cancels the active transfer prompt without touching the filesystem.
    pub fn cancel_transfer(&mut self) {
        self.transfer_mode = None;
        self.transfer_status.clear();
    }

    /// Executes the active export or import prompt and updates the project index on success.
    pub fn confirm_transfer(&mut self) {
        match self.transfer_mode {
            Some(PmTransferMode::Export) => self.confirm_export(),
            Some(PmTransferMode::Import) => self.confirm_import(),
            None => {}
        }
    }

    fn confirm_export(&mut self) {
        let Some(entry) = self
            .selected_idx
            .and_then(|idx| self.projects.get(idx))
            .cloned()
        else {
            self.transfer_status = "Select a project in the list before exporting.".to_owned();
            return;
        };
        let source = PathBuf::from(&entry.path);
        if !source.is_file() {
            self.transfer_status = format!("Project file not found: {}", source.display());
            return;
        }
        let destination_text = self.transfer_path.trim().to_owned();
        if destination_text.is_empty() {
            self.transfer_status = "Enter a destination path for the exported project.".to_owned();
            return;
        }
        let destination = PathBuf::from(&destination_text);
        if same_path(&source, &destination) {
            self.transfer_status =
                "Destination must differ from the original project file.".to_owned();
            return;
        }
        match copy_file_atomic(&source, &destination) {
            Ok(()) => {
                self.transfer_status =
                    format!("Exported '{}' to {}", entry.name, destination.display());
                self.transfer_mode = None;
            }
            Err(err) => self.transfer_status = format!("Export failed: {err}"),
        }
    }

    fn confirm_import(&mut self) {
        let source_text = self.transfer_path.trim().to_owned();
        if source_text.is_empty() {
            self.transfer_status =
                "Enter the path of a PrismLab .plp.json project file to import.".to_owned();
            return;
        }
        let source = PathBuf::from(&source_text);
        if !source.is_file() {
            self.transfer_status = format!("Project file not found: {}", source.display());
            return;
        }
        let library_dir = nle_core::paths::projects_dir();
        match import_project_file_into(&source, &library_dir) {
            Ok(entry) => {
                if let Some(idx) = self.projects.iter().position(|existing| {
                    same_path(Path::new(&existing.path), Path::new(&entry.path))
                }) {
                    self.projects[idx] = entry.clone();
                    self.selected_idx = Some(idx);
                } else {
                    self.projects.insert(0, entry.clone());
                    self.selected_idx = Some(0);
                }
                self.library_tab = PmLibraryTab::Local;
                self.save_index();
                self.transfer_status = format!("Imported '{}' into {}", entry.name, entry.path);
                self.transfer_mode = None;
            }
            Err(err) => self.transfer_status = format!("Import failed: {err}"),
        }
    }

    pub fn connect_provider_one_click(&mut self, kind: DriveKind) {
        let (detected, official_url, label) = match kind {
            DriveKind::GoogleDrive => (
                detect_google_drive_path(),
                "https://drive.google.com",
                "Google Drive",
            ),
            DriveKind::OneDrive => (
                detect_onedrive_path(),
                "https://onedrive.live.com",
                "OneDrive",
            ),
            DriveKind::LocalHost => (Some(nle_core::paths::projects_dir()), "", "Local Host"),
            DriveKind::NetworkDrive => (None, "", "Wi-Fi / Network Drive"),
        };
        if let Some(dir) = detected {
            let path_str = dir.to_string_lossy().into_owned();
            self.cloud_folder = path_str.clone();
            self.drive_name_input = format!("{label} (Synced)");
            self.register_mesh_drive(kind);
            self.cloud_status = format!("Connected {label}: {path_str}");
        } else if !official_url.is_empty() {
            let _ = open_official_url(official_url);
            self.cloud_status = format!(
                "Opened {label} in your browser. Install {label} for Desktop to mount a local folder, or enter the mounted path below."
            );
        } else {
            self.cloud_status =
                "Enter your Wi-Fi / SMB HDD path below (e.g. \\\\ROUTER\\Share or Z:\\Projects) and click Add Drive to Mesh.".to_owned();
        }
    }

    pub fn rotate_admin_token(&mut self) {
        let new_tok = generate_lan_token();
        if let Ok(mut st) = self.mesh_state.write() {
            if let Some(admin) = st.users.iter().find(|u| u.user_id == "admin").cloned() {
                let mut updated = admin;
                updated.token = new_tok.clone();
                let _ = st.apply_op("admin", MeshOp::UpsertUser { user: updated });
            }
        }
        self.network_token = new_tok;
        self.network_status =
            "Rotated Admin bearer token. Re-share with trusted devices.".to_owned();
    }

    pub fn start_mesh_host(&mut self) {
        if self.mesh_server.is_some() {
            return;
        }
        let bind_addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, self.host_port));
        match MeshServer::start(bind_addr, Arc::clone(&self.mesh_state)) {
            Ok(server) => {
                self.network_url = server.lan_url.clone();
                self.host_running = true;
                self.network_status = format!(
                    "Hosting on {} (Wi-Fi/LAN ready). Share URL + user token with other laptops.",
                    server.lan_url
                );
                self.mesh_server = Some(server);
            }
            Err(e) => {
                self.host_running = false;
                self.network_status =
                    format!("Failed to start mesh host on port {}: {e}", self.host_port);
            }
        }
    }

    pub fn stop_mesh_host(&mut self) {
        if let Some(mut srv) = self.mesh_server.take() {
            srv.stop();
        }
        self.host_running = false;
        self.network_latency_ms = None;
        self.network_status = "Mesh host server stopped.".to_owned();
    }

    pub fn register_mesh_drive(&mut self, kind: DriveKind) {
        let path = self.cloud_folder.trim().trim_matches('"').to_owned();
        let name = if self.drive_name_input.trim().is_empty() {
            kind.label().to_owned()
        } else {
            self.drive_name_input.trim().to_owned()
        };
        let id = nle_core::paths::sanitize_filename_stem(&format!("{}_{}", kind.label(), name));
        let mut drive = StorageDrive {
            id,
            name,
            kind,
            root_path: path,
            readonly: false,
            online: false,
            project_count: 0,
            status: String::new(),
            last_checked_ms: 0,
        };
        drive.refresh_status();
        let status_copy = drive.status.clone();
        if let Ok(mut st) = self.mesh_state.write() {
            let _ = st.apply_op("admin", MeshOp::UpsertDrive { drive });
        }
        self.cloud_status = format!("Registered drive in mesh: {status_copy}");
        self.drive_name_input.clear();
        self.scan_cloud_folder();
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
                if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("json") {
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
pub fn draw_project_manager(
    ctx: &egui::Context,
    state: &mut ProjectManagerState,
) -> Option<PmAction> {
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
                    ui.set_max_size(Vec2::new(modal_w - 36.0_f32, body_h));
                    if state.library_tab == PmLibraryTab::Network {
                        draw_network_panel(ui, state);
                        return;
                    }
                    if state.library_tab == PmLibraryTab::Cloud {
                        if let Some(open_entry) = draw_cloud_panel(ui, state, body_h) {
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
                        let can_export = state.selected_idx.is_some();
                        if ui
                            .add_enabled(can_export, egui::Button::new("Export"))
                            .on_hover_text("Copy the selected project file (.plp.json) to another location")
                            .on_disabled_hover_text("Select a project to export")
                            .clicked()
                        {
                            state.begin_export();
                        }
                        if ui
                            .button("Import")
                            .on_hover_text("Import an existing project file (.plp.json) into the project library")
                            .clicked()
                        {
                            state.begin_import();
                        }
                        if !state.transfer_status.is_empty() && state.transfer_mode.is_none() {
                            ui.separator();
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&state.transfer_status)
                                        .size(9.5_f32)
                                        .color(theme::ACCENT_AMBER),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&state.transfer_status);
                        }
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

    draw_transfer_dialog(ctx, state);

    action
}

fn draw_transfer_dialog(ctx: &egui::Context, state: &mut ProjectManagerState) {
    let Some(mode) = state.transfer_mode else {
        return;
    };
    let (title, confirm_label) = match mode {
        PmTransferMode::Export => ("Export Project", "Export"),
        PmTransferMode::Import => ("Import Project", "Import"),
    };
    let mut confirm = false;
    let mut cancel = false;
    egui::Window::new(title)
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .order(egui::Order::Foreground)
        .frame(
            egui::Frame::NONE
                .fill(theme::BG_PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_STRONG))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(egui::Margin::same(12)),
        )
        .show(ctx, |ui| {
            ui.set_width(440.0_f32);
            ui.horizontal(|ui| {
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(16.0_f32), Sense::hover());
                let p = ui.painter();
                p.circle_stroke(icon_rect.center(), 6.5_f32, Stroke::new(1.2_f32, theme::TEXT_SECONDARY));
                let arrow_y = icon_rect.center().y;
                if matches!(mode, PmTransferMode::Export) {
                    p.line_segment(
                        [
                            Pos2::new(icon_rect.center().x, arrow_y - 3.5_f32),
                            Pos2::new(icon_rect.center().x, arrow_y + 3.5_f32),
                        ],
                        Stroke::new(1.2_f32, theme::TEXT_SECONDARY),
                    );
                    p.line_segment(
                        [
                            Pos2::new(icon_rect.center().x - 2.2_f32, arrow_y + 1.2_f32),
                            Pos2::new(icon_rect.center().x, arrow_y + 3.5_f32),
                        ],
                        Stroke::new(1.2_f32, theme::TEXT_SECONDARY),
                    );
                    p.line_segment(
                        [
                            Pos2::new(icon_rect.center().x + 2.2_f32, arrow_y + 1.2_f32),
                            Pos2::new(icon_rect.center().x, arrow_y + 3.5_f32),
                        ],
                        Stroke::new(1.2_f32, theme::TEXT_SECONDARY),
                    );
                } else {
                    p.line_segment(
                        [
                            Pos2::new(icon_rect.center().x, arrow_y - 3.5_f32),
                            Pos2::new(icon_rect.center().x, arrow_y + 3.5_f32),
                        ],
                        Stroke::new(1.2_f32, theme::TEXT_SECONDARY),
                    );
                    p.line_segment(
                        [
                            Pos2::new(icon_rect.center().x - 2.2_f32, arrow_y - 1.2_f32),
                            Pos2::new(icon_rect.center().x, arrow_y - 3.5_f32),
                        ],
                        Stroke::new(1.2_f32, theme::TEXT_SECONDARY),
                    );
                    p.line_segment(
                        [
                            Pos2::new(icon_rect.center().x + 2.2_f32, arrow_y - 1.2_f32),
                            Pos2::new(icon_rect.center().x, arrow_y - 3.5_f32),
                        ],
                        Stroke::new(1.2_f32, theme::TEXT_SECONDARY),
                    );
                }
                ui.label(
                    egui::RichText::new(title)
                        .strong()
                        .size(12.0_f32)
                        .color(theme::TEXT_PRIMARY),
                );
            });
            ui.separator();
            if matches!(mode, PmTransferMode::Export) {
                if let Some(entry) = state.selected_idx.and_then(|idx| state.projects.get(idx)) {
                    ui.label(
                        egui::RichText::new(format!("Source project: {} ({})", entry.name, entry.path))
                            .size(9.5_f32)
                            .color(theme::TEXT_MUTED),
                    );
                }
            }
            ui.label(
                egui::RichText::new(if matches!(mode, PmTransferMode::Export) {
                    "Destination file path (.plp.json)"
                } else {
                    "Source project file path (.plp.json)"
                })
                .size(9.5_f32)
                .color(theme::TEXT_SECONDARY),
            );
            let path_resp = ui.add(
                egui::TextEdit::singleline(&mut state.transfer_path)
                    .desired_width(f32::INFINITY)
                    .font(egui::TextStyle::Monospace),
            );
            if path_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                confirm = true;
            }
            if matches!(mode, PmTransferMode::Import) {
                ui.label(
                    egui::RichText::new("Imported projects are validated and copied into the managed project library.")
                        .size(9.5_f32)
                        .color(theme::TEXT_MUTED),
                );
            }
            ui.add_space(4.0_f32);
            if !state.transfer_status.is_empty() {
                ui.label(
                    egui::RichText::new(&state.transfer_status)
                        .size(10.0_f32)
                        .color(theme::ACCENT_AMBER),
                );
                ui.add_space(2.0_f32);
            }
            ui.horizontal(|ui| {
                if ui.button(confirm_label).clicked() {
                    confirm = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
    if confirm {
        state.confirm_transfer();
    } else if cancel {
        state.cancel_transfer();
    }
}

fn default_export_path(source: &Path, export_dir: &Path) -> PathBuf {
    let file_name = source.file_name().map_or_else(
        || "project.plp.json".to_owned(),
        |name| name.to_string_lossy().into_owned(),
    );
    if same_path(source, &export_dir.join(&file_name)) {
        let stem = file_name.strip_suffix(".plp.json").unwrap_or(&file_name);
        export_dir.join(format!("{stem}_export.plp.json"))
    } else {
        export_dir.join(file_name)
    }
}

fn copy_file_atomic(source: &Path, destination: &Path) -> Result<(), String> {
    if destination.exists() {
        return Err(format!(
            "destination already exists: {}",
            destination.display()
        ));
    }
    if let Some(parent) = destination.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }
    let bytes =
        std::fs::read(source).map_err(|err| format!("cannot read {}: {err}", source.display()))?;
    let tmp = destination.with_extension("tmp");
    std::fs::write(&tmp, &bytes).map_err(|err| format!("cannot write {}: {err}", tmp.display()))?;
    std::fs::rename(&tmp, destination).map_err(|err| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot finalize {}: {err}", destination.display())
    })
}

fn unique_project_destination(directory: &Path, project_name: &str) -> PathBuf {
    let stem = nle_core::paths::sanitize_filename_stem(project_name);
    let first = directory.join(format!("{stem}.plp.json"));
    if !first.exists() {
        return first;
    }
    for index in 2..=9_999_u32 {
        let candidate = directory.join(format!("{stem}_{index}.plp.json"));
        if !candidate.exists() {
            return candidate;
        }
    }
    directory.join(format!("{stem}_{}.plp.json", std::process::id()))
}

fn same_path(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (std::fs::canonicalize(left), std::fs::canonicalize(right)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn import_project_file_into(source: &Path, library_dir: &Path) -> Result<ProjectEntry, String> {
    let json = std::fs::read_to_string(source)
        .map_err(|err| format!("cannot read {}: {err}", source.display()))?;
    let project: nle_core::Project = serde_json::from_str(&json)
        .map_err(|err| format!("not a valid PrismLab project: {err}"))?;
    nle_core::validate_project(&project)
        .map_err(|err| format!("project validation failed: {err}"))?;
    std::fs::create_dir_all(library_dir)
        .map_err(|err| format!("cannot create {}: {err}", library_dir.display()))?;

    let source_is_managed = match (
        std::fs::canonicalize(source),
        std::fs::canonicalize(library_dir),
    ) {
        (Ok(source_path), Ok(library_path)) => source_path.parent() == Some(library_path.as_path()),
        _ => false,
    };
    let destination = if source_is_managed {
        source.to_path_buf()
    } else {
        let destination = unique_project_destination(library_dir, &project.name);
        copy_file_atomic(source, &destination)?;
        destination
    };

    let resolution = project
        .media_pool
        .iter()
        .map(|asset| asset.resolution.trim())
        .find(|resolution| !resolution.is_empty())
        .map_or_else(|| "—".to_owned(), str::to_owned);
    Ok(ProjectEntry {
        name: project.name,
        path: destination.to_string_lossy().into_owned(),
        fps: project.timeline.fps,
        resolution,
    })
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
        if is_new {
            theme::TEXT_SECONDARY
        } else {
            theme::TEXT_MUTED
        },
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
        if selected {
            Color32::WHITE
        } else {
            theme::TEXT_PRIMARY
        },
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
        [
            Pos2::new(center.x - radius * 0.46_f32, center.y - radius * 0.08_f32),
            br,
        ],
        Stroke::new(1.0_f32, color.gamma_multiply(0.55_f32)),
    );
}

fn draw_status_pill(ui: &mut egui::Ui, text: &str, color: Color32) {
    let bg = color.gamma_multiply(0.16_f32);
    egui::Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.6_f32)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .strong()
                    .size(9.5_f32)
                    .color(color),
            );
        });
}

fn detect_google_drive_path() -> Option<PathBuf> {
    let mut candidates = vec![
        PathBuf::from("G:\\My Drive"),
        PathBuf::from("H:\\My Drive"),
        PathBuf::from("I:\\My Drive"),
    ];
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let h = PathBuf::from(home);
        candidates.push(h.join("Google Drive"));
        candidates.push(h.join("My Drive"));
        candidates.push(h.join("Google Drive").join("My Drive"));
    }
    candidates.into_iter().find(|p| p.is_dir())
}

fn detect_onedrive_path() -> Option<PathBuf> {
    for var in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if let Some(val) = std::env::var_os(var) {
            let p = PathBuf::from(val);
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let p = PathBuf::from(home).join("OneDrive");
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

fn open_official_url(url: &str) -> std::io::Result<()> {
    // Only permit strictly hardcoded official HTTPS destinations.
    if url != "https://drive.google.com" && url != "https://onedrive.live.com" {
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(url).spawn()?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(url).spawn()?;
    }
    Ok(())
}

fn draw_network_panel(ui: &mut egui::Ui, state: &mut ProjectManagerState) {
    let green = Color32::from_rgb(76, 206, 120);
    egui::ScrollArea::vertical()
        .id_salt("pm_network_scroll")
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("LAN Mesh Host & Multi-Device Collaboration")
                        .strong()
                        .size(13.0_f32)
                        .color(Color32::WHITE),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(rtt) = state.network_latency_ms {
                        let col = if rtt < 10.0 { green } else { theme::ACCENT_AMBER };
                        draw_status_pill(ui, &format!("{rtt:.2} ms"), col);
                    }
                    if state.host_running {
                        draw_status_pill(ui, "HOSTING", green);
                    } else {
                        draw_status_pill(ui, "STOPPED", theme::TEXT_MUTED);
                    }
                });
            });
            ui.add_space(6.0_f32);

            // ── QUICK PAIRING CARD (Easiest & Most Secure LAN Connect) ─────────
            egui::Frame::NONE
                .fill(theme::BG_PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_STRONG))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(egui::Margin::same(12))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Quick Connect (Same Wi-Fi / LAN)")
                                .strong()
                                .size(11.5_f32)
                                .color(Color32::WHITE),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if state.host_running {
                                if ui.button("Stop Host").clicked() {
                                    state.stop_mesh_host();
                                }
                            } else if ui.button("Start Local Host").clicked() {
                                state.start_mesh_host();
                            }
                        });
                    });
                    ui.add_space(4.0_f32);
                    ui.label(
                        egui::RichText::new(
                            "1. Start Local Host on the main PC   •   2. Copy URL + Token to another laptop   •   3. Click Connect & Sync (<10 ms LAN)",
                        )
                        .size(10.0_f32)
                        .color(theme::TEXT_MUTED),
                    );
                    ui.add_space(10.0_f32);

                    egui::Grid::new("pm_network_grid")
                        .num_columns(3)
                        .spacing(Vec2::new(10.0_f32, 7.0_f32))
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new("Host Port").color(theme::TEXT_SECONDARY));
                            ui.add_enabled(
                                !state.host_running,
                                egui::DragValue::new(&mut state.host_port).range(1024..=65535),
                            );
                            ui.label(
                                egui::RichText::new("TCP_NODELAY • max 32 clients")
                                    .size(9.5_f32)
                                    .color(theme::TEXT_MUTED),
                            );
                            ui.end_row();

                            ui.label(egui::RichText::new("Host URL").color(theme::TEXT_SECONDARY));
                            ui.add(
                                egui::TextEdit::singleline(&mut state.network_url)
                                    .desired_width(290.0_f32)
                                    .hint_text("http://192.168.1.10:8443"),
                            );
                            if ui.small_button("Copy URL").clicked() {
                                ui.ctx().copy_text(state.network_url.clone());
                                state.network_status = "Copied LAN Host URL to clipboard.".to_owned();
                            }
                            ui.end_row();

                            ui.label(egui::RichText::new("Display Name").color(theme::TEXT_SECONDARY));
                            ui.add(egui::TextEdit::singleline(&mut state.network_user).desired_width(290.0_f32));
                            ui.label(String::new());
                            ui.end_row();

                            ui.label(egui::RichText::new("Bearer Token").color(theme::TEXT_SECONDARY));
                            ui.add(
                                egui::TextEdit::singleline(&mut state.network_token)
                                    .password(!state.show_token)
                                    .desired_width(290.0_f32)
                                    .hint_text("LAN bearer token"),
                            );
                            ui.horizontal(|ui| {
                                if ui.small_button(if state.show_token { "Hide" } else { "Show" }).clicked() {
                                    state.show_token = !state.show_token;
                                }
                                if ui.small_button("Copy").clicked() {
                                    ui.ctx().copy_text(state.network_token.clone());
                                    state.network_status = "Copied bearer token to clipboard.".to_owned();
                                }
                                if ui.small_button("Rotate").on_hover_text("Invalidate old Admin token and generate a new one").clicked() {
                                    state.rotate_admin_token();
                                }
                            });
                            ui.end_row();
                        });

                    ui.add_space(10.0_f32);
                    ui.horizontal(|ui| {
                        if ui.button("Ping Server").clicked() {
                            let url = state.network_url.clone();
                            match mesh_ping_ms(&url, Duration::from_secs(2)) {
                                Ok((rtt, ping)) => {
                                    state.network_latency_ms = Some(rtt);
                                    state.network_status = format!(
                                        "Ping OK ({rtt:.2} ms) — protocol v{}, rev {}",
                                        ping.protocol_version, ping.revision
                                    );
                                }
                                Err(e) => {
                                    state.network_latency_ms = None;
                                    state.network_status = format!("Ping failed: {e}");
                                }
                            }
                        }

                        if ui.button("Connect & Sync").clicked() {
                            let url = state.network_url.clone();
                            let tok = state.network_token.clone();
                            match mesh_fetch_state(&url, &tok, Duration::from_secs(2)) {
                                Ok((rtt, snap)) => {
                                    state.network_latency_ms = Some(rtt);
                                    state.network_status = format!(
                                        "Connected ({rtt:.2} ms) — {} drive(s), {} peer(s), {} project(s), rev {}",
                                        snap.drives.len(),
                                        snap.peers.len(),
                                        snap.projects.len(),
                                        snap.revision
                                    );
                                }
                                Err(e) => {
                                    state.network_status = format!("Connection error: {e}");
                                }
                            }
                        }
                    });
                    ui.add_space(6.0_f32);
                    ui.label(
                        egui::RichText::new(&state.network_status)
                            .size(10.5_f32)
                            .color(theme::ACCENT_AMBER),
                    );
                });

            ui.add_space(12.0_f32);
            ui.label(
                egui::RichText::new("Admin RBAC Permissions")
                    .strong()
                    .size(12.0_f32)
                    .color(Color32::WHITE),
            );
            ui.add_space(4.0_f32);

            let (users, peers): (Vec<UserPermission>, Vec<_>) = state
                .mesh_state
                .read()
                .map(|st| (st.users.clone(), st.peers.values().cloned().collect()))
                .unwrap_or_default();

            let mut remove_uid: Option<String> = None;
            egui::Frame::NONE
                .fill(theme::BG_PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    egui::Grid::new("pm_rbac_table")
                        .striped(true)
                        .num_columns(5)
                        .spacing(Vec2::new(16.0_f32, 5.0_f32))
                        .show(ui, |ui| {
                            ui.strong("User ID");
                            ui.strong("Name");
                            ui.strong("Role");
                            ui.strong("Drives");
                            ui.strong("Action");
                            ui.end_row();
                            for u in &users {
                                ui.label(egui::RichText::new(&u.user_id).monospace().size(10.5_f32));
                                ui.label(egui::RichText::new(&u.display_name).size(10.5_f32));
                                let role_col = match u.role {
                                    Role::Admin => green,
                                    Role::Editor => theme::ACCENT_AMBER,
                                    Role::Viewer => theme::TEXT_SECONDARY,
                                };
                                ui.label(egui::RichText::new(u.role.label()).size(10.5_f32).color(role_col));
                                ui.label(
                                    egui::RichText::new(if u.allowed_drives.is_empty() {
                                        "none".to_owned()
                                    } else {
                                        u.allowed_drives.join(", ")
                                    })
                                    .size(10.0_f32)
                                    .color(theme::TEXT_MUTED),
                                );
                                if u.user_id == "admin" {
                                    ui.label(egui::RichText::new("Primary").size(10.0_f32).color(theme::TEXT_MUTED));
                                } else if ui.small_button("Remove").clicked() {
                                    remove_uid = Some(u.user_id.clone());
                                }
                                ui.end_row();
                            }
                        });
                    ui.add_space(8.0_f32);
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut state.new_user_id)
                                .desired_width(95.0_f32)
                                .hint_text("user_id"),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut state.new_user_name)
                                .desired_width(120.0_f32)
                                .hint_text("Display name"),
                        );
                        egui::ComboBox::from_id_salt("pm_new_user_role")
                            .selected_text(state.new_user_role.label())
                            .width(82.0_f32)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut state.new_user_role, Role::Admin, "Admin");
                                ui.selectable_value(&mut state.new_user_role, Role::Editor, "Editor");
                                ui.selectable_value(&mut state.new_user_role, Role::Viewer, "Viewer");
                            });
                        if ui.button("Add User").clicked() && !state.new_user_id.trim().is_empty() {
                            let uid = state.new_user_id.trim().to_owned();
                            let name = if state.new_user_name.trim().is_empty() {
                                uid.clone()
                            } else {
                                state.new_user_name.trim().to_owned()
                            };
                            let tok = state.new_user_token.trim().to_owned();
                            let perm = match state.new_user_role {
                                Role::Admin => UserPermission::admin(uid, name, tok),
                                Role::Editor => UserPermission::editor(uid, name, tok, vec!["*".to_owned()]),
                                Role::Viewer => UserPermission::viewer(uid, name, tok, vec!["*".to_owned()]),
                            };
                            if let Ok(mut st) = state.mesh_state.write() {
                                let _ = st.apply_op("admin", MeshOp::UpsertUser { user: perm });
                            }
                            state.new_user_id.clear();
                            state.new_user_name.clear();
                            state.new_user_token = generate_lan_token();
                            state.network_status = "Added user permission to mesh host.".to_owned();
                        }
                    });
                });
            if let Some(uid) = remove_uid
                && let Ok(mut st) = state.mesh_state.write()
            {
                let _ = st.apply_op("admin", MeshOp::RemoveUser { user_id: uid });
            }

            if !peers.is_empty() {
                ui.add_space(10.0_f32);
                ui.label(
                    egui::RichText::new(format!("Connected Peers ({})", peers.len()))
                        .strong()
                        .size(11.0_f32)
                        .color(theme::TEXT_SECONDARY),
                );
                for p in peers {
                    ui.label(
                        egui::RichText::new(format!("• {} ({}) — {}", p.display_name, p.role.label(), p.remote_addr))
                            .size(10.5_f32)
                            .color(theme::TEXT_MUTED),
                    );
                }
            }
        });
}

struct ProviderCardSpec<'a> {
    badge: &'a str,
    badge_color: Color32,
    title: &'a str,
    subtitle: &'a str,
    status_text: &'a str,
    status_color: Color32,
    btn_label: &'a str,
    selected: bool,
}

fn draw_provider_card(ui: &mut egui::Ui, spec: &ProviderCardSpec<'_>, card_w: f32) -> bool {
    let mut clicked = false;
    let stroke_col = if spec.selected {
        theme::ACCENT_RED
    } else {
        theme::BORDER_STRONG
    };
    egui::Frame::NONE
        .fill(theme::BG_PANEL)
        .stroke(Stroke::new(
            if spec.selected { 1.5_f32 } else { 1.0_f32 },
            stroke_col,
        ))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            let inner_w = (card_w - 22.0_f32).max(160.0_f32);
            ui.set_width(inner_w);
            ui.horizontal(|ui| {
                let (br, _) = ui.allocate_exact_size(Vec2::splat(26.0_f32), Sense::hover());
                ui.painter().rect_filled(
                    br,
                    CornerRadius::same(6),
                    spec.badge_color.gamma_multiply(0.22_f32),
                );
                ui.painter().rect_stroke(
                    br,
                    CornerRadius::same(6),
                    Stroke::new(1.0_f32, spec.badge_color),
                    StrokeKind::Inside,
                );
                ui.painter().text(
                    br.center(),
                    Align2::CENTER_CENTER,
                    spec.badge,
                    FontId::proportional(10.0_f32),
                    spec.badge_color,
                );

                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(spec.title)
                                .strong()
                                .size(11.5_f32)
                                .color(Color32::WHITE),
                        );
                        draw_status_pill(ui, spec.status_text, spec.status_color);
                    });
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(spec.subtitle)
                                .size(9.5_f32)
                                .color(theme::TEXT_MUTED),
                        )
                        .truncate(),
                    );
                });
            });
            ui.add_space(6.0_f32);
            if ui.button(spec.btn_label).clicked() {
                clicked = true;
            }
        });
    clicked
}

fn draw_cloud_panel(
    ui: &mut egui::Ui,
    state: &mut ProjectManagerState,
    max_h: f32,
) -> Option<ProjectEntry> {
    let mut open_entry = None;
    let green = Color32::from_rgb(76, 206, 120);
    let blue = Color32::from_rgb(90, 165, 250);
    let g_found = detect_google_drive_path().is_some();
    let od_found = detect_onedrive_path().is_some();
    let max_w = ui.available_width().max(280.0_f32);
    let content_w = (max_w - 18.0_f32).max(240.0_f32);
    let card_w = ((content_w - 10.0_f32) * 0.5_f32).max(180.0_f32);
    let field_w = (content_w - 135.0_f32).clamp(120.0_f32, 380.0_f32);

    egui::ScrollArea::vertical()
        .id_salt("pm_cloud_scroll")
        .max_height((max_h - 12.0_f32).max(140.0_f32))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_width(content_w);
            ui.label(
                egui::RichText::new("Cloud Accounts & Mesh Storage Drives")
                    .strong()
                    .size(13.0_f32)
                    .color(Color32::WHITE),
            );
            ui.add_space(4.0_f32);
            ui.add(
                egui::Label::new(
                    egui::RichText::new("One-click connect for Google Drive, OneDrive, Local Host storage, or a Wi-Fi / LAN external hard disk.")
                        .size(10.5_f32)
                        .color(theme::TEXT_MUTED),
                )
                .wrap(),
            );
            ui.add_space(10.0_f32);

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0_f32;
                if draw_provider_card(
                    ui,
                    &ProviderCardSpec {
                        badge: "GD",
                        badge_color: Color32::from_rgb(80, 195, 130),
                        title: "Google Drive",
                        subtitle: "Gmail / Google Workspace Drive",
                        status_text: if g_found { "DETECTED" } else { "BROWSER" },
                        status_color: if g_found { green } else { theme::ACCENT_AMBER },
                        btn_label: if g_found { "Link Google Drive" } else { "Connect Google Drive" },
                        selected: state.cloud_provider == CloudProviderKind::GoogleDrive,
                    },
                    card_w,
                ) {
                    state.cloud_provider = CloudProviderKind::GoogleDrive;
                    state.connect_provider_one_click(DriveKind::GoogleDrive);
                }

                if draw_provider_card(
                    ui,
                    &ProviderCardSpec {
                        badge: "OD",
                        badge_color: blue,
                        title: "OneDrive",
                        subtitle: "Microsoft 365 / Personal OneDrive",
                        status_text: if od_found { "DETECTED" } else { "BROWSER" },
                        status_color: if od_found { green } else { theme::ACCENT_AMBER },
                        btn_label: if od_found { "Link OneDrive" } else { "Connect OneDrive" },
                        selected: state.cloud_provider == CloudProviderKind::OneDrive,
                    },
                    card_w,
                ) {
                    state.cloud_provider = CloudProviderKind::OneDrive;
                    state.connect_provider_one_click(DriveKind::OneDrive);
                }
            });
            ui.add_space(8.0_f32);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0_f32;
                if draw_provider_card(
                    ui,
                    &ProviderCardSpec {
                        badge: "LH",
                        badge_color: Color32::from_rgb(175, 180, 195),
                        title: "Local Host Storage",
                        subtitle: "Primary PC project library",
                        status_text: "ONLINE",
                        status_color: green,
                        btn_label: "Scan Local Folder",
                        selected: false,
                    },
                    card_w,
                ) {
                    state.cloud_provider = CloudProviderKind::LocalFolder;
                    state.cloud_folder = nle_core::paths::projects_dir().to_string_lossy().into_owned();
                    state.scan_cloud_folder();
                }

                if draw_provider_card(
                    ui,
                    &ProviderCardSpec {
                        badge: "LAN",
                        badge_color: theme::ACCENT_AMBER,
                        title: "Wi-Fi / Network HDD",
                        subtitle: "Router HDD, SMB, or UNC share",
                        status_text: "CUSTOM",
                        status_color: theme::TEXT_SECONDARY,
                        btn_label: "Configure Drive",
                        selected: state.cloud_provider == CloudProviderKind::LocalFolder,
                    },
                    card_w,
                ) {
                    state.cloud_provider = CloudProviderKind::LocalFolder;
                    state.cloud_status =
                        "Enter your Wi-Fi / SMB HDD path below (e.g. \\\\ROUTER\\Share or Z:\\Projects) and click Add Drive to Mesh.".to_owned();
                }
            });

            ui.add_space(10.0_f32);
            egui::Frame::NONE
                .fill(theme::BG_PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    let drive_kind = match state.cloud_provider {
                        CloudProviderKind::GoogleDrive => DriveKind::GoogleDrive,
                        CloudProviderKind::OneDrive => DriveKind::OneDrive,
                        _ => DriveKind::NetworkDrive,
                    };
                    egui::Grid::new("pm_drive_add_grid")
                        .num_columns(2)
                        .spacing(Vec2::new(10.0_f32, 6.0_f32))
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new("Drive Name").color(theme::TEXT_SECONDARY));
                            ui.add(
                                egui::TextEdit::singleline(&mut state.drive_name_input)
                                    .desired_width(field_w.min(260.0_f32))
                                    .hint_text("e.g. Studio Wi-Fi HDD"),
                            );
                            ui.end_row();
                            ui.label(egui::RichText::new("Path / Mount").color(theme::TEXT_SECONDARY));
                            ui.add(
                                egui::TextEdit::singleline(&mut state.cloud_folder)
                                    .desired_width(field_w)
                                    .hint_text("Local folder, synced Google Drive/OneDrive, or \\\\SERVER\\Share"),
                            );
                            ui.end_row();
                        });
                    ui.add_space(6.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Scan Folder").clicked() {
                            state.scan_cloud_folder();
                        }
                        if ui.button("Add Drive to Mesh").clicked() {
                            state.register_mesh_drive(drive_kind);
                        }
                    });
                });

            ui.add_space(6.0_f32);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&state.cloud_status)
                        .size(10.5_f32)
                        .color(theme::ACCENT_AMBER),
                )
                .wrap(),
            );

            ui.add_space(10.0_f32);
            ui.label(
                egui::RichText::new("Registered Mesh Drives")
                    .strong()
                    .size(11.5_f32)
                    .color(Color32::WHITE),
            );
            let drives = state
                .mesh_state
                .read()
                .map(|st| st.drives.clone())
                .unwrap_or_default();
            let mut remove_drive: Option<String> = None;
            egui::ScrollArea::horizontal()
                .id_salt("pm_drives_table_scroll")
                .show(ui, |ui| {
                    egui::Grid::new("pm_drives_table")
                        .striped(true)
                        .num_columns(5)
                        .spacing(Vec2::new(12.0_f32, 4.0_f32))
                        .show(ui, |ui| {
                            ui.strong("Name");
                            ui.strong("Type");
                            ui.strong("Status");
                            ui.strong("Path");
                            ui.strong("Action");
                            ui.end_row();
                            for d in &drives {
                                ui.label(egui::RichText::new(&d.name).size(10.5_f32));
                                ui.label(egui::RichText::new(d.kind.label()).size(10.0_f32).color(theme::TEXT_MUTED));
                                let st_col = if d.online { green } else { theme::ACCENT_AMBER };
                                ui.label(egui::RichText::new(&d.status).size(10.0_f32).color(st_col));
                                ui.label(egui::RichText::new(&d.root_path).monospace().size(9.5_f32));
                                if d.id == "local-host" {
                                    ui.label(egui::RichText::new("Core").size(10.0_f32).color(theme::TEXT_MUTED));
                                } else if ui.small_button("Remove").clicked() {
                                    remove_drive = Some(d.id.clone());
                                }
                                ui.end_row();
                            }
                        });
                });
            if let Some(did) = remove_drive
                && let Ok(mut st) = state.mesh_state.write()
            {
                let _ = st.apply_op("admin", MeshOp::RemoveDrive { drive_id: did });
            }

            if !state.cloud_projects.is_empty() {
                ui.add_space(10.0_f32);
                ui.label(
                    egui::RichText::new("Scanned Projects")
                        .strong()
                        .size(11.5_f32)
                        .color(theme::TEXT_SECONDARY),
                );
                for entry in &state.cloud_projects {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(&entry.name).color(theme::TEXT_PRIMARY));
                        if ui.small_button("Open").clicked() {
                            open_entry = Some(entry.clone());
                        }
                    });
                }
            }
        });
    open_entry
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_test_dir(tag: &str) -> Result<PathBuf, String> {
        let dir =
            std::env::temp_dir().join(format!("prismlab_pm_transfer_{tag}_{}", std::process::id()));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|err| err.to_string())?;
        }
        std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        Ok(dir)
    }

    #[test]
    fn export_default_path_avoids_source_collision() -> Result<(), String> {
        let dir = temp_test_dir("export_default")?;
        let source = dir.join("Project.plp.json");
        std::fs::write(&source, "{}").map_err(|err| err.to_string())?;

        let other_dir = dir.join("exports");
        let candidate = default_export_path(&source, &other_dir);
        assert_eq!(candidate, other_dir.join("Project.plp.json"));

        let same_dir_candidate = default_export_path(&source, &dir);
        assert_ne!(same_dir_candidate, source);
        assert_eq!(
            same_dir_candidate
                .file_name()
                .and_then(|name| name.to_str()),
            Some("Project_export.plp.json")
        );

        std::fs::remove_dir_all(&dir).map_err(|err| err.to_string())?;
        Ok(())
    }

    #[test]
    fn import_project_file_into_copies_and_validates() -> Result<(), String> {
        let dir = temp_test_dir("import")?;
        let source_dir = dir.join("source");
        let library_dir = dir.join("library");
        std::fs::create_dir_all(&source_dir).map_err(|err| err.to_string())?;

        let source = source_dir.join("Roundtrip.plp.json");
        let mut engine =
            nle_core::EditorEngine::new_empty_named("Roundtrip").map_err(|err| err.to_string())?;
        let expected_fps = engine.snapshot().project.timeline.fps;
        engine
            .save_project_atomic(&source)
            .map_err(|err| err.to_string())?;

        let first = import_project_file_into(&source, &library_dir)?;
        assert_eq!(first.name, "Roundtrip");
        assert_eq!(first.fps, expected_fps);
        assert!(Path::new(&first.path).is_file());
        assert_ne!(Path::new(&first.path), source.as_path());

        let second = import_project_file_into(&source, &library_dir)?;
        assert_ne!(first.path, second.path);
        let count = std::fs::read_dir(&library_dir)
            .map_err(|err| err.to_string())?
            .count();
        assert_eq!(count, 2);

        let managed = import_project_file_into(Path::new(&first.path), &library_dir)?;
        assert_eq!(managed.path, first.path);

        std::fs::remove_dir_all(&dir).map_err(|err| err.to_string())?;
        Ok(())
    }

    #[test]
    fn import_rejects_invalid_project_json_and_copy_refuses_overwrite() -> Result<(), String> {
        let dir = temp_test_dir("invalid")?;
        let bad = dir.join("bad.plp.json");
        std::fs::write(&bad, "not a project").map_err(|err| err.to_string())?;
        let library_dir = dir.join("library");
        let error = match import_project_file_into(&bad, &library_dir) {
            Ok(_) => return Err("invalid project JSON was accepted".to_owned()),
            Err(error) => error,
        };
        assert!(error.contains("not a valid PrismLab project"));

        let source = dir.join("source.json");
        let destination = dir.join("destination.json");
        std::fs::write(&source, "new").map_err(|err| err.to_string())?;
        std::fs::write(&destination, "keep").map_err(|err| err.to_string())?;
        assert!(copy_file_atomic(&source, &destination).is_err());
        let preserved = std::fs::read_to_string(&destination).map_err(|err| err.to_string())?;
        assert_eq!(preserved, "keep");

        std::fs::remove_dir_all(&dir).map_err(|err| err.to_string())?;
        Ok(())
    }
}
