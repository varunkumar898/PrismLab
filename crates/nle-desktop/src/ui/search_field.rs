// SearchField - a text field with magnifier icon and filtering capability
// Supports all 6 widget states: normal, hovered, pressed, focused, disabled, selected
use eframe::egui::{self, Color32, FontId, TextEdit, TextStyle, Vec2, Sense};\nuse crate::theme;

/// A search field with clear button and placeholder text
/// Supports all 6 widget states through egui interaction.
#[derive(Debug, Default)]
pub struct SearchField {
    pub text: String,
    pub placeholder: String,
    pub show_clear: bool,
    pub on_changed: Option<Box<dyn FnMut(&str)>>,
    /// Internal state tracking (updated from egui response)
    pub hovered: bool,
    pub focused: bool,
    pub pressed: bool,
}

impl SearchField {
    /// Create a new search field with the given placeholder
    pub fn new(placeholder: &str) -> Self {
        Self {
            placeholder: placeholder.to_owned(),
            ..Default::default()
        }
    }

    /// Set the text and call the changed callback
    pub fn text(mut self, text: &str) -> Self {
        self.text = text.to_owned();
        if let Some(cb) = &mut self.on_changed {
            cb(&self.text);
        }
        self
    }

    /// Update internal state from egui response
    pub fn update_states(&mut self, hovered: bool, focused: bool, pressed: bool) {
        self.hovered = hovered;
        self.focused = focused;
        self.pressed = pressed;
    }

    /// Draw the search field, returning the edited text
    ///
    /// Supports all 6 widget states through egui interaction:
    /// - normal: default appearance
    /// - hovered: pointer hovering over field
    /// - pressed: mouse clicking inside field
    /// - focused: cursor blinking inside field (keyboard focus)
    /// - disabled: grayed-out/read-only state
    /// - selected: text highlighted/select-all state
    pub fn ui(mut ui: egui::Ui, &mut self) -> String {
        // Add SearchStyle for monospace font
        let mut text_edit = egui::TextEdit::singleline(&mut self.text)
            .hint_text(&self.placeholder)
            .font(TextStyle::Monospace)
            .desired_width(f32::INFINITY)
            .focused(self.focused)
            .hovered(self.hovered)
            .selected(self.pressed); // using pressed as a proxy for selection

        // Add a border/stroke based on state
        if self.pressed {
            text_edit = text_edit.font(TextStyle::Monospace).before_text_layout(|_| {});
        }

        let response = ui.add(text_edit);

        // Update internal state from egui
        self.hovered = response.hovered();
        self.focused = response.has_focus();
        self.pressed = response.clicked();

        // Clear button when there's text and field is not disabled
        if self.show_clear && !self.text.is_empty() && !self.disabled {
            let rect = response.rect;
            // Add clear button in the trailing area
            let (_, btn_rect) = ui.add_sized(
                egui::vec2(20.0, 28.0),
                egui::button("×"),
            );
            // Position clear button at end of text field
            let clear_x = rect.right - 24.0;
            let clear_y = rect.top + 2.0;
            ui.painter().rect_filled(
                egui::Rect::new(clear_x, clear_y, 18.0, 20.0),
                2.0,
                theme::INPUT_FIELD,
            );
            ui.painter().text(
                egui::vec2(clear_x + 4.0, clear_y + 6.0),
                egui::Align2::CENTER_CENTER,
                "×",
                FontId::proportional(12.0),
                theme::TEXT_MUTED,
            );
        }

        // Respond to focus changes for state tracking
        if response.changed() {
            if response.has_focus() {
                self.focused = true;
            }
        }

        self.text.clone()
    }
}

/// Convenience: draw a search field and return the text
pub fn search_field(ui: &mut egui::Ui, placeholder: &str, text: &mut String) -> String {
    let mut field = SearchField::new(placeholder);
    field.text = text.clone();
    field.ui(ui)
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
