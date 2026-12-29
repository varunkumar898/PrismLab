//! Plugins & ecosystem page: process-isolated plugin registry, asset library with versions,
//! captions (SRT/WebVTT/ASS), SVG/Lottie titles with font license inspection, open interchange
//! formats (EDL/FCPXML/OTIO), export presets and license attestations.

use crate::preview::PreviewTexture;
use crate::theme;
use eframe::egui::{self, RichText, ScrollArea, Stroke, Vec2};
use nle_core::captions::{export_captions, parse_captions, sample_srt};
use nle_core::plugins::{base64_decode, base64_encode};
use nle_core::titles::{
    load_font_metadata, load_lottie_file, load_svg_file, sample_lottie, sample_svg,
};
use nle_core::{
    AssetKind, AssetRecord, CaptionFormat, EditorEngine, EditorSnapshot, ExportPreset,
    PluginRequest, RgbaImage, interchange,
};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct PluginsPageState {
    pub tab: usize, // 0 Plugins, 1 Asset Library, 2 Captions & Titles, 3 Interchange, 4 Licensing
    pub plugin_dir: String,
    pub plugin_status: String,
    pub plugin_payload: String,
    pub plugin_image: Option<RgbaImage>,
    pub preview_plugin: PreviewTexture,
    pub asset_query: String,
    pub asset_id: String,
    pub asset_name: String,
    pub asset_path: String,
    pub asset_tags: String,
    pub asset_license: String,
    pub asset_kind: usize,
    pub asset_version: String,
    pub asset_note: String,
    pub asset_version_path: String,
    pub asset_status: String,
    pub caption_format: usize,
    pub caption_text: String,
    pub caption_output: String,
    pub caption_status: String,
    pub title_kind: usize,
    pub title_text: String,
    pub title_file: String,
    pub title_width: u32,
    pub title_height: u32,
    pub title_status: String,
    pub title_image: Option<RgbaImage>,
    pub title_revision: u64,
    pub preview_title: PreviewTexture,
    pub font_path: String,
    pub font_status: String,
    pub interchange_text: String,
    pub interchange_status: String,
    pub interchange_summary: String,
}

impl Default for PluginsPageState {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug)]
struct PluginRow {
    id: String,
    name: String,
    version: String,
    vendor: String,
    license: String,
    format: String,
    enabled: bool,
    last_error: Option<String>,
}

const ASSET_KINDS: [AssetKind; 8] = [
    AssetKind::Video,
    AssetKind::Audio,
    AssetKind::Image,
    AssetKind::Title,
    AssetKind::Lut,
    AssetKind::Font,
    AssetKind::Project,
    AssetKind::Other,
];

impl PluginsPageState {
    pub fn new() -> Self {
        let plugin_dir = nle_core::paths::app_data_dir().join("plugins");
        Self {
            tab: 0,
            plugin_dir: plugin_dir.to_string_lossy().into_owned(),
            plugin_status: "Add a folder containing plugin manifests (plugin.json / *.ofx.bundle / *.vst3 / *.lv2) and press Rescan".to_owned(),
            plugin_payload: r#"{"message":"hello PrismLab","op":"echo"}"#.to_owned(),
            plugin_image: None,
            preview_plugin: PreviewTexture::default(),
            asset_query: String::new(),
            asset_id: "asset-001".to_owned(),
            asset_name: "Sample LUT".to_owned(),
            asset_path: nle_core::paths::default_media_dir().to_string_lossy().into_owned(),
            asset_tags: "look, sample".to_owned(),
            asset_license: "CC0-1.0".to_owned(),
            asset_kind: 4,
            asset_version: "1".to_owned(),
            asset_note: "initial import".to_owned(),
            asset_version_path: String::new(),
            asset_status: "Asset library ready".to_owned(),
            caption_format: 0,
            caption_text: sample_srt().to_owned(),
            caption_output: String::new(),
            caption_status: String::new(),
            title_kind: 0,
            title_text: sample_svg().to_owned(),
            title_file: String::new(),
            title_width: 320,
            title_height: 180,
            title_status: String::new(),
            title_image: None,
            title_revision: 0,
            preview_title: PreviewTexture::default(),
            font_path: String::new(),
            font_status: String::new(),
            interchange_text: interchange::sample_edl().to_owned(),
            interchange_status: String::new(),
            interchange_summary: String::new(),
        }
    }
}

pub fn draw_plugins_toolbar(
    ui: &mut egui::Ui,
    state: &mut PluginsPageState,
    snap: &EditorSnapshot,
) {
    ui.horizontal_centered(|ui| {
        for (i, label) in [
            "Plugins",
            "Asset Library",
            "Captions & Titles",
            "Interchange",
            "Licensing",
        ]
        .iter()
        .enumerate()
        {
            if ui
                .selectable_label(state.tab == i, RichText::new(*label).size(11.0_f32))
                .on_hover_text(format!("Open {label}"))
                .clicked()
            {
                state.tab = i;
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(&snap.project.name)
                    .size(11.0_f32)
                    .color(theme::TEXT_SECONDARY),
            );
            ui.separator();
            ui.label(
                RichText::new("Open Formats · Isolated Workers")
                    .size(10.0_f32)
                    .color(theme::TEXT_MUTED),
            );
        });
    });
}

