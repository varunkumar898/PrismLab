use crate::model::{Page, Tool};
use serde::{Deserialize, Serialize};

/// Normalized keyboard event accepted by the shortcut dispatcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyEvent {
    pub key: String,
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
}

/// High-level editor action resolved from a keyboard shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    SwitchPage { page: Page },
    TogglePlayPause,
    ShuttleReverse,
    ShuttleStop,
    ShuttleForward,
    StepFrame { delta: i64 },
    JumpEditPoint { forward: bool },
    JumpBoundary { to_end: bool },
    SelectTool { tool: Tool },
    SplitAtPlayhead,
    MarkIn,
    MarkOut,
    ClearMarks,
    AddMarker,
    DeleteClip { ripple: bool },
    Undo,
    Redo,
    ZoomToFit,
    ToggleViewerFocus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShortcutDoc {
    pub binding: &'static str,
    pub action: &'static str,
    pub category: &'static str,
}

/// Single source of truth for UI cheat-sheet display.
#[must_use]
pub fn shortcut_catalog() -> Vec<ShortcutDoc> {
    vec![
        ShortcutDoc {
            binding: "Shift+2",
            action: "Media Page",
            category: "Pages",
        },
        ShortcutDoc {
            binding: "Shift+3",
            action: "Cut Page",
            category: "Pages",
        },
        ShortcutDoc {
            binding: "Shift+4",
            action: "Edit Page",
            category: "Pages",
        },
        ShortcutDoc {
            binding: "Shift+5",
            action: "Fusion Page",
            category: "Pages",
        },
        ShortcutDoc {
            binding: "Shift+6",
            action: "Color Page",
            category: "Pages",
        },
        ShortcutDoc {
            binding: "Shift+7",
            action: "Fairlight Page",
            category: "Pages",
        },
        ShortcutDoc {
            binding: "Shift+8",
            action: "Deliver Page",
            category: "Pages",
        },
        ShortcutDoc {
            binding: "Shift+9",
            action: "Pixel Lab Page",
            category: "Pages",
        },
        ShortcutDoc {
            binding: "Space",
            action: "Play / Pause",
            category: "Transport",
        },
        ShortcutDoc {
            binding: "J / K / L",
            action: "Reverse / Stop / Forward Shuttle",
            category: "Transport",
        },
        ShortcutDoc {
            binding: "Left / Right",
            action: "Step Frame -1 / +1",
            category: "Transport",
        },
        ShortcutDoc {
            binding: "Up / Down",
            action: "Prev / Next Edit Point",
            category: "Transport",
        },
        ShortcutDoc {
            binding: "Home / End",
            action: "Timeline Start / End",
            category: "Transport",
        },
        ShortcutDoc {
            binding: "A",
            action: "Selection Tool",
            category: "Edit",
        },
        ShortcutDoc {
            binding: "B",
            action: "Blade Tool",
            category: "Edit",
        },
        ShortcutDoc {
            binding: "Ctrl+B",
            action: "Split Clip at Playhead",
            category: "Edit",
        },
        ShortcutDoc {
            binding: "I / O",
            action: "Mark In / Out",
            category: "Edit",
        },
        ShortcutDoc {
            binding: "Alt+X",
            action: "Clear In / Out Marks",
            category: "Edit",
        },
        ShortcutDoc {
            binding: "M",
            action: "Add Marker",
            category: "Edit",
        },
        ShortcutDoc {
            binding: "Delete / Backspace",
            action: "Lift / Ripple Delete",
            category: "Edit",
        },
        ShortcutDoc {
            binding: "Ctrl+Z / Ctrl+Shift+Z",
            action: "Undo / Redo",
            category: "History",
        },
        ShortcutDoc {
            binding: "Shift+Z",
            action: "Zoom to Fit",
            category: "View",
        },
        ShortcutDoc {
            binding: "Q",
            action: "Toggle Source / Timeline Viewer",
            category: "View",
        },
    ]
}

/// Resolves a normalized [`KeyEvent`] into a concrete editor [`Action`].
#[must_use]
pub fn resolve_shortcut(event: &KeyEvent) -> Option<Action> {
    let key = event.key.to_ascii_lowercase();

    // Ctrl shortcuts first.
    if event.ctrl && !event.alt {
        return match (key.as_str(), event.shift) {
            ("b", false) => Some(Action::SplitAtPlayhead),
            ("z", false) => Some(Action::Undo),
            ("z", true) | ("y", false) => Some(Action::Redo),
            _ => None,
        };
    }

    // Alt shortcuts.
    if event.alt && !event.ctrl {
        return match key.as_str() {
            "x" => Some(Action::ClearMarks),
            _ => None,
        };
    }

    // Shift shortcuts (including Shifted number symbols sent by some browsers/OSes).
    if event.shift && !event.ctrl && !event.alt {
        match key.as_str() {
            "2" | "@" => return Some(Action::SwitchPage { page: Page::Media }),
            "3" | "#" => return Some(Action::SwitchPage { page: Page::Cut }),
            "4" | "$" => return Some(Action::SwitchPage { page: Page::Edit }),
            "5" | "%" => return Some(Action::SwitchPage { page: Page::Fusion }),
            "6" | "^" => return Some(Action::SwitchPage { page: Page::Color }),
            "7" | "&" => {
                return Some(Action::SwitchPage {
                    page: Page::Fairlight,
                });
            }
            "8" | "*" => {
                return Some(Action::SwitchPage {
                    page: Page::Deliver,
                });
            }
            "9" | "(" => {
                return Some(Action::SwitchPage {
                    page: Page::Plugins,
                });
            }
            "z" => return Some(Action::ZoomToFit),
            _ => {}
        }
    }

    // Plain single-key bindings.
    if !event.ctrl && !event.alt && !event.shift {
        return match key.as_str() {
            " " | "space" => Some(Action::TogglePlayPause),
            "j" => Some(Action::ShuttleReverse),
            "k" => Some(Action::ShuttleStop),
            "l" => Some(Action::ShuttleForward),
            "arrowleft" | "left" => Some(Action::StepFrame { delta: -1 }),
            "arrowright" | "right" => Some(Action::StepFrame { delta: 1 }),
            "arrowup" | "up" => Some(Action::JumpEditPoint { forward: false }),
            "arrowdown" | "down" => Some(Action::JumpEditPoint { forward: true }),
            "home" => Some(Action::JumpBoundary { to_end: false }),
            "end" => Some(Action::JumpBoundary { to_end: true }),
            "a" => Some(Action::SelectTool { tool: Tool::Select }),
            "b" => Some(Action::SelectTool { tool: Tool::Blade }),
            "i" => Some(Action::MarkIn),
            "o" => Some(Action::MarkOut),
            "m" => Some(Action::AddMarker),
            "delete" => Some(Action::DeleteClip { ripple: false }),
            "backspace" => Some(Action::DeleteClip { ripple: true }),
            "q" => Some(Action::ToggleViewerFocus),
            _ => None,
        };
    }

    None
}
