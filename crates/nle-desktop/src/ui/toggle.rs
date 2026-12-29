// Toggle - a button-style toggle supporting normal/hover/pressed/focused/disabled/selected states
use eframe::egui::{self, Color32, FontId, Sense, Stroke, Vec2};

/// A toggle button with consistent theming and full state support
#[derive(Clone, Debug, Default)]
pub struct Toggle {
    pub label: String,
    pub value: bool,        // current state (on/off)
    pub tooltip: Option<String>,
    pub disabled: bool,
    pub selected: bool,     // selected/toggled-on state
    pub pressed: bool,      // pressed-down visual state (mouse button held)
    pub hovered: bool,      // hovering state
    pub focused: bool,      // keyboard focus state
}

impl Toggle {
    /// Create a new toggle button
    pub fn new(label: &str, value: bool) -> Self {
        Self {
            label: label.to_owned(),
            value,
            ..Default::default()
        }
    }

    /// Set the toggle value and return whether it changed
    pub fn set_value(&mut self, new_value: bool) -> bool {
        let changed = self.value != new_value;
        self.value = new_value;
        changed
    }

    /// Toggle the current value
    pub fn toggle(&mut self) {
        self.value = !self.value;
    }

    /// Update all visual states from egui input
    pub fn update_states(&mut self, hovered: bool, pressed: bool, focused: bool, selected: bool) {
        self.hovered = hovered;
        self.pressed = pressed;
        self.focused = focused;
        self.selected = selected;
    }

    /// Draw the toggle button, returning whether it was clicked
    ///
    /// Supports all 6 states: normal, hovered, pressed, focused, disabled, selected
    /// The button appearance changes based on which state is active.
    pub fn ui(ui: &mut egui::Ui, &mut self) -> bool {
        let mut clicked = false;

        // Store the current state from egui
        let response = egui::selectable_label(&mut self.value, &self.label);
        self.hovered = response.hovered();
        self.pressed = response.pressed() && !self.value; // pressed only when not already toggled-on
        self.focused = response.has_focus();
        
        // "selected" state is the toggle value itself (on/off)
        self.selected = self.value;

        clicked = response.changed();
        if clicked {
            self.toggle();
        }

        // ---- Draw custom visuals on top of the egui selectable label ----
        let (rect, _) = response;

        // Determine colors based on the 6-state combination
        let (bg_color, fg_color, stroke_color) = if self.disabled {
            // Disabled state: muted appearance
            (
                Color32::from_rgb(50, 50, 58),       // BG_PANEL dim
                Color32::from_rgb(108, 110, 118),   // TEXT_MUTED
                Color32::from_rgb(62, 62, 70),      // BORDER dim
            )
        } else if self.pressed {
            // Pressed state: deeper appearance
            (
                Color32::from_rgb(72, 72, 84),       // active fill
                Color32::WHITE,
                Color32::from_rgb(120, 120, 134),   // active stroke
            )
        } else if self.focused {
            // Focused state: keyboard focus ring
            (
                Color32::from_rgb(62, 62, 72),       // focus fill
                Color32::WHITE,
                Color32::from_rgb(120, 120, 134),   // focus stroke
            )
        } else if self.hovered {
            // Hovered state: lift appearance
            (
                Color32::from_rgb(62, 62, 72),       // hover fill
                Color32::from_rgb(222, 222, 226),   // TEXT_PRIMARY
                Color32::from_rgb(120, 120, 134),   // hover stroke
            )
        } else if self.selected {
            // Selected state: toggled-on appearance
            (
                Color32::from_rgb(58, 58, 68),       // selected fill
                Color32::from_rgb(120, 120, 134),   // selected text
                Color32::from_rgb(120, 120, 134),   // selected stroke
            )
        } else {
            // Normal state: default appearance
            (
                Color32::from_rgb(33, 34, 38),       // BG_PANEL
                Color32::from_rgb(222, 222, 226),   // TEXT_PRIMARY
                Color32::from_rgb(18, 18, 21),       // BORDER
            )
        };

        // Draw background rect with state-appropriate colors
        ui.painter().rect_filled(rect, 3.0.into(), bg_color);
        ui.painter().rect_stroke(rect, 3.0.into(), Stroke::new(1.0, stroke_color));

        // Draw text on top with appropriate foreground color
        let text_pos = rect.center() - egui::vec2(0.0, 0.0);
        ui.painter().text(
            text_pos,
            egui::Align2::CENTER_CENTER,
            &self.label,
            FontId::proportional(12.0),
            fg_color,
        );

        clicked
    }
}

/// Draw a horizontal row of toggle buttons with consistent spacing
pub fn toggle_row(ui: &mut egui::Ui, toggles: &mut [Toggle]) -> bool {
    let mut any_clicked = false;
    ui.horizontal(|ui| {
        for toggle in toggles {
            if toggle.ui(ui) {
                any_clicked = true;
            }
            ui.add_space(4.0_f32);
        }
    });
    any_clicked
}

/// Pre-defined toggle groups for common UI patterns
#[derive(Clone, Debug)]
pub enum ToggleGroup {
    /// Snapping on/off
    Snapping,
    /// Linked selection on/off
    LinkedSelection,
    /// Track visibility (video/audio)
    TrackVisibility,
    /// Timeline zoom level
    ZoomLevel,
}

impl ToggleGroup {
    /// Draw a toggle group, returning whether any toggle was clicked
    ///
    /// Each group draws its specific toggles with appropriate labels.
    pub fn ui(ui: &mut egui::Ui, group: &ToggleGroup) -> bool {
        let mut any_clicked = false;
        match group {
            ToggleGroup::Snapping => {
                let mut snap = Toggle::new("Snapping [N]", false);
                any_clicked |= snap.ui(ui);
            }
            ToggleGroup::LinkedSelection => {
                let mut link = Toggle::new("Linked Sel [Ctrl+Shift+L]", false);
                any_clicked |= link.ui(ui);
            }
            ToggleGroup::TrackVisibility => {
                // Video and audio track visibility
                ui.horizontal(|ui| {
                    let mut video = Toggle::new("V", true);
                    any_clicked |= video.ui(ui);
                    ui.add_space(6.0);
                    let mut audio = Toggle::new("A", true);
                    any_clicked |= audio.ui(ui);
                });
            }
            ToggleGroup::ZoomLevel => {
                // Common zoom levels
                ui.horizontal(|ui| {
                    if ui.radio_button("Fit", true).clicked() {}
                    ui.add_space(4.0);
                    if ui.radio_button("1:1", false).clicked() {}
                    ui.add_space(4.0);
                    if ui.radio_button("2:1", false).clicked() {}
                });
            }
        }
        any_clicked
    }
}

/// Convenience: draw a toggle group and return whether any was clicked
pub fn toggle_group(ui: &mut egui::Ui, group: &ToggleGroup) -> bool {
    ToggleGroup::ui(ui, group)
}

/// Enum for widget gallery types (used by gallery.rs)
#[derive(Clone, Debug, PartialEq)]
enum WidgetType {
    Panel,
    ToolButton,
    Tabs,
    Toggle,
    SearchField,
}
