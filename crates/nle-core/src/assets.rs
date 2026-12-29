//! Asset library, manifest persistence, version history, thumbnail generation, search and
//! readable export presets. All files are plain JSON/PNG in the open PrismLab data directory.

use crate::color::RgbaImage;
use crate::export::ExportPreset;
use crate::images::{ImageFormat, save_image_file};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

pub const MAX_LIBRARY_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_ASSETS: usize = 100_000;
pub const MAX_ASSET_VERSIONS: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetError {
    Io(String),
    Json(String),
    TooLarge { bytes: usize, limit: usize },
    Invalid(String),
    DuplicateId(String),
    NotFound(String),
    Thumbnail(String),
}

impl fmt::Display for AssetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "asset library I/O error: {msg}"),
            Self::Json(msg) => write!(f, "asset library JSON error: {msg}"),
            Self::TooLarge { bytes, limit } => {
                write!(f, "asset library is {bytes} bytes (limit {limit})")
            }
            Self::Invalid(msg) => write!(f, "invalid asset entry: {msg}"),
            Self::DuplicateId(id) => write!(f, "duplicate asset id '{id}'"),
            Self::NotFound(id) => write!(f, "asset '{id}' was not found"),
            Self::Thumbnail(msg) => write!(f, "thumbnail generation failed: {msg}"),
        }
    }
}

impl std::error::Error for AssetError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Video,
    Audio,
    Image,
    Title,
    Lut,
    Font,
    Project,
    Other,
}

impl AssetKind {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::Image => "Image",
            Self::Title => "Title",
            Self::Lut => "LUT",
            Self::Font => "Font",
            Self::Project => "Project",
            Self::Other => "Other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetVersion {
    pub version: u32,
    pub path: PathBuf,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetRecord {
    pub id: String,
    pub name: String,
    pub kind: AssetKind,
    pub path: PathBuf,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub versions: Vec<AssetVersion>,
    #[serde(default = "default_version")]
    pub current_version: u32,
    #[serde(default)]
    pub thumbnail: Option<PathBuf>,
}

const fn default_version() -> u32 {
    1
}

impl AssetRecord {
    /// Creates a version-1 asset record.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        kind: AssetKind,
        path: PathBuf,
    ) -> Self {
        let path_display = path.clone();
        Self {
            id: id.into(),
            name: name.into(),
            kind,
            path,
            tags: Vec::new(),
            license: String::new(),
            versions: vec![AssetVersion {
                version: 1,
                path: path_display,
                note: "initial import".to_owned(),
            }],
            current_version: 1,
            thumbnail: None,
        }
    }

    #[must_use]
    pub fn with_tags(mut self, tags: &[&str]) -> Self {
        self.tags = tags.iter().map(|t| (*t).to_owned()).collect();
        self
    }

    #[must_use]
    pub fn with_license(mut self, license: impl Into<String>) -> Self {
        self.license = license.into();
        self
    }

