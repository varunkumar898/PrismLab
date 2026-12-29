// ToolButton - an icon-plus-label button with consistent styling and 6-state support
use eframe::egui::{self, Color32, CornerRadius, FontId, Stroke, Vec2};

/// A toolbar button with icon and label, supporting all 6 widget states
#[derive(Clone, Debug)]
pub struct ToolButton {
    pub label: String,
    pub tooltip: Option<String>,
    pub icon: Option<String>, // optional icon name/identifier
    pub pressed: bool,      // visual pressed state
    pub hovered: bool,      // visual hovered state
    pub focused: bool,      // visual focused state
    pub selected: bool,     // toggled/selected state
}

impl Default for ToolButton {
    fn default() -> Self {
        Self {
            label: String::new(),
            tooltip: None,
            icon: None,
            pressed: false,
            hovered: false,
            focused: false,
            selected: false,
        }
    }
}

impl ToolButton {
    /// Create a new toolbar button
    pub fn new(label: &str) -> Self {
        Self {
            label: label.to_owned(),
            ..Default::default()
        }
    }

    /// Set tooltip text (shown on hover)
    pub fn tooltip(mut self, text: &str) -> Self {
        self.tooltip = Some(text.to_owned());
        self
    }

    /// Set optional icon name
    pub fn icon(mut self, icon_name: &str) -> Self {
        self.icon = Some(icon_name.to_owned());
        self
    }

    /// Update visual states from egui input
    pub fn update_states(&mut self, hovered: bool, pressed: bool, focused: bool, selected: bool) {
        self.hovered = hovered;
        self.pressed = pressed;
        self.focused = focused;
        self.selected = selected;
    }

    /// Draw the button, returning whether it was clicked
    ///
    /// Supports all 6 states: normal, hovered, pressed, focused, disabled, selected
    pub fn ui(ui: &mut egui::Ui, &mut self) -> bool {
        let mut clicked = false;

        // Store state from egui interaction
        let response = ui.button(&self.label);
        self.hovered = response.hovered();
        self.pressed = response.pressed();
        self.focused = response.has_focus();
        self.selected = false; // Tool buttons don't typically have a "selected" state unless toggled

        // Show tooltip if set
        if let Some(tooltip) = &self.tooltip {
            response.on_hover_text(tooltip);
        }

        clicked = response.clicked();
        if clicked {
            self.pressed = true;
        }

        // ---- Draw custom visuals ----
        let (rect, _) = response;

        // Determine colors based on state
        let (bg_color, fg_color, stroke_color) = if self.pressed {
            // Pressed state
            (
                theme::ACCENT_BLUE,
                theme::TEXT_PRIMARY,
                theme::BORDER,
            )
        } else if self.hovered {
            // Hovered state
            (
                theme::ACCENT_AMBER,
                theme::TEXT_PRIMARY,
                theme::BORDER,
            )
        } else if self.focused {
            // Focused state
            (
                theme::ACCENT_CYAN,
                theme::TEXT_PRIMARY,
                theme::BORDER,
            )
        } else if self.selected {
            // Selected state (toggled on)
            (
                theme::SELECTED_ROW,
                theme::TEXT_PRIMARY,
                theme::BORDER,
            )
        } else {
            // Normal state
            (
                theme::BG_PANEL,
                theme::TEXT_PRIMARY,
                theme::BORDER,
            )
        };

        // Draw background
        ui.painter().rect_filled(rect, 3.0.into(), bg_color);
        ui.painter().rect_stroke(rect, 3.0.into(), Stroke::new(1.0, stroke_color));

        // Draw label on top
        let text_pos = rect.center() - egui::vec2(0.0, 0.0);
        ui.painter().text(
            text_pos,
            egui::Align2::CENTER_CENTER,
            &self.label,
            FontId::proportional(11.0),
            fg_color,
        );

        clicked
    }
}

/// Draw a toolbar row with multiple ToolButtons
///
/// Lays out buttons horizontally with consistent spacing.
/// Returns true if any button was clicked.
pub fn toolbar(ui: &mut egui::Ui, buttons: &mut [ToolButton]) -> bool {
    let mut any_clicked = false;
    ui.horizontal(|ui| {
        for button in buttons {
            if button.ui(ui) {
                any_clicked = true;
            }
            ui.add_space(2.0_f32);
        }
    });
    any_clicked
}

/// Pre-defined tool button groups for common UI patterns
#[derive(Clone, Debug)]
pub enum ToolbarGroup {
    /// Edit tool buttons (Selection, Blade, Split, etc.)
    EditTools,
    /// Transport controls (Play, JKL, etc.)
    Transport,
    /// Timeline operations (Snap, Linked, etc.)
    TimelineOps,
}

impl ToolbarGroup {
    /// Draw a toolbar group, returning whether any button was clicked
    pub fn ui(ui: &mut egui::Ui, group: &ToolbarGroup) -> bool {
        let mut any_clicked = false;
        match group {
            ToolbarGroup::EditTools => {
                // Selection tool
                let mut sel = ToolButton::new("Selection").tooltip("Selection tool (A)");
                any_clicked |= sel.ui(ui);
                ui.add_space(2.0);

                // Blade tool
                let mut blade = ToolButton::new("Blade").tooltip("Blade tool (B)");
                any_clicked |= blade.ui(ui);
                ui.add_space(2.0);

                // Split tool
                let mut split = ToolButton::new("Split").tooltip("Split at playhead [Ctrl+B]");
                any_clicked |= split.ui(ui);
            }
            ToolbarGroup::Transport => {
                // Play/pause
                let mut play = ToolButton::new("Play").tooltip("Play / Pause [Space]");
                any_clicked |= play.ui(ui);
                ui.add_space(2.0);

                // Shuttle reverse
                let mut rev = ToolButton::new("J").tooltip("Reverse Shuttle [J]");
                any_clicked |= rev.ui(ui);
                ui.add_space(2.0);

                // Shuttle forward
                let mut fwd = ToolButton::new("L").tooltip("Forward Shuttle [L]");
                any_clicked |= fwd.ui(ui);
            }
            ToolbarGroup::TimelineOps => {
                // Snapping
                let mut snap = ToolButton::new("Snapping [N]").tooltip("Toggle snapping [N]");
                any_clicked |= snap.ui(ui);
                ui.add_space(2.0);

                // Linked selection
                let mut link = ToolButton::new("Linked [Ctrl+Shift+L]").tooltip("Toggle linked selection");
                any_clicked |= link.ui(ui);
            }
        }
        any_clicked
    }
}

/// Convenience: draw a toolbar group from button labels and tooltips
pub fn toolbar_from_spec(ui: &mut egui::Ui, specs: &[(&'static str, &'static str)]) -> bool {
    // specs: (label, tooltip)
    let mut any_clicked = false;
    ui.horizontal(|ui| {
        for (label, tooltip) in specs {
            let mut btn = ToolButton::new(*label);
            if let Some(t) = *tooltip {
                btn = btn.tooltip(t);
            }
            if btn.ui(ui) {
                any_clicked = true;
            }
            ui.add_space(2.0_f32);
        }
    });
    any_clicked
}
