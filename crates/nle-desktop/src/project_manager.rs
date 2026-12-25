use crate::theme;
use eframe::egui::{self, Color32, CornerRadius, Stroke, Vec2};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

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
    pub new_name: String,
    pub search: String,
    pub projects: Vec<ProjectEntry>,
    pub selected_idx: Option<usize>,
    pub index_path: PathBuf,
}

impl ProjectManagerState {
    pub fn load() -> Self {
        let index_path = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .map(|p| p.join("PrismLab").join("projects.json"))
            .unwrap_or_else(|| PathBuf::from("projects_index.json"));

        let projects: Vec<ProjectEntry> = std::fs::read_to_string(&index_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        Self {
            open: true,
            new_name: String::new(),
            search: String::new(),
            projects,
            selected_idx: None,
            index_path,
        }
    }

    pub fn save_index(&self) {
        if let Some(parent) = self.index_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.projects) {
            let _ = std::fs::write(&self.index_path, json);
        }
    }

    pub fn create_project(&mut self, name: &str) -> ProjectEntry {
        let clean = if name.trim().is_empty() {
            format!("Untitled Project {}", self.projects.len() + 1)
        } else {
            name.trim().to_owned()
        };
        let entry = ProjectEntry {
            name: clean.clone(),
            path: format!("{clean}.ffp.json"),
            fps: 24,
            resolution: "1920x1080".to_owned(),
        };
        self.projects.insert(0, entry.clone());
        self.selected_idx = Some(0);
        self.new_name.clear();
        self.save_index();
        entry
    }
}

pub enum PmAction {
    OpenProject(ProjectEntry),
    Close,
}

/// Renders the centered ~75%-screen Project Manager modal over a dimmed backdrop.
pub fn draw_project_manager(ctx: &egui::Context, state: &mut ProjectManagerState) -> Option<PmAction> {
    if !state.open {
        return None;
    }

    let screen = ctx.screen_rect();
    let mut action = None;

    // Subtle dark scrim behind modal
    egui::Area::new(egui::Id::new("pm_scrim"))
        .fixed_pos(screen.min)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
            ui.painter().rect_filled(
                rect,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(10, 10, 12, 185),
            );
        });

    let modal_w = (screen.width() * 0.75_f32).clamp(560.0_f32, 1120.0_f32);
    let modal_h = (screen.height() * 0.75_f32).clamp(380.0_f32, 720.0_f32);

    egui::Window::new("Project Manager")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(modal_w, modal_h))
        .order(egui::Order::Foreground)
        .frame(
            egui::Frame::NONE
                .fill(theme::BG_PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_STRONG))
                .corner_radius(CornerRadius::same(3))
                .inner_margin(egui::Margin::same(12)),
        )
        .show(ctx, |ui| {
            // Top bar: Title | Local | Search | Close
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Project Manager")
                        .strong()
                        .size(13.5_f32)
                        .color(Color32::WHITE),
                );
                ui.separator();
                let _ = ui.selectable_label(true, "Local")
                    .on_hover_text("Projects stored locally on this device");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("×").on_hover_text("Close Project Manager").clicked() {
                        state.open = false;
                        action = Some(PmAction::Close);
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut state.search)
                            .desired_width(180.0_f32)
                            .hint_text("Search projects..."),
                    );
                });
            });

            ui.separator();

            // Project Table Area
            let table_h = (modal_h - 110.0_f32).max(200.0_f32);
            egui::ScrollArea::vertical()
                .id_salt("pm_projects_scroll")
                .max_height(table_h)
                .show(ui, |ui| {
                    let q = state.search.to_ascii_lowercase();
                    let matches: Vec<(usize, ProjectEntry)> = state
                        .projects
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| q.is_empty() || p.name.to_ascii_lowercase().contains(&q))
                        .map(|(i, p)| (i, p.clone()))
                        .collect();

                    if matches.is_empty() {
                        ui.add_space(56.0_f32);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                egui::RichText::new("No saved projects yet")
                                    .strong()
                                    .size(13.5_f32)
                                    .color(theme::TEXT_MUTED),
                            );
                            ui.label(
                                egui::RichText::new("Enter a name below and click New Project to open a fresh workspace.")
                                    .size(11.0_f32)
                                    .color(theme::TEXT_MUTED),
                            );
                        });
                    } else {
                        egui::Grid::new("pm_table")
                            .striped(true)
                            .num_columns(4)
                            .min_col_width(110.0_f32)
                            .show(ui, |ui| {
                                ui.strong("Project Name");
                                ui.strong("Resolution");
                                ui.strong("FPS");
                                ui.strong("Action");
                                ui.end_row();
                                let mut delete_idx: Option<usize> = None;
                                for (idx, entry) in matches {
                                    let is_sel = state.selected_idx == Some(idx);
                                    let resp = ui.selectable_label(is_sel, &entry.name)
                                        .on_hover_text("Click to select, double-click to open");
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
                                        if ui.small_button("Open").on_hover_text("Open this project in workspace").clicked() {
                                            state.open = false;
                                            action = Some(PmAction::OpenProject(entry));
                                        }
                                        if ui.small_button("Delete").on_hover_text("Remove this project from the list").clicked() {
                                            delete_idx = Some(idx);
                                        }
                                    });
                                    ui.end_row();
                                }
                                if let Some(di) = delete_idx {
                                    state.projects.remove(di);
                                    state.selected_idx = None;
                                    state.save_index();
                                }
                            });
                    }
                });

            ui.separator();

            // Bottom Create / Open bar
            ui.horizontal(|ui| {
                let name_resp = ui.add(
                    egui::TextEdit::singleline(&mut state.new_name)
                        .desired_width(220.0_f32)
                        .hint_text("New project name..."),
                );
                let enter_pressed = name_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let new_btn = egui::Button::new(
                    egui::RichText::new("New Project")
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(theme::ACCENT_RED)
                .stroke(Stroke::NONE);
                if enter_pressed || ui.add(new_btn).on_hover_text("Create a fresh empty project and open it (Enter)").clicked() {
                    let created = state.create_project(&state.new_name.clone());
                    state.open = false;
                    action = Some(PmAction::OpenProject(created));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(idx) = state.selected_idx
                        && let Some(entry) = state.projects.get(idx).cloned()
                        && ui.button("Open Selected").clicked()
                    {
                        state.open = false;
                        action = Some(PmAction::OpenProject(entry));
                    }
                });
            });
        });

    action
}