fn section<R>(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::NONE
        .fill(theme::BG_PANEL)
        .stroke(Stroke::new(1.0_f32, theme::BORDER))
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new(title)
                    .strong()
                    .size(11.5_f32)
                    .color(theme::TEXT_PRIMARY),
            );
            ui.separator();
            add(ui)
        })
        .inner
}

pub fn draw_plugins_page(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    state: &mut PluginsPageState,
) {
    // Render one consistent preview frame per UI frame and reuse it for every plugin/asset
    // action so switching between actions never thrashes the engine preview cache.
    let (pw, ph) = engine.preview_dimensions(160, 90);
    let preview_frame = engine.preview_frame(pw, ph);
    ScrollArea::vertical()
        .id_salt("plugins_page_scroll")
        .show(ui, |ui| match state.tab {
            0 => draw_plugins_tab(ui, engine, state, &preview_frame),
            1 => draw_assets_tab(ui, engine, snap, state, &preview_frame),
            2 => draw_captions_titles_tab(ui, snap, state),
            3 => draw_interchange_tab(ui, snap, state),
            _ => draw_licensing_tab(ui, engine, snap, state),
        });
}

fn draw_plugins_tab(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    state: &mut PluginsPageState,
    preview_frame: &RgbaImage,
) {
    section(ui, "Plugin Search Paths & Discovery", |ui| {
        ui.horizontal(|ui| {
            ui.label("Directory");
            ui.add(egui::TextEdit::singleline(&mut state.plugin_dir).desired_width(360.0_f32));
            if ui.button("Add Path & Rescan").clicked() {
                let dir = state.plugin_dir.trim().to_owned();
                if dir.is_empty() {
                    state.plugin_status = "Enter a plugin directory".to_owned();
                } else {
                    engine.add_plugin_search_dir(PathBuf::from(&dir));
                    let found = engine.plugin_registry().entries.len();
                    state.plugin_status = format!(
                        "Discovered {found} plugin(s) across {} path(s)",
                        engine.plugin_registry().search_dirs.len()
                    );
                }
            }
            if ui.button("Rescan").clicked() {
                engine.refresh_plugins();
                state.plugin_status = format!(
                    "Rescan complete: {} plugin(s)",
                    engine.plugin_registry().entries.len()
                );
            }
        });
        ui.label(
            RichText::new(
                "OpenFX / VST3 / LV2 bundles are discovered through their JSON manifests; execution runs in a process-isolated JSON-over-stdio worker with timeout and crash containment.",
            )
            .size(9.5_f32)
            .color(theme::TEXT_MUTED),
        );
        ui.label(
            RichText::new(&state.plugin_status)
                .size(10.0_f32)
                .color(theme::ACCENT_AMBER),
        );
    });
    ui.add_space(6.0_f32);

    let entries: Vec<PluginRow> = engine
        .plugin_registry()
        .entries
        .iter()
        .map(|e| PluginRow {
            id: e.manifest.id.clone(),
            name: e.manifest.name.clone(),
            version: e.manifest.version.clone(),
            vendor: e.manifest.vendor.clone(),
            license: e.manifest.license.clone(),
            format: e.format.label().to_owned(),
            enabled: e.enabled,
            last_error: e.last_error.clone(),
        })
        .collect();

    // Deferred actions so we do not hold a borrow of the registry while mutating through the engine.
    let mut toggle: Option<(String, bool)> = None;
    let mut clear_err: Option<String> = None;
    let mut invoke: Option<(String, String)> = None;

    section(
        ui,
        &format!("Installed Plugins ({})", entries.len()),
        |ui| {
            if entries.is_empty() {
                ui.label(RichText::new("No plugins discovered yet. Add a folder with a plugin.json manifest and press Rescan.").color(theme::TEXT_MUTED));
                return;
            }
            for row in &entries {
                egui::Frame::NONE
                .fill(theme::BG_VIEWER)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&row.name).strong().size(11.0_f32));
                        ui.label(RichText::new(format!("v{} · {} · {}", row.version, row.vendor, row.format)).size(10.0_f32).color(theme::TEXT_MUTED));
                        ui.label(RichText::new(format!("License: {}", row.license)).size(10.0_f32).color(theme::ACCENT_AMBER));
                        ui.label(RichText::new(&row.id).monospace().size(9.5_f32).color(theme::TEXT_MUTED));
                    });
                    if let Some(err) = &row.last_error {
                        ui.label(RichText::new(format!("Quarantined: {err}")).size(10.0_f32).color(theme::ACCENT_RED));
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button(if row.enabled { "Disable" } else { "Enable" }).clicked() {
                            toggle = Some((row.id.clone(), !row.enabled));
                        }
                        if row.last_error.is_some() && ui.small_button("Clear Error").clicked() {
                            clear_err = Some(row.id.clone());
                        }
                        if ui.small_button("Echo").on_hover_text("Send the JSON payload with op=echo").clicked() {
                            invoke = Some((row.id.clone(), "echo".to_owned()));
                        }
                        if ui.small_button("Pixel").on_hover_text("Invert one RGBA pixel via op=pixel").clicked() {
                            invoke = Some((row.id.clone(), "pixel".to_owned()));
                        }
                        if ui.small_button("Invert Preview").on_hover_text("Round-trip the current preview frame through the worker (op=invert)").clicked() {
                            invoke = Some((row.id.clone(), "invert".to_owned()));
                        }
                        if ui.small_button("Crash Test").on_hover_text("Trigger a simulated worker crash (op=crash); the host must contain it").clicked() {
                            invoke = Some((row.id.clone(), "crash".to_owned()));
                        }
                        if ui.small_button("Fail Test").on_hover_text("Trigger a structured plugin failure (op=fail)").clicked() {
                            invoke = Some((row.id.clone(), "fail".to_owned()));
                        }
                    });
                });
                ui.add_space(4.0_f32);
            }
        },
    );

    if let Some((id, enabled)) = toggle {
        let ok = engine.plugin_registry_mut().set_enabled(&id, enabled);
        state.plugin_status = if ok {
            format!(
                "Plugin '{id}' {}",
                if enabled { "enabled" } else { "disabled" }
            )
        } else {
            format!("Cannot toggle '{id}': resolve its entry error first")
        };
    }
    if let Some(id) = clear_err {
        engine.plugin_registry_mut().clear_error(&id);
        state.plugin_status = format!("Cleared error for '{id}'");
    }
    if let Some((id, op)) = invoke {
        run_plugin_op(engine, state, &id, &op, preview_frame);
    }

    ui.add_space(6.0_f32);
    section(ui, "Worker Request / Response", |ui| {
        ui.label(
            RichText::new("Payload JSON (used by Echo)")
                .size(9.5_f32)
                .color(theme::TEXT_MUTED),
        );
        ui.add(
            egui::TextEdit::multiline(&mut state.plugin_payload)
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        );
        ui.label(
            RichText::new(&state.plugin_status)
                .size(10.0_f32)
                .color(theme::TEXT_SECONDARY),
        );
        if let Some(img) = &state.plugin_image {
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(320.0_f32, 180.0_f32), egui::Sense::hover());
            ui.painter()
                .rect_filled(rect, egui::CornerRadius::ZERO, theme::BG_VIEWER);
            state.preview_plugin.paint_with_source(
                ui,
                rect,
                img,
                (1, 0, 1, "plugin_invert_preview"),
            );
        }
    });
}