    pub fn validate(&self) -> Result<(), AssetError> {
        if self.id.trim().is_empty() || self.id.len() > 256 || self.id.contains('\0') {
            return Err(AssetError::Invalid(
                "asset id must be 1..=256 characters".to_owned(),
            ));
        }
        if self.name.trim().is_empty() || self.name.len() > 512 {
            return Err(AssetError::Invalid(
                "asset name must be 1..=512 characters".to_owned(),
            ));
        }
        if self.path.as_os_str().is_empty() {
            return Err(AssetError::Invalid(
                "asset path must not be empty".to_owned(),
            ));
        }
        if self.versions.len() > MAX_ASSET_VERSIONS {
            return Err(AssetError::Invalid(
                "asset has too many versions".to_owned(),
            ));
        }
        if self.current_version == 0 {
            return Err(AssetError::Invalid(
                "current_version must be >= 1".to_owned(),
            ));
        }
        if self.tags.len() > 256 {
            return Err(AssetError::Invalid("asset has too many tags".to_owned()));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AssetLibrary {
    pub name: String,
    pub assets: Vec<AssetRecord>,
    #[serde(default)]
    pub presets: Vec<ExportPreset>,
}

impl AssetLibrary {
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            assets: Vec::new(),
            presets: Vec::new(),
        }
    }

    pub fn add_asset(&mut self, mut asset: AssetRecord) -> Result<(), AssetError> {
        asset.validate()?;
        if self.assets.iter().any(|a| a.id == asset.id) {
            return Err(AssetError::DuplicateId(asset.id));
        }
        if self.assets.len() >= MAX_ASSETS {
            return Err(AssetError::TooLarge {
                bytes: self.assets.len(),
                limit: MAX_ASSETS,
            });
        }
        if asset.versions.is_empty() {
            asset.versions.push(AssetVersion {
                version: 1,
                path: asset.path.clone(),
                note: "initial import".to_owned(),
            });
            asset.current_version = 1;
        }
        self.assets.push(asset);
        Ok(())
    }

    /// Appends a new version to an asset and makes it current; returns the assigned version number.
    pub fn add_version(
        &mut self,
        id: &str,
        new_path: PathBuf,
        note: &str,
    ) -> Result<u32, AssetError> {
        if new_path.as_os_str().is_empty() {
            return Err(AssetError::Invalid(
                "new version path must not be empty".to_owned(),
            ));
        }
        let asset = self
            .assets
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or_else(|| AssetError::NotFound(id.to_owned()))?;
        if asset.versions.len() >= MAX_ASSET_VERSIONS {
            return Err(AssetError::Invalid(
                "asset version limit reached".to_owned(),
            ));
        }
        let next = asset
            .versions
            .iter()
            .map(|v| v.version)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        asset.versions.push(AssetVersion {
            version: next,
            path: new_path.clone(),
            note: note.to_owned(),
        });
        asset.path = new_path;
        asset.current_version = next;
        Ok(next)
    }

    /// Reverts an asset to an earlier recorded version.
    pub fn checkout_version(&mut self, id: &str, version: u32) -> Result<(), AssetError> {
        let asset = self
            .assets
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or_else(|| AssetError::NotFound(id.to_owned()))?;
        let entry = asset
            .versions
            .iter()
            .find(|v| v.version == version)
            .cloned()
            .ok_or_else(|| AssetError::NotFound(format!("{id}@v{version}")))?;
        asset.path = entry.path;
        asset.current_version = version;
        Ok(())
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&AssetRecord> {
        self.assets.iter().find(|a| a.id == id)
    }

    /// Case-insensitive search across id, name, kind, tags and license. Empty query returns all assets.
    #[must_use]
    pub fn search(&self, query: &str) -> Vec<&AssetRecord> {
        let needle = query.trim().to_ascii_lowercase();
        self.assets
            .iter()
            .filter(|asset| {
                if needle.is_empty() {
                    return true;
                }
                asset.id.to_ascii_lowercase().contains(&needle)
                    || asset.name.to_ascii_lowercase().contains(&needle)
                    || asset.kind.label().to_ascii_lowercase().contains(&needle)
                    || asset.license.to_ascii_lowercase().contains(&needle)
                    || asset
                        .tags
                        .iter()
                        .any(|t| t.to_ascii_lowercase().contains(&needle))
            })
            .collect()
    }

    /// Filters assets that contain every requested tag (case-insensitive).
    #[must_use]
    pub fn filter_by_tags(&self, tags: &[&str]) -> Vec<&AssetRecord> {
        self.assets
            .iter()
            .filter(|asset| {
                tags.iter().all(|wanted| {
                    let needle = wanted.to_ascii_lowercase();
                    asset.tags.iter().any(|t| t.to_ascii_lowercase() == needle)
                })
            })
            .collect()
    }

    /// Generates and persists a PNG thumbnail (aspect-preserving fit within `max_dimension`).
    pub fn generate_thumbnail(
        &mut self,
        id: &str,
        image: &RgbaImage,
        thumbnails_dir: &Path,
        max_dimension: u32,
    ) -> Result<PathBuf, AssetError> {
        if image.width == 0 || image.height == 0 {
            return Err(AssetError::Thumbnail(
                "cannot thumbnail an empty image".to_owned(),
            ));
        }
        let max_dim = max_dimension.clamp(16, 1024);
        let scale = (max_dim as f32 / image.width as f32)
            .min(max_dim as f32 / image.height as f32)
            .min(1.0);
        let tw = ((image.width as f32 * scale).round() as u32).max(1);
        let th = ((image.height as f32 * scale).round() as u32).max(1);
        let mut thumb = RgbaImage::new(tw, th, [0, 0, 0, 255]);
        for y in 0..th {
            let sy = ((u64::from(y) * u64::from(image.height)) / u64::from(th))
                .min(u64::from(image.height - 1)) as u32;
            for x in 0..tw {
                let sx = ((u64::from(x) * u64::from(image.width)) / u64::from(tw))
                    .min(u64::from(image.width - 1)) as u32;
                thumb.set_pixel(x, y, image.pixel(sx, sy));
            }
        }
        let safe_id: String = id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let path = thumbnails_dir.join(format!("{safe_id}.png"));
        save_image_file(&path, &thumb, ImageFormat::Png)
            .map_err(|e| AssetError::Thumbnail(e.to_string()))?;
        let asset = self
            .assets
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or_else(|| AssetError::NotFound(id.to_owned()))?;
        asset.thumbnail = Some(path.clone());
        Ok(path)
    }

    /// Adds or replaces an export preset by name.
    pub fn add_preset(&mut self, preset: ExportPreset) -> Result<(), AssetError> {
        preset
            .validate()
            .map_err(|e| AssetError::Invalid(e.to_string()))?;
        if let Some(existing) = self.presets.iter_mut().find(|p| p.name == preset.name) {
            *existing = preset;
        } else {
            self.presets.push(preset);
        }
        Ok(())
    }

    #[must_use]
    pub fn search_presets(&self, query: &str) -> Vec<&ExportPreset> {
        let needle = query.trim().to_ascii_lowercase();
        self.presets
            .iter()
            .filter(|p| {
                needle.is_empty()
                    || p.name.to_ascii_lowercase().contains(&needle)
                    || format!("{:?}", p.codec)
                        .to_ascii_lowercase()
                        .contains(&needle)
                    || format!("{:?}", p.container)
                        .to_ascii_lowercase()
                        .contains(&needle)
            })
            .collect()
    }

    pub fn validate(&self) -> Result<(), AssetError> {
        if self.assets.len() > MAX_ASSETS {
            return Err(AssetError::TooLarge {
                bytes: self.assets.len(),
                limit: MAX_ASSETS,
            });
        }
        let mut ids = std::collections::BTreeSet::new();
        for asset in &self.assets {
            asset.validate()?;
            if !ids.insert(asset.id.as_str()) {
                return Err(AssetError::DuplicateId(asset.id.clone()));
            }
        }
        Ok(())
    }

    /// Loads a library manifest JSON file with a 16 MiB limit and full validation.
    pub fn load_manifest(path: &Path) -> Result<Self, AssetError> {
        let meta = fs::metadata(path).map_err(|e| AssetError::Io(e.to_string()))?;
        if meta.len() as usize > MAX_LIBRARY_BYTES {
            return Err(AssetError::TooLarge {
                bytes: meta.len() as usize,
                limit: MAX_LIBRARY_BYTES,
            });
        }
        let text = fs::read_to_string(path).map_err(|e| AssetError::Io(e.to_string()))?;
        let library: Self =
            serde_json::from_str(&text).map_err(|e| AssetError::Json(e.to_string()))?;
        library.validate()?;
        Ok(library)
    }

    /// Saves the library as pretty-printed JSON using an atomic temp-write + rename.
    pub fn save_manifest(&self, path: &Path) -> Result<(), AssetError> {
        self.validate()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| AssetError::Io(e.to_string()))?;
        }
        let json =
            serde_json::to_string_pretty(self).map_err(|e| AssetError::Json(e.to_string()))?;
        if json.len() > MAX_LIBRARY_BYTES {
            return Err(AssetError::TooLarge {
                bytes: json.len(),
                limit: MAX_LIBRARY_BYTES,
            });
        }
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, json).map_err(|e| AssetError::Io(e.to_string()))?;
        fs::rename(&tmp, path).map_err(|e| AssetError::Io(e.to_string()))
    }
}
