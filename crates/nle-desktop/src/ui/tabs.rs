// Tabs - a tab bar with selectable tabs, supporting multiple states
use eframe::egui::{self, Color32, FontId, Sense, Stroke, TabBar, TabIndex, Vec2};

/// A tab bar with labeled tabs
pub struct Tabs {
    pub tabs: Vec<String>,
    pub selected: usize,
    pub animate: bool,
}

impl Default for Tabs {
    fn default() -> Self {
        Self {
            tabs: vec![],
            selected: 0,
            animate: true,
        }
    }
}

impl Tabs {
    pub fn new(tabs: impl Into<Vec<String>>) -> Self {
        Self {
            tabs: tabs.into(),
            ..Default::default()
        }
    }

    /// Select tab by index (clamped)
    pub fn select(&mut self, idx: usize) {
        self.selected = idx.min(self.tabs.len().saturating_sub(1));
    }

    /// Select tab by name
    pub fn select_name(&mut self, name: &str) {
        if let Some(pos) = self.tabs.iter().position(|t| t == name) {
            self.selected = pos;
        }
    }

    /// Draw the tab bar, returning the index of the clicked tab
    pub fn ui(ui: &mut egui::Ui) -> usize {
        let mut selected = self.selected;
        
        egui::TabBar::new(&self.tabs)
            .selected_index(&mut selected)
            .animate(self.animate)
            .show(ui);
        
        selected
    }
}

/// Convenience: draw tabs and return the selected index
pub fn tabs(ui: &mut egui::Ui, labels: &[&str], selected: usize) -> usize {
    let mut selected = selected;
    egui::TabBar::new(labels)
        .selected_index(&mut selected)
        .show(ui);
    selected
}