fn run_plugin_op(
    engine: &mut EditorEngine,
    state: &mut PluginsPageState,
    id: &str,
    op: &str,
    preview_frame: &RgbaImage,
) {
    let request = match op {
        "echo" => match serde_json::from_str::<serde_json::Value>(&state.plugin_payload) {
            Ok(value) => PluginRequest::new("echo", value),
            Err(err) => {
                state.plugin_status = format!("Payload is not valid JSON: {err}");
                return;
            }
        },
        "pixel" => PluginRequest::new("pixel", serde_json::json!([10, 200, 30, 255])),
        "invert" => PluginRequest::new(
            "invert",
            serde_json::json!({
                "width": preview_frame.width,
                "height": preview_frame.height,
                "rgba_base64": base64_encode(&preview_frame.data),
            }),
        ),
        "crash" => PluginRequest::new("crash", serde_json::Value::Null),
        "fail" => PluginRequest::new("fail", serde_json::Value::Null),
        other => PluginRequest::new(other, serde_json::Value::Null),
    };
    match engine.invoke_plugin(id, &request) {
        Ok(response) => {
            if op == "invert" {
                let width = response
                    .payload
                    .get("width")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0) as u32;
                let height = response
                    .payload
                    .get("height")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0) as u32;
                let decoded = response
                    .payload
                    .get("rgba_base64")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| "missing rgba_base64 in response".to_owned())
                    .and_then(|text| base64_decode(text).map_err(|e| e.to_string()))
                    .and_then(|bytes| {
                        RgbaImage::from_rgba(width, height, bytes).map_err(|e| e.to_string())
                    });
                match decoded {
                    Ok(image) => {
                        state.plugin_image = Some(image);
                        state.plugin_status =
                            format!("Plugin '{id}' op=invert ok ({}x{})", width, height);
                    }
                    Err(err) => {
                        state.plugin_status = format!("Plugin '{id}' returned invalid image: {err}")
                    }
                }
            } else if response.ok {
                state.plugin_status = format!("Plugin '{id}' op={op} ok → {}", response.payload);
            } else {
                state.plugin_status = format!(
                    "Plugin '{id}' op={op} rejected: {}",
                    response
                        .error
                        .unwrap_or_else(|| "no error message".to_owned())
                );
            }
        }
        Err(err) => {
            state.plugin_status = format!("Plugin '{id}' op={op} failed: {err}");
        }
    }
}

