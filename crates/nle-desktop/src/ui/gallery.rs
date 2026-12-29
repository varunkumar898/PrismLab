// Gallery - shows every widget in every state for design system verification
use eframe::egui;
use std::sync::Arc;

use crate::theme;
use crate::ui::panel::*;
use crate::ui::toolbar::*;
use crate::ui::tabs::*;
use crate::ui::toggle::*;
use crate::ui::search_field::;

/// Widget gallery state - tracks which widget and state to display
#[derive(Clone, Debug)]
pub struct GalleryState {
    pub show: bool,
    pub current_widget: WidgetType,
    pub show_states: bool, // whether to show all widget states simultaneously
    pub state_descriptions: [&'static str; 6], // human-readable state names in order
}

/// Build and show the widget gallery window
pub fn show_gallery(ctx: &egui::Context, state: &mut GalleryState) {
    egui::Window::new("Widget Gallery")
        .open(&mut state.show)
        .resizable(true)
        .fixed_order(false)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                // Left panel: widget selector
                ui.vertical(|ui| {
                    ui.heading("Widgets");
                    ui.separator();
                    
                    if ui.selectable_label(false, "Panel").clicked() {
                        state.current_widget = WidgetType::Panel;
                        state.state_descriptions = [
                            "normal",     // 0: default appearance, no interaction
                            "hovered",    // 1: pointer hovering over widget
                            "pressed",    // 2: mouse button down
                            "focused",    // 3: keyboard focus (Tab/Enter)
                            "disabled",   // 4: interactive but muted/grayed out
                            "selected",   // 5: toggled/active state
                        ];
                    }
                    if ui.selectable_label(false, "ToolButton").clicked() {
                        state.current_widget = WidgetType::ToolButton;
                        state.state_descriptions = [
                            "normal",          // default button appearance
                            "hovered",       // pointer hovering
                            "pressed",       // mouse button down
                            "focused",       // keyboard focus (accesskey)
                            "disabled",      // muted/interactive-off state
                            "selected",      // toggled/active on state
                        ];
                    }
                    if ui.selectable_label(false, "Toggle").clicked() {
                        state.current_widget = WidgetType::Toggle;
                        state.state_descriptions = [
                            "normal",          // toggle button at rest / off
                            "hovered",       // pointer hovering over toggle
                            "pressed",       // mouse button down on toggle
                            "focused",       // keyboard focus (Space activates)
                            "disabled",      // grayed-out/read-only toggle
                            "selected",      // toggle switched / on state
                        ];
                    }
                    if ui.selectable_label(false, "SearchField").clicked() {
                        state.current_widget = WidgetType::SearchField;
                        state.state_descriptions = [
                            "normal",              // empty field with placeholder text
                            "hovered",             // pointer hovering over field
                            "pressed",             // mouse clicking inside field
                            "focused",             // cursor blinking inside field
                            "disabled",            // grayed-out/read-only field
                            "selected",            // text highlighted / select-all
                        ];
                    }
                    if ui.selectable_label(false, "Tabs").clicked() {
                        state.current_widget = WidgetType::Tabs;
                        state.state_descriptions = [
                            "normal", // default tab bar, no tab selected/highlighted
                        ];
                    }
                    
                    ui.separator();
                    ui.checkbox(&mut state.show_states, "Show all 6 states simultaneously");
                    if state.show_states {
                        ui.label("State order: normal · hovered · pressed · focused · disabled · selected");
                        ui.label("All widgets must render these 6 states per the design system");
                    }
                });
                
                // Right panel: widget demonstration
                ui.vertical(|ui| {
                    ui.heading("Demonstration");
                    ui.separator();
                    
                    match state.current_widget {
                        WidgetType::Panel => show_panel_gallery(ui, &state.state_descriptions),
                        WidgetType::ToolButton => show_toolbar_gallery(ui, &state.state_descriptions),
                        WidgetType::Tabs => show_tabs_gallery(ui, &state.state_descriptions),
                        WidgetType::Toggle => show_toggle_gallery(ui, &state.state_descriptions),
                        WidgetType::SearchField => show_search_field_gallery(ui, &state.state_descriptions),
                    }
                    
                    if state.show_states {
                        ui.separator();
                        ui.heading("Widget States");
                        ui.label("Order: normal · hovered · pressed · focused · disabled · selected");
                        ui.label("Each widget type must render all 6 states correctly");
                    }
                });
            });
        });
}

