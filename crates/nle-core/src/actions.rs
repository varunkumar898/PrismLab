use serde::{Deserialize, Serialize};

/// Permission policy controlling whether an assistant agent may invoke an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionPermission {
    /// Agent may run the action without prompting.
    Allow,
    /// Agent must ask the user for confirmation first.
    Ask,
    /// Agent is never permitted to run the action automatically.
    Never,
}

/// Shared metadata descriptor for a user- and agent-invocable editor action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ActionDescriptor {
    pub id: &'static str,
    pub name: &'static str,
    pub tooltip: &'static str,
    pub shortcut: &'static str,
    pub icon_key: &'static str,
    pub accessible_name: &'static str,
    pub permission: ActionPermission,
    pub agent_tool: &'static str,
}

/// Canonical registry of editor actions shared by menus, toolbars, shortcuts, and agents.
pub const ACTION_REGISTRY: &[ActionDescriptor] = &[
    ActionDescriptor {
        id: "cut",
        name: "Cut",
        tooltip: "Cut the selected clip from the timeline",
        shortcut: "Ctrl+X",
        icon_key: "edit.cut",
        accessible_name: "Cut selected clip",
        permission: ActionPermission::Allow,
        agent_tool: "timeline_cut",
    },
    ActionDescriptor {
        id: "trim",
        name: "Trim",
        tooltip: "Trim the start or end edge of a clip",
        shortcut: "T",
        icon_key: "edit.trim",
        accessible_name: "Trim clip edge",
        permission: ActionPermission::Allow,
        agent_tool: "timeline_trim",
    },
    ActionDescriptor {
        id: "split",
        name: "Split",
        tooltip: "Split the clip at the playhead",
        shortcut: "Ctrl+B",
        icon_key: "edit.split",
        accessible_name: "Split clip at playhead",
        permission: ActionPermission::Allow,
        agent_tool: "timeline_split",
    },
    ActionDescriptor {
        id: "ripple",
        name: "Ripple Edit",
        tooltip: "Trim a clip and shift later clips to close or open space",
        shortcut: "Backspace",
        icon_key: "edit.ripple",
        accessible_name: "Ripple edit timeline",
        permission: ActionPermission::Allow,
        agent_tool: "timeline_ripple",
    },
    ActionDescriptor {
        id: "slip",
        name: "Slip",
        tooltip: "Slide the visible media inside a clip without moving its edges",
        shortcut: "Y",
        icon_key: "edit.slip",
        accessible_name: "Slip clip content",
        permission: ActionPermission::Allow,
        agent_tool: "timeline_slip",
    },
    ActionDescriptor {
        id: "slide",
        name: "Slide",
        tooltip: "Move a clip along the timeline while adjusting neighboring clips",
        shortcut: "U",
        icon_key: "edit.slide",
        accessible_name: "Slide clip position",
        permission: ActionPermission::Allow,
        agent_tool: "timeline_slide",
    },
    ActionDescriptor {
        id: "speed",
        name: "Speed",
        tooltip: "Change playback speed or reverse a clip",
        shortcut: "Ctrl+R",
        icon_key: "edit.speed",
        accessible_name: "Change clip speed",
        permission: ActionPermission::Allow,
        agent_tool: "clip_speed",
    },
    ActionDescriptor {
        id: "crop",
        name: "Crop",
        tooltip: "Crop the left, right, top, or bottom edges of a clip",
        shortcut: "",
        icon_key: "video.crop",
        accessible_name: "Crop video frame",
        permission: ActionPermission::Allow,
        agent_tool: "clip_crop",
    },
    ActionDescriptor {
        id: "transform",
        name: "Transform",
        tooltip: "Adjust clip position, scale, and rotation",
        shortcut: "",
        icon_key: "video.transform",
        accessible_name: "Transform video frame",
        permission: ActionPermission::Allow,
        agent_tool: "clip_transform",
    },
    ActionDescriptor {
        id: "composite",
        name: "Composite",
        tooltip: "Set blend mode and opacity for the selected clip",
        shortcut: "",
        icon_key: "video.composite",
        accessible_name: "Composite blend and opacity",
        permission: ActionPermission::Allow,
        agent_tool: "clip_composite",
    },
    ActionDescriptor {
        id: "save_version",
        name: "Save Version",
        tooltip: "Save a named checkpoint of the current project state",
        shortcut: "Ctrl+S",
        icon_key: "history.save_version",
        accessible_name: "Save project version",
        permission: ActionPermission::Allow,
        agent_tool: "version_save",
    },
    ActionDescriptor {
        id: "make_copy",
        name: "Make Copy",
        tooltip: "Create an independent working copy to try new edits",
        shortcut: "",
        icon_key: "history.make_copy",
        accessible_name: "Make working copy of project",
        permission: ActionPermission::Allow,
        agent_tool: "version_copy",
    },
    ActionDescriptor {
        id: "open_branch",
        name: "Open Copy",
        tooltip: "Switch to another saved copy of this project",
        shortcut: "",
        icon_key: "history.open_copy",
        accessible_name: "Open saved project copy",
        permission: ActionPermission::Ask,
        agent_tool: "version_open",
    },
    ActionDescriptor {
        id: "combine",
        name: "Combine Changes",
        tooltip: "Bring edits from another saved copy into the current timeline",
        shortcut: "",
        icon_key: "history.combine",
        accessible_name: "Combine changes from another copy",
        permission: ActionPermission::Ask,
        agent_tool: "version_combine",
    },
    ActionDescriptor {
        id: "go_back",
        name: "Go Back",
        tooltip: "Restore the timeline to an earlier saved version",
        shortcut: "Ctrl+Z",
        icon_key: "history.go_back",
        accessible_name: "Go back to earlier version",
        permission: ActionPermission::Ask,
        agent_tool: "version_go_back",
    },
    ActionDescriptor {
        id: "copy_change",
        name: "Copy Change",
        tooltip: "Apply a single edit from another saved version here",
        shortcut: "",
        icon_key: "history.copy_change",
        accessible_name: "Copy single change into timeline",
        permission: ActionPermission::Ask,
        agent_tool: "version_copy_change",
    },
    ActionDescriptor {
        id: "compare",
        name: "Compare",
        tooltip: "View two saved versions side by side or with an overlay",
        shortcut: "",
        icon_key: "view.compare",
        accessible_name: "Compare two versions",
        permission: ActionPermission::Allow,
        agent_tool: "view_compare",
    },
    ActionDescriptor {
        id: "frame_view",
        name: "Frame View",
        tooltip: "Inspect the current frame at full detail",
        shortcut: "Q",
        icon_key: "view.frame",
        accessible_name: "Toggle frame view",
        permission: ActionPermission::Allow,
        agent_tool: "view_frame",
    },
    ActionDescriptor {
        id: "toggle_assistant",
        name: "Assistant Panel",
        tooltip: "Show or hide the editing assistant panel",
        shortcut: "Ctrl+Shift+A",
        icon_key: "assistant.toggle",
        accessible_name: "Toggle assistant panel",
        permission: ActionPermission::Allow,
        agent_tool: "assistant_toggle",
    },
    ActionDescriptor {
        id: "speech_mic",
        name: "Voice Input",
        tooltip: "Dictate an editing request using the microphone",
        shortcut: "",
        icon_key: "assistant.mic",
        accessible_name: "Toggle voice input microphone",
        permission: ActionPermission::Never,
        agent_tool: "assistant_speech_mic",
    },
    ActionDescriptor {
        id: "start_agent",
        name: "Start Assistant Task",
        tooltip: "Start an automated editing task in the background",
        shortcut: "",
        icon_key: "assistant.start",
        accessible_name: "Start assistant task",
        permission: ActionPermission::Ask,
        agent_tool: "agent_start",
    },
    ActionDescriptor {
        id: "stop_agent",
        name: "Stop Assistant Task",
        tooltip: "Stop the currently running assistant task",
        shortcut: "Escape",
        icon_key: "assistant.stop",
        accessible_name: "Stop assistant task",
        permission: ActionPermission::Allow,
        agent_tool: "agent_stop",
    },
];