fn draw_assets_tab(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    state: &mut PluginsPageState,
    preview_frame: &RgbaImage,
) {
    section(ui, "Add Asset to Library", |ui| {
        egui::Grid::new("asset_add_grid")
            .num_columns(2)
            .show(ui, |ui| {
                ui.label("ID");
                ui.add(egui::TextEdit::singleline(&mut state.asset_id).desired_width(320.0_f32));
                ui.end_row();
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut state.asset_name).desired_width(320.0_f32));
                ui.end_row();
                ui.label("Kind");
                egui::ComboBox::from_id_salt("asset_kind_combo")
                    .selected_text(ASSET_KINDS[state.asset_kind.min(ASSET_KINDS.len() - 1)].label())
                    .show_ui(ui, |ui| {
                        for (i, kind) in ASSET_KINDS.iter().enumerate() {
                            ui.selectable_value(&mut state.asset_kind, i, kind.label());
                        }
                    });
                ui.end_row();
                ui.label("Path");
                ui.add(egui::TextEdit::singleline(&mut state.asset_path).desired_width(320.0_f32));
                ui.end_row();
                ui.label("Tags (comma separated)");
                ui.add(egui::TextEdit::singleline(&mut state.asset_tags).desired_width(320.0_f32));
                ui.end_row();
                ui.label("License");
                ui.add(
                    egui::TextEdit::singleline(&mut state.asset_license).desired_width(320.0_f32),
                );
                ui.end_row();
            });
        ui.horizontal(|ui| {
            if ui.button("Add Asset").clicked() {
                let tags: Vec<String> = state
                    .asset_tags
                    .split(',')
                    .map(|t| t.trim().to_owned())
                    .filter(|t| !t.is_empty())
                    .collect();
                let tag_refs: Vec<&str> = tags.iter().map(String::as_str).collect();
                let kind = ASSET_KINDS[state.asset_kind.min(ASSET_KINDS.len() - 1)];
                let record = AssetRecord::new(
                    state.asset_id.trim().to_owned(),
                    state.asset_name.trim().to_owned(),
                    kind,
                    PathBuf::from(state.asset_path.trim()),
                )
                .with_tags(&tag_refs)
                .with_license(state.asset_license.trim().to_owned());
                state.asset_status = match engine.asset_library_mut().add_asset(record) {
                    Ok(()) => format!("Added asset '{}'", state.asset_id.trim()),
                    Err(err) => format!("Add asset failed: {err}"),
                };
            }
            if ui
                .button("Add Export Preset")
                .on_hover_text("Store the current timeline export preset in the library")
                .clicked()
            {
                let preset = ExportPreset {
                    name: format!("{} 1080p{}", snap.project.name, snap.project.timeline.fps),
                    fps: snap.project.timeline.fps.clamp(1, 240),
                    ..ExportPreset::default()
                };
                state.asset_status = match engine.asset_library_mut().add_preset(preset) {
                    Ok(()) => "Added export preset to library".to_owned(),
                    Err(err) => format!("Add preset failed: {err}"),
                };
            }
            if ui.button("Save Manifest").clicked() {
                let path = nle_core::paths::default_media_dir().join("prismlab_library.json");
                state.asset_status = match engine.asset_library().save_manifest(&path) {
                    Ok(()) => format!("Saved library manifest to {}", path.display()),
                    Err(err) => format!("Save manifest failed: {err}"),
                };
            }
        });
    });
    ui.add_space(6.0_f32);

    section(ui, "Versioning & Thumbnails", |ui| {
        ui.horizontal(|ui| {
            ui.label("Asset ID");
            ui.add(egui::TextEdit::singleline(&mut state.asset_id).desired_width(180.0_f32));
            ui.label("Version");
            ui.add(egui::TextEdit::singleline(&mut state.asset_version).desired_width(48.0_f32));
            ui.label("Note");
            ui.add(egui::TextEdit::singleline(&mut state.asset_note).desired_width(160.0_f32));
        });
        ui.horizontal(|ui| {
            ui.label("New version path");
            ui.add(
                egui::TextEdit::singleline(&mut state.asset_version_path).desired_width(320.0_f32),
            );
            if ui.button("Add Version").clicked() {
                let id = state.asset_id.trim().to_owned();
                let path = PathBuf::from(state.asset_version_path.trim());
                let note = state.asset_note.trim().to_owned();
                state.asset_status = match engine.asset_library_mut().add_version(&id, path, &note)
                {
                    Ok(v) => format!("Asset '{id}' now has version v{v}"),
                    Err(err) => format!("Add version failed: {err}"),
                };
            }
            if ui.button("Checkout").clicked() {
                let id = state.asset_id.trim().to_owned();
                let version = state.asset_version.trim().parse::<u32>().unwrap_or(0);
                state.asset_status = match engine.asset_library_mut().checkout_version(&id, version)
                {
                    Ok(()) => format!("Asset '{id}' checked out at v{version}"),
                    Err(err) => format!("Checkout failed: {err}"),
                };
            }
            if ui.button("Thumbnail from Preview").clicked() {
                let id = state.asset_id.trim().to_owned();
                let dir = nle_core::paths::app_data_dir().join("thumbnails");
                state.asset_status = match engine.asset_library_mut().generate_thumbnail(
                    &id,
                    preview_frame,
                    &dir,
                    128,
                ) {
                    Ok(path) => format!("Thumbnail written to {}", path.display()),
                    Err(err) => format!("Thumbnail failed: {err}"),
                };
            }
        });
        ui.label(
            RichText::new(&state.asset_status)
                .size(10.0_f32)
                .color(theme::ACCENT_AMBER),
        );
    });
    ui.add_space(6.0_f32);

    section(ui, "Search Library", |ui| {
        ui.horizontal(|ui| {
            ui.label("Query");
            ui.add(
                egui::TextEdit::singleline(&mut state.asset_query)
                    .hint_text("name, tag, id or license")
                    .desired_width(260.0_f32),
            );
        });
        let library = engine.asset_library().clone();
        let matches = library.search(state.asset_query.trim());
        ui.label(
            RichText::new(format!(
                "{} asset(s) · {} preset(s)",
                library.assets.len(),
                library.presets.len()
            ))
            .size(10.0_f32)
            .color(theme::TEXT_MUTED),
        );
        if matches.is_empty() {
            ui.label(
                RichText::new("No matching assets")
                    .size(10.5_f32)
                    .color(theme::TEXT_MUTED),
            );
        }
        egui::Grid::new("asset_search_grid")
            .striped(true)
            .show(ui, |ui| {
                ui.strong("ID");
                ui.strong("Name");
                ui.strong("Kind");
                ui.strong("Version");
                ui.strong("Tags");
                ui.strong("License");
                ui.strong("Path");
                ui.end_row();
                for asset in matches {
                    ui.label(RichText::new(&asset.id).monospace().size(10.0_f32));
                    ui.label(&asset.name);
                    ui.label(asset.kind.label());
                    ui.label(
                        RichText::new(format!(
                            "v{}/{}",
                            asset.current_version,
                            asset.versions.len()
                        ))
                        .monospace(),
                    );
                    ui.label(
                        RichText::new(asset.tags.join(", "))
                            .size(10.0_f32)
                            .color(theme::TEXT_MUTED),
                    );
                    ui.label(RichText::new(&asset.license).size(10.0_f32));
                    ui.label(
                        RichText::new(asset.path.display().to_string())
                            .monospace()
                            .size(9.0_f32)
                            .color(theme::TEXT_MUTED),
                    );
                    ui.end_row();
                }
            });
        if !library.presets.is_empty() {
            ui.separator();
            ui.label(RichText::new("Export Presets").strong().size(10.5_f32));
            for preset in library.search_presets(state.asset_query.trim()) {
                ui.label(
                    RichText::new(format!(
                        "{} · {:?}/{:?} · {}-bit · {}x{} @ {} fps",
                        preset.name,
                        preset.container,
                        preset.codec,
                        preset.bit_depth.bits(),
                        preset.width,
                        preset.height,
                        preset.fps
                    ))
                    .size(10.0_f32)
                    .color(theme::TEXT_SECONDARY),
                );
            }
        }
    });
}

