// Panel - a container group box with optional header
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Margin, Stroke, Vec2};

pub struct Panel {
    pub label: String,
    pub border: bool,
    pub corner_radius: f32,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            label: String::new(),
            border: true,
            corner_radius: 4.0,
        }
    }
}

impl Panel {
    pub fn new(label: &str) -> Self {
        Self {
            label: label.to_owned(),
            border: true,
            corner_radius: 4.0,
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) -> egui::Response {
        let mut open = true;
        let (rect, _) = ui.allocator().allocate_before_extra(
            egui::vec2(0.0, 0.0),
            egui::Sense::click(),
            |rect| {
                egui::Frame::NONE
                    .fill(theme::BG_PANEL)
                    .stroke(if self.border { Stroke::new(1.0, theme::BORDER) } else { Stroke::NONE })
                    .corner_radius(CornerRadius::same(self.corner_radius))
                    .inner_margin(theme::Margin::symmetric(8, 2))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if !self.label.is_empty() {
                                ui.label(egui::RichText::new(&self.label).strong().size(13.0).color(theme::TEXT_PRIMARY));
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                // close button could go here
                            });
                        });
                        ui.separator();
                        ui.add_space(4.0);
                        // content is rendered after this call
                        ui.allocate_rect(rect, egui::Sense::focus())
                    })
            },
        );
        // Return the full panel rect including header
        let response = egui::Area::new(egui::Id::new("panel"))
            .fixed_order(false)
            .show_animated(false)
            .interact(ui.available_rect_before_wrap())
            .response;
        response
    }
}

/// Draw a panel with a header bar and content area
/// Usage: `Panel::new("Properties").show(ui, |ui| { /* UI content */ });`
pub fn panel(ui: &mut egui::Ui, label: &str, body: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    let mut panel = Panel::new(label);
    panel.show(ui)
}

// Convenience: draw a panel with header and body content
pub fn draw_panel(ui: &mut egui::Ui, label: &str, body: impl FnOnce(&mut egui::Ui)) {
    let response = panel(ui, label, body);
    // Ensure the response is processed
    _ = response;
}