/// Looks up an action descriptor by its stable identifier.
#[must_use]
pub fn find_action(id: &str) -> Option<&'static ActionDescriptor> {
    ACTION_REGISTRY.iter().find(|action| action.id == id)
}

/// Looks up an action descriptor by its associated agent tool name.
#[must_use]
pub fn find_action_by_tool(tool: &str) -> Option<&'static ActionDescriptor> {
    ACTION_REGISTRY
        .iter()
        .find(|action| action.agent_tool == tool)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn assert_unique_non_empty<'a>(field_name: &str, values: impl Iterator<Item = &'a str>) {
        let mut seen = HashSet::new();
        for value in values {
            assert!(!value.trim().is_empty(), "{field_name} must not be empty");
            assert!(
                seen.insert(value),
                "duplicate {field_name} found: {value:?}"
            );
        }
    }

    #[test]
    fn registry_fields_are_unique_and_non_empty() {
        assert_unique_non_empty("id", ACTION_REGISTRY.iter().map(|a| a.id));
        assert_unique_non_empty("name", ACTION_REGISTRY.iter().map(|a| a.name));
        assert_unique_non_empty("tooltip", ACTION_REGISTRY.iter().map(|a| a.tooltip));
        assert_unique_non_empty("icon_key", ACTION_REGISTRY.iter().map(|a| a.icon_key));
        assert_unique_non_empty(
            "accessible_name",
            ACTION_REGISTRY.iter().map(|a| a.accessible_name),
        );
        assert_unique_non_empty("agent_tool", ACTION_REGISTRY.iter().map(|a| a.agent_tool));
    }

    #[test]
    fn registry_contains_all_required_actions_and_lookups_work() {
        const REQUIRED_IDS: &[&str] = &[
            "cut",
            "trim",
            "split",
            "ripple",
            "slip",
            "slide",
            "speed",
            "crop",
            "transform",
            "composite",
            "save_version",
            "make_copy",
            "open_branch",
            "combine",
            "go_back",
            "copy_change",
            "compare",
            "frame_view",
            "toggle_assistant",
            "speech_mic",
            "start_agent",
            "stop_agent",
        ];

        assert_eq!(ACTION_REGISTRY.len(), REQUIRED_IDS.len());
        for &id in REQUIRED_IDS {
            let action = find_action(id);
            assert!(action.is_some(), "missing required action: {id}");
            if let Some(desc) = action {
                assert_eq!(find_action_by_tool(desc.agent_tool), Some(desc));
            }
        }
        assert_eq!(find_action("nonexistent"), None);
        assert_eq!(find_action_by_tool("nonexistent"), None);
    }

    #[test]
    fn user_facing_copy_avoids_git_jargon() {
        const BANNED: &[&str] = &[
            "git",
            "commit",
            "checkout",
            "branch",
            "merge",
            "cherry-pick",
            "cherry pick",
            "rebase",
            "diff",
            "head",
            "repo",
            "revert",
        ];
        for action in ACTION_REGISTRY {
            for field in [action.name, action.tooltip, action.accessible_name] {
                let lower = field.to_ascii_lowercase();
                for word in BANNED {
                    let found = lower
                        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                        .any(|token| token == *word);
                    assert!(
                        !found,
                        "action {} contains jargon {:?} in {:?}",
                        action.id, word, field
                    );
                }
            }
        }
    }
}