fn draw_captions_titles_tab(
    ui: &mut egui::Ui,
    snap: &EditorSnapshot,
    state: &mut PluginsPageState,
) {
    section(ui, "Captions — SRT / WebVTT / ASS", |ui| {
        ui.horizontal(|ui| {
            ui.label("Format");
            egui::ComboBox::from_id_salt("caption_format_combo")
                .selected_text(match state.caption_format {
                    0 => "SubRip (.srt)",
                    1 => "WebVTT (.vtt)",
                    _ => "ASS (.ass)",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut state.caption_format, 0, "SubRip (.srt)");
                    ui.selectable_value(&mut state.caption_format, 1, "WebVTT (.vtt)");
                    ui.selectable_value(&mut state.caption_format, 2, "ASS (.ass)");
                });
            if ui.button("Load Sample").clicked() {
                state.caption_text = match state.caption_format {
                    1 => export_captions(
                        &parse_captions(sample_srt(), CaptionFormat::Srt).unwrap_or_default(),
                        CaptionFormat::WebVtt,
                    ),
                    2 => export_captions(
                        &parse_captions(sample_srt(), CaptionFormat::Srt).unwrap_or_default(),
                        CaptionFormat::Ass,
                    ),
                    _ => sample_srt().to_owned(),
                };
                state.caption_output.clear();
                state.caption_status = "Loaded sample captions".to_owned();
            }
            if ui.button("Parse").clicked() {
                let format = caption_format(state.caption_format);
                state.caption_status = match parse_captions(&state.caption_text, format) {
                    Ok(track) => {
                        let active = track
                            .lookup_frame(
                                snap.project.timeline.playhead_frame,
                                snap.project.timeline.fps,
                            )
                            .map(|c| c.text.clone());
                        state.caption_output = format!(
                            "Parsed {} cue(s); active at playhead: {}",
                            track.cues.len(),
                            active.unwrap_or_else(|| "none".to_owned())
                        );
                        format!("Parsed {} cue(s)", track.cues.len())
                    }
                    Err(err) => format!("Caption parse error: {err}"),
                };
            }
            if ui.button("Export").clicked() {
                let format = caption_format(state.caption_format);
                state.caption_status = match parse_captions(&state.caption_text, format) {
                    Ok(track) => {
                        let out = export_captions(&track, format);
                        let count = track.cues.len();
                        state.caption_output = out;
                        format!("Exported {count} cue(s)")
                    }
                    Err(err) => format!("Caption export error: {err}"),
                };
            }
        });
        ui.label(
            RichText::new("Input captions")
                .size(9.5_f32)
                .color(theme::TEXT_MUTED),
        );
        ui.add(
            egui::TextEdit::multiline(&mut state.caption_text)
                .desired_rows(7)
                .desired_width(f32::INFINITY)
                .font(egui::TextStyle::Monospace),
        );
        if !state.caption_status.is_empty() {
            ui.label(
                RichText::new(&state.caption_status)
                    .size(10.0_f32)
                    .color(theme::ACCENT_AMBER),
            );
        }
        if !state.caption_output.is_empty() {
            ui.label(
                RichText::new("Output")
                    .size(9.5_f32)
                    .color(theme::TEXT_MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut state.caption_output)
                    .desired_rows(5)
                    .desired_width(f32::INFINITY)
                    .font(egui::TextStyle::Monospace),
            );
        }
    });
    ui.add_space(6.0_f32);

    section(ui, "Titles — SVG / Lottie", |ui| {
        ui.horizontal(|ui| {
            ui.label("Kind");
            egui::ComboBox::from_id_salt("title_kind_combo")
                .selected_text(if state.title_kind == 0 {
                    "SVG"
                } else {
                    "Lottie JSON"
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut state.title_kind, 0, "SVG");
                    ui.selectable_value(&mut state.title_kind, 1, "Lottie JSON");
                });
            ui.label("Size");
            ui.add(egui::DragValue::new(&mut state.title_width).range(16..=1920));
            ui.label("x");
            ui.add(egui::DragValue::new(&mut state.title_height).range(16..=1080));
            if ui.button("Load Sample").clicked() {
                state.title_text = if state.title_kind == 0 {
                    sample_svg().to_owned()
                } else {
                    sample_lottie().to_owned()
                };
                state.title_status = "Loaded sample title source".to_owned();
            }
            if ui.button("Render").clicked() {
                let (w, h) = (state.title_width, state.title_height);
                let result = if state.title_kind == 0 {
                    nle_core::render_svg(&state.title_text, w, h)
                } else {
                    nle_core::render_lottie(&state.title_text, w, h)
                };
                match result {
                    Ok(image) => {
                        state.title_revision = state.title_revision.wrapping_add(1);
                        state.title_status = format!(
                            "Rendered {}x{} title ({} bytes RGBA)",
                            image.width,
                            image.height,
                            image.data.len()
                        );
                        state.title_image = Some(image);
                    }
                    Err(err) => state.title_status = format!("Title render error: {err}"),
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("File");
            ui.add(
                egui::TextEdit::singleline(&mut state.title_file)
                    .hint_text("path to .svg or .json")
                    .desired_width(320.0_f32),
            );
            if ui.button("Render File").clicked() {
                let path = Path::new(state.title_file.trim());
                let (w, h) = (state.title_width, state.title_height);
                let result = if state.title_kind == 0 {
                    load_svg_file(path, w, h)
                } else {
                    load_lottie_file(path, w, h)
                };
                match result {
                    Ok(image) => {
                        state.title_revision = state.title_revision.wrapping_add(1);
                        state.title_status = format!(
                            "Rendered file {} ({}x{})",
                            path.display(),
                            image.width,
                            image.height
                        );
                        state.title_image = Some(image);
                    }
                    Err(err) => state.title_status = format!("Title file error: {err}"),
                }
            }
        });
        ui.add(
            egui::TextEdit::multiline(&mut state.title_text)
                .desired_rows(6)
                .desired_width(f32::INFINITY)
                .font(egui::TextStyle::Monospace),
        );
        if !state.title_status.is_empty() {
            ui.label(
                RichText::new(&state.title_status)
                    .size(10.0_f32)
                    .color(theme::ACCENT_AMBER),
            );
        }
        if let Some(image) = &state.title_image {
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(360.0_f32, 200.0_f32), egui::Sense::hover());
            ui.painter()
                .rect_filled(rect, egui::CornerRadius::ZERO, theme::BG_VIEWER);
            state.preview_title.paint_with_source(
                ui,
                rect,
                image,
                (
                    state.title_revision,
                    0,
                    state.title_revision,
                    "title_preview",
                ),
            );
        }
    });
    ui.add_space(6.0_f32);

    section(ui, "Font License Inspection", |ui| {
        ui.horizontal(|ui| {
            ui.label("Font file (.ttf/.otf)");
            ui.add(egui::TextEdit::singleline(&mut state.font_path).desired_width(320.0_f32));
            if ui.button("Inspect License").clicked() {
                state.font_status = match load_font_metadata(Path::new(state.font_path.trim())) {
                    Ok(meta) => {
                        let warning = meta.license_warning().unwrap_or_else(|| "License metadata OK".to_owned());
                        format!(
                            "Family: {} · Full name: {} · Copyright: {} · License: {} ({}) — {warning}",
                            meta.family, meta.full_name, meta.copyright, meta.license, meta.license_url
                        )
                    }
                    Err(err) => format!("Font metadata error: {err}"),
                };
            }
        });
        ui.label(
            RichText::new(&state.font_status)
                .size(10.0_f32)
                .color(theme::ACCENT_AMBER),
        );
    });
}