/// Helper: return human-readable state name at given index
fn state_label(idx: usize, state_descriptions: &[&'static str]) -> String {
    if idx < state_descriptions.len() {
        state_descriptions[idx].to_owned()
    } else {
        "unknown".to_owned()
    }
}

/// Panel gallery demonstration with state labels and visual indicators
fn show_panel_gallery(ui: &mut egui::Ui, state_descriptions: &[&'static str]) {
    ui.label("Panel widget demonstrates a grouped container with optional header");
    ui.label(format!("State {}: {}", 0, state_label(0, state_descriptions)));
    
    // Visual bar showing all 6 states
    ui.horizontal(|ui| {
        for (i, desc) in state_descriptions.iter().enumerate() {
            let color = if i == 0 { Color32::from_rgb(76, 168, 122) } else { Color32::from_rgb(108, 110, 118) };
            ui.colored_rect(egui::Rect::from_min_size(
                ui.min + egui::vec2(i as f32 * 14.0, 4.0),
                egui::vec2(12.0, 12.0),
            ), color);
            ui.label(desc).color(Color32::from_rgb(255, 255, 255));
        }
    });
    
    Panel::new("Properties").show(ui);
    ui.add_space(8.0);
    Panel::new("Timeline").show(ui);
    ui.add_space(8.0);
    Panel::new("Effects").show(ui);
}

/// ToolButton gallery demonstration with state labels
fn show_toolbar_gallery(ui: &mut egui::Ui, state_descriptions: &[&'static str]) {
    ui.label("ToolButton demonstrates icon-plus-label buttons");
    ui.label(format!("State {}: {}", 0, state_label(0, state_descriptions)));
    
    // Visual indication of all 6 states
    ui.horizontal(|ui| {
        for (i, desc) in state_descriptions.iter().enumerate() {
            let (bg, fg) = match i {
                0 => (Color32::from_rgb(33, 34, 38), Color32::from_rgb(222, 222, 226)),   // normal
                1 => (Color32::from_rgb(62, 62, 72), Color32::from_rgb(222, 222, 226)),   // hovered
                2 => (Color32::from_rgb(72, 72, 84), Color32::WHITE),                     // pressed
                3 => (Color32::from_rgb(62, 62, 72), Color32::WHITE),                     // focused
                4 => (Color32::from_rgb(50, 50, 58), Color32::from_rgb(160, 162, 170)),   // disabled
                5 => (Color32::from_rgb(58, 58, 68), Color32::from_rgb(120, 120, 134)), // selected
                _ => (Color32::from_rgb(33, 34, 38), Color32::from_rgb(222, 222, 226)),
            };
            ui.colored_rect(egui::Rect::from_min_size(ui.min + egui::vec2(i as f32 * 12.0, 2.0), egui::vec2(10.0, 20.0)), bg);
            ui.label(desc).color(fg);
        }
    });
    
    let mut cut_btn = ToolButton::new("Cut").tooltip("Cut clip (Ctrl+X)");
    cut_btn.ui(ui);
    
    ui.add_space(8.0);
    
    let mut select_btn = ToolButton::new("Selection").tooltip("Selection tool (A)");
    select_btn.ui(ui);
    
    ui.add_space(8.0);
    
    let mut blade_btn = ToolButton::new("Blade").tooltip("Blade tool (B)");
    blade_btn.ui(ui);
}

/// Tabs gallery demonstration with state labels
fn show_tabs_gallery(ui: &mut egui::Ui, state_descriptions: &[&'static str]) {
    ui.label("Tabs demonstrates tabbed interface");
    ui.label(format!("State {}: {}", 0, state_label(0, state_descriptions)));
    
    // Visual tabs indicator
    ui.horizontal(|ui| {
        for (i, desc) in state_descriptions.iter().enumerate() {
            ui.colored_rect(egui::Rect::from_min_size(ui.min + egui::vec2(i as f32 * 80.0, 0.0), egui::vec2(76.0, 30.0)), Color32::from_rgb(50, 50, 58));
            ui.label(desc).color(Color32::from_rgb(160, 162, 170));
        }
    });
    
    egui::TabBar::new(&["Timeline", "Track", "Clip", "Keyframes"])
        .selected_index(&mut 0)
        .show(ui);
}

/// Toggle gallery demonstration with state labels
fn show_toggle_gallery(ui: &mut egui::Ui, state_descriptions: &[&'static str]) {
    ui.label("Toggle demonstrates stateful buttons");
    ui.label(format!("State {}: {}", 0, state_label(0, state_descriptions)));
    
    // Visual toggle states
    ui.horizontal(|ui| {
        for (i, desc) in state_descriptions.iter().enumerate() {
            let (bg, fg) = match i {
                0 => (Color32::from_rgb(33, 34, 38), Color32::from_rgb(222, 222, 226)),   // normal
                1 => (Color32::from_rgb(62, 62, 72), Color32::from_rgb(222, 222, 226)),   // hovered
                2 => (Color32::from_rgb(72, 72, 84), Color32::WHITE),                     // pressed
                3 => (Color32::from_rgb(62, 62, 72), Color32::WHITE),                     // focused
                4 => (Color32::from_rgb(50, 50, 58), Color32::from_rgb(160, 162, 170)),   // disabled
                5 => (Color32::from_rgb(58, 58, 68), Color32::from_rgb(120, 120, 134)), // selected
                _ => (Color32::from_rgb(33, 34, 38), Color32::from_rgb(222, 222, 226)),
            };
            ui.colored_rect(egui::Rect::from_min_size(ui.min + egui::vec2(i as f32 * 10.0, 0.0), egui::vec2(8.0, 20.0)), bg);
            ui.label(desc).color(fg);
        }
    });
    
    let mut snap_toggle = Toggle::new("Snapping", false);
    snap_toggle.ui(ui);
    
    ui.add_space(4.0);
    
    let mut link_toggle = Toggle::new("Linked Selection", false);
    link_toggle.ui(ui);
    
    ui.add_space(4.0);
    
    let mut mono_toggle = Toggle::new("Monochrome", true);
    mono_toggle.ui(ui);
}

/// SearchField gallery demonstration with state labels
fn show_search_field_gallery(ui: &mut egui::Ui, state_descriptions: &[&'static str]) {
    ui.label("SearchField demonstrates text filtering");
    ui.label(format!("State {}: {}", 0, state_label(0, state_descriptions)));
    
    // Visual search field states
    ui.horizontal(|ui| {
        for (i, desc) in state_descriptions.iter().enumerate() {
            let (bg, fg) = match i {
                0 => (Color32::from_rgb(33, 34, 38), Color32::from_rgb(222, 222, 226)),   // normal
                1 => (Color32::from_rgb(62, 62, 72), Color32::from_rgb(222, 222, 226)),   // hovered
                2 => (Color32::from_rgb(72, 72, 84), Color32::WHITE),                     // pressed
                3 => (Color32::from_rgb(62, 62, 72), Color32::WHITE),                     // focused
                4 => (Color32::from_rgb(50, 50, 58), Color32::from_rgb(160, 162, 170)),   // disabled
                5 => (Color32::from_rgb(58, 58, 68), Color32::from_rgb(120, 120, 134)), // selected
                _ => (Color32::from_rgb(33, 34, 38), Color32::from_rgb(222, 222, 226)),
            };
            ui.colored_rect(egui::Rect::from_min_size(ui.min + egui::vec2(i as f32 * 10.0, 0.0), egui::vec2(8.0, 20.0)), bg);
            ui.label(desc).color(fg);
        }
    });
    
    let mut search_text = String::new();
    SearchField::new("Filter clips...").ui(ui, &mut search_text);
    ui.label(format!("Results: displaying clips matching '{}'", search_text));
}

/// Colored rect helper using egui painter
trait UiColoredRect {
    fn colored_rect(&mut self, rect: egui::Rect, color: egui::Color32);
}

impl UiColoredRect for egui::Ui {
    fn colored_rect(&mut self, rect: egui::Rect, color: egui::Color32) {
        self.painter().rect_filled(rect, 0.0, color);
    }
}

/// Enum for widget gallery types
#[derive(Clone, Debug, PartialEq)]
enum WidgetType {
    Panel,
    ToolButton,
    Tabs,
    Toggle,
    SearchField,
}
