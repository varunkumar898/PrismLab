//! Cross-platform user directory resolution without hardcoded usernames or paths.

use std::path::PathBuf;

/// Returns the platform-appropriate PrismLab application data directory.
#[must_use]
pub fn app_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    if let Some(dir) = std::env::var_os("APPDATA") {
        return PathBuf::from(dir).join("PrismLab");
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("PrismLab");
    }
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(xdg).join("prismlab");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("prismlab");
    }
    if let Some(userprofile) = std::env::var_os("USERPROFILE") {
        return PathBuf::from(userprofile).join(".prismlab");
    }
    std::env::temp_dir().join("prismlab")
}

/// Directory storing saved PrismLab project files.
#[must_use]
pub fn projects_dir() -> PathBuf {
    app_data_dir().join("projects")
}

/// Index file tracking saved projects for the Project Manager.
#[must_use]
pub fn project_index_path() -> PathBuf {
    app_data_dir().join("projects.json")
}

/// Directory holding atomic autosave recovery snapshots.
#[must_use]
pub fn autosave_dir() -> PathBuf {
    app_data_dir().join("autosave")
}

/// Default folder for browsing user video files (platform-relative, no hardcoded username).
#[must_use]
pub fn default_media_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let videos = PathBuf::from(&home).join("Videos");
        if videos.is_dir() {
            return videos;
        }
        return PathBuf::from(home);
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Default folder for exported renders (platform-relative, no hardcoded username).
#[must_use]
pub fn default_export_dir() -> PathBuf {
    default_media_dir()
}

/// Returns live volume usage percentage (`0..=100`) for `path` without hardcoded drive stats.
#[must_use]
pub fn disk_usage_percent(path: &std::path::Path) -> Option<u32> {
    #[cfg(windows)]
    {
        crate::native::win_sys::disk_usage_percent(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// Sanitizes a project name into a safe single-segment filename stem.
#[must_use]
pub fn sanitize_filename_stem(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "untitled_project".to_owned()
    } else {
        trimmed.to_owned()
    }
}