const fn caption_format(index: usize) -> CaptionFormat {
    match index {
        1 => CaptionFormat::WebVtt,
        2 => CaptionFormat::Ass,
        _ => CaptionFormat::Srt,
    }
}

fn draw_interchange_tab(ui: &mut egui::Ui, snap: &EditorSnapshot, state: &mut PluginsPageState) {
    section(ui, "Timeline Interchange — EDL / FCPXML / OTIO", |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Write EDL").clicked() {
                state.interchange_text = interchange::write_edl(&snap.project);
                state.interchange_status = "Wrote CMX 3600 EDL from timeline".to_owned();
            }
            if ui.button("Export FCPXML").clicked() {
                state.interchange_text = interchange::export_fcpxml(&snap.project);
                state.interchange_status = "Exported FCPXML 1.9 document".to_owned();
            }
            if ui.button("Export OTIO").clicked() {
                state.interchange_text = interchange::export_otio(&snap.project);
                state.interchange_status = "Exported OpenTimelineIO JSON".to_owned();
            }
            if ui.button("Export AAF").on_hover_text("AAF is intentionally unsupported until a safe structured-storage writer exists").clicked() {
                state.interchange_status = match interchange::export_aaf(&snap.project) {
                    Ok(bytes) => format!("Wrote {} bytes", bytes.len()),
                    Err(err) => format!("AAF unavailable: {err}"),
                };
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("Parse EDL").clicked() {
                state.interchange_status = match interchange::parse_edl(
                    &state.interchange_text,
                    snap.project.timeline.fps.max(1),
                ) {
                    Ok(edl) => {
                        state.interchange_summary = format!(
                            "EDL '{}' @ {} fps: {} event(s) — {}",
                            edl.title,
                            edl.fps,
                            edl.events.len(),
                            edl.events
                                .iter()
                                .take(4)
                                .map(|e| format!(
                                    "#{} {} {} rec {}..{}",
                                    e.number, e.reel, e.transition, e.record_in, e.record_out
                                ))
                                .collect::<Vec<_>>()
                                .join("; ")
                        );
                        format!("Parsed {} EDL event(s)", edl.events.len())
                    }
                    Err(err) => format!("EDL parse error: {err}"),
                };
            }
            if ui.button("Import OTIO Summary").clicked() {
                state.interchange_status =
                    match interchange::import_otio_summary(&state.interchange_text) {
                        Ok(summary) => {
                            state.interchange_summary = format!(
                                "OTIO '{}': {} fps, {} track(s), {} clip(s)",
                                summary.name, summary.fps, summary.track_count, summary.clip_count
                            );
                            format!("OTIO summary: {} clip(s)", summary.clip_count)
                        }
                        Err(err) => format!("OTIO import error: {err}"),
                    };
            }
        });
        ui.label(
            RichText::new("Open, documented formats only. AAF export/import remains an explicit TODO because it needs a safe structured-storage writer.")
                .size(9.5_f32)
                .color(theme::TEXT_MUTED),
        );
        if !state.interchange_status.is_empty() {
            ui.label(
                RichText::new(&state.interchange_status)
                    .size(10.0_f32)
                    .color(theme::ACCENT_AMBER),
            );
        }
        if !state.interchange_summary.is_empty() {
            ui.label(
                RichText::new(&state.interchange_summary)
                    .size(10.0_f32)
                    .color(theme::TEXT_SECONDARY),
            );
        }
        ui.add(
            egui::TextEdit::multiline(&mut state.interchange_text)
                .desired_rows(12)
                .desired_width(f32::INFINITY)
                .font(egui::TextStyle::Monospace),
        );
    });
}

fn draw_licensing_tab(
    ui: &mut egui::Ui,
    engine: &mut EditorEngine,
    snap: &EditorSnapshot,
    state: &mut PluginsPageState,
) {
    let warnings = engine.plugin_registry().license_warnings();
    let licenses = engine.plugin_registry().license_list();
    section(ui, "Plugin Licenses & Review Warnings", |ui| {
        if warnings.is_empty() {
            ui.label(
                RichText::new("No plugin license warnings.")
                    .size(10.5_f32)
                    .color(theme::ACCENT_GREEN),
            );
        } else {
            for warning in &warnings {
                ui.label(
                    RichText::new(format!("⚠ {warning}"))
                        .size(10.5_f32)
                        .color(theme::ACCENT_RED),
                );
            }
        }
        egui::Grid::new("plugin_license_grid")
            .striped(true)
            .show(ui, |ui| {
                ui.strong("Plugin");
                ui.strong("Version");
                ui.strong("License");
                ui.end_row();
                for (name, version, license) in &licenses {
                    ui.label(name);
                    ui.label(RichText::new(version).monospace());
                    ui.label(RichText::new(license).color(theme::ACCENT_AMBER));
                    ui.end_row();
                }
            });
    });
    ui.add_space(6.0_f32);

    section(ui, "Engine & Dependency License Attestations", |ui| {
        ui.label(RichText::new("All dependencies are open-source compatible; full license texts ship in THIRD_PARTY_LICENSES at the repository root.").size(10.0_f32).color(theme::TEXT_SECONDARY));
        egui::Grid::new("dependency_license_grid")
            .striped(true)
            .show(ui, |ui| {
                ui.strong("Component");
                ui.strong("License");
                ui.strong("Purpose");
                ui.end_row();
                for (component, license, purpose) in [
                    ("eframe / egui 0.31", "MIT OR Apache-2.0", "Desktop UI"),
                    (
                        "wgpu 24 + pollster 0.4",
                        "MIT OR Apache-2.0 / Apache-2.0 OR MIT",
                        "Optional GPU grading with CPU fallback",
                    ),
                    (
                        "image 0.25",
                        "MIT OR Apache-2.0",
                        "PNG / JPEG / TIFF / WebP codecs",
                    ),
                    (
                        "tokio 1 + httparse 1",
                        "MIT / MIT OR Apache-2.0",
                        "nle-app async HTTP server + parser",
                    ),
                    (
                        "quick-xml 0.37",
                        "MIT OR Apache-2.0",
                        "SVG + FCPXML XML parsing",
                    ),
                    (
                        "rayon 1 + serde 1",
                        "MIT OR Apache-2.0",
                        "Bounded pools & serialization",
                    ),
                    (
                        "proptest 1 (dev)",
                        "MIT OR Apache-2.0",
                        "Property / fuzz-style tests",
                    ),
                ] {
                    ui.label(component);
                    ui.label(
                        RichText::new(license)
                            .size(10.0_f32)
                            .color(theme::TEXT_SECONDARY),
                    );
                    ui.label(
                        RichText::new(purpose)
                            .size(10.0_f32)
                            .color(theme::TEXT_MUTED),
                    );
                    ui.end_row();
                }
            });
    });
    ui.add_space(6.0_f32);

    section(ui, "Session Summary", |ui| {
        let jobs = engine.render_queue().all_jobs();
        ui.label(
            RichText::new(format!(
                "Project '{}' · {} fps · {} track(s) · {} media asset(s) · {} path(s) · {} plugin(s) · {} asset(s) · {} render job(s)",
                snap.project.name,
                snap.project.timeline.fps,
                snap.project.timeline.tracks.len(),
                snap.project.media_pool.len(),
                engine.plugin_registry().search_dirs.len(),
                engine.plugin_registry().entries.len(),
                engine.asset_library().assets.len(),
                jobs.len(),
            ))
            .size(10.5_f32)
            .color(theme::TEXT_SECONDARY),
        );
        if !state.interchange_status.is_empty() {
            ui.label(
                RichText::new(&state.interchange_status)
                    .size(9.5_f32)
                    .color(theme::TEXT_MUTED),
            );
        }
    });
}
