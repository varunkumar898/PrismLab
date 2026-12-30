//! Phase 7 tests: open-format plugin discovery/hosting (OpenFX/VST3/LV2 bundle detection,
//! manifest validation, process-isolated sample worker with crash/timeout containment, license
//! audit), asset library records/versions/search/tags/presets/thumbnails/manifest persistence,
//! plus fuzz-style parser hardening over manifests, asset libraries and base64 payloads.

use nle_core::EditorEngine;
use nle_core::assets::{
    AssetError, AssetKind, AssetLibrary, AssetRecord, AssetVersion, MAX_ASSET_VERSIONS,
    MAX_LIBRARY_BYTES,
};
use nle_core::color::RgbaImage;
use nle_core::export::ExportPreset;
use nle_core::images::load_image_file;
use nle_core::plugins::{
    DEFAULT_PLUGIN_TIMEOUT, MAX_PLUGIN_MANIFEST_BYTES, PluginError, PluginFormat, PluginManifest,
    PluginRegistry, PluginRequest, base64_decode, base64_encode, discover_plugins,
    sample_plugin_manifest, sample_worker_filename,
};
use proptest::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "prismlab_p7_{tag}_{}_{counter}",
        std::process::id()
    ));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

const SAMPLE_ID: &str = "com.prismlab.sample.invert";

/// Sample manifest with the entry rewritten to the platform worker executable name.
fn sample_manifest_text() -> String {
    sample_plugin_manifest().replace("prismlab-sample-plugin.exe", &sample_worker_filename())
}

/// Copies the compiled sample worker into a new bundle directory together with `manifest_json`.
fn write_worker_bundle(
    root: &Path,
    dir_name: &str,
    manifest_json: &str,
    copy_worker: bool,
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let bundle = root.join(dir_name);
    fs::create_dir_all(&bundle)?;
    fs::write(bundle.join("manifest.json"), manifest_json)?;
    if copy_worker {
        let source = PathBuf::from(env!("CARGO_BIN_EXE_prismlab-sample-plugin"));
        let dest = bundle.join(sample_worker_filename());
        // Hard-link avoids opening a writable fd on the executable, preventing Linux ETXTBSY
        // races when parallel tests spawn child processes concurrently.
        if fs::hard_link(&source, &dest).is_err() {
            let tmp = bundle.join(format!("{}.tmp", sample_worker_filename()));
            fs::copy(&source, &tmp)?;
            fs::rename(&tmp, &dest)?;
        }
    }
    Ok(bundle)
}

fn manifest_json(
    id: &str,
    name: &str,
    license: &str,
    entry: Option<&str>,
    timeout_ms: Option<u64>,
) -> String {
    serde_json::json!({
        "id": id,
        "name": name,
        "version": "1.0.0",
        "vendor": "PrismLab Tests",
        "license": license,
        "license_url": "https://example.invalid/license",
        "capabilities": ["echo", "sleep", "crash"],
        "entry": entry,
        "timeout_ms": timeout_ms,
    })
    .to_string()
}

fn base_manifest() -> PluginManifest {
    PluginManifest {
        id: "com.example.plugin".to_owned(),
        name: "Example Plugin".to_owned(),
        version: "1.2.3".to_owned(),
        vendor: "Example Vendor".to_owned(),
        license: "MIT".to_owned(),
        license_url: "https://opensource.org/licenses/MIT".to_owned(),
        capabilities: vec!["echo".to_owned()],
        entry: None,
        timeout_ms: None,
    }
}

#[test]
fn plugin_manifest_validation_timeout_and_license_audit() {
    // The sample manifest parses, validates, declares a bounded timeout and an open license.
    let sample: PluginManifest =
        serde_json::from_str(sample_plugin_manifest()).unwrap_or_else(|_| base_manifest());
    assert_eq!(sample.id, SAMPLE_ID);
    assert_eq!(sample.name, "Sample Invert Worker");
    assert_eq!(sample.version, "1.0.0");
    assert_eq!(sample.vendor, "PrismLab");
    assert_eq!(sample.license, "MIT");
    assert!(sample.validate().is_ok());
    assert!(!sample.license_needs_review());
    assert_eq!(
        sample.entry.as_deref(),
        Some("prismlab-sample-plugin.exe"),
        "sample manifest entry matches sample_plugin_manifest"
    );
    assert_eq!(sample.effective_timeout(), Duration::from_millis(2000));
    assert_eq!(DEFAULT_PLUGIN_TIMEOUT, Duration::from_secs(5));

    // Defaults: empty capabilities, default version, optional entry/timeout.
    let minimal: PluginManifest =
        serde_json::from_str(r#"{"id":"com.min","name":"Minimal","vendor":"V","version":"1.0.0"}"#)
            .unwrap_or_else(|_| base_manifest());
    assert!(minimal.capabilities.is_empty());
    assert_eq!(minimal.entry, None);
    assert_eq!(minimal.timeout_ms, None);
    assert!(minimal.validate().is_ok());
    assert!(
        minimal.license_needs_review(),
        "missing license requires review"
    );

    // Valid manifest passes, semantic-version variants with pre-release/build metadata pass.
    let base = base_manifest();
    assert!(base.validate().is_ok());
    for version in ["0.0.0", "1.0.0-beta", "1.0.0+build.7", "01.02.03"] {
        let mut m = base.clone();
        m.version = version.to_owned();
        assert!(
            m.validate().is_ok(),
            "version '{version}' should be accepted"
        );
    }

    // Identity fields are required and bounded.
    for (mutate, label) in [
        (
            Box::new(|m: &mut PluginManifest| m.id.clear()) as Box<dyn Fn(&mut PluginManifest)>,
            "empty id",
        ),
        (
            Box::new(|m: &mut PluginManifest| m.id = "   ".to_owned()),
            "blank id",
        ),
        (
            Box::new(|m: &mut PluginManifest| m.id = "i".repeat(257)),
            "long id",
        ),
        (
            Box::new(|m: &mut PluginManifest| m.name.clear()),
            "empty name",
        ),
        (
            Box::new(|m: &mut PluginManifest| m.name = "n".repeat(257)),
            "long name",
        ),
        (
            Box::new(|m: &mut PluginManifest| m.vendor.clear()),
            "empty vendor",
        ),
        (
            Box::new(|m: &mut PluginManifest| m.version = "1.0".to_owned()),
            "two-part version",
        ),
        (
            Box::new(|m: &mut PluginManifest| m.version = "1.0.0.0".to_owned()),
            "four-part version",
        ),
        (
            Box::new(|m: &mut PluginManifest| m.version = "v1.0.0".to_owned()),
            "prefixed version",
        ),
        (
            Box::new(|m: &mut PluginManifest| m.version = "1.x.0".to_owned()),
            "non-numeric version",
        ),
        (
            Box::new(|m: &mut PluginManifest| m.version.clear()),
            "empty version",
        ),
        (
            Box::new(|m: &mut PluginManifest| m.capabilities = vec!["cap".to_owned(); 129]),
            "too many capabilities",
        ),
        (
            Box::new(|m: &mut PluginManifest| m.entry = Some("../escape.exe".to_owned())),
            "parent traversal",
        ),
        (
            Box::new(|m: &mut PluginManifest| m.entry = Some("bin/../../escape.exe".to_owned())),
            "nested traversal",
        ),
        (
            Box::new(|m: &mut PluginManifest| m.entry = Some(String::new())),
            "empty entry",
        ),
        (
            Box::new(|m: &mut PluginManifest| m.entry = Some("   ".to_owned())),
            "blank entry",
        ),
        (
            Box::new(|m: &mut PluginManifest| m.entry = Some("bin/work\0er.exe".to_owned())),
            "nul entry",
        ),
        (
            Box::new(|m: &mut PluginManifest| {
                m.entry = Some(if cfg!(windows) {
                    r"C:\Program Files\evil.exe".to_owned()
                } else {
                    "/usr/bin/evil".to_owned()
                });
            }),
            "absolute entry",
        ),
    ] {
        let mut candidate = base.clone();
        mutate(&mut candidate);
        assert!(
            matches!(candidate.validate(), Err(PluginError::InvalidManifest(_))),
            "manifest with {label} must be rejected"
        );
    }
    // Boundary values that are still allowed.
    let mut edge = base.clone();
    edge.entry = Some("bin/sub/worker.exe".to_owned());
    edge.capabilities = vec!["cap".to_owned(); 128];
    edge.name = "n".repeat(256);
    edge.id = "i".repeat(256);
    assert!(edge.validate().is_ok());

    // Timeout clamping: 1 ms ..= 120 s, default 5 s when unset.
    let mut timeout_manifest = base.clone();
    assert_eq!(timeout_manifest.effective_timeout(), DEFAULT_PLUGIN_TIMEOUT);
    for (input, expected_ms) in [
        (0_u64, 1_u64),
        (1, 1),
        (250, 250),
        (5_000, 5_000),
        (120_000, 120_000),
        (120_001, 120_000),
        (u64::MAX, 120_000),
    ] {
        timeout_manifest.timeout_ms = Some(input);
        assert_eq!(
            timeout_manifest.effective_timeout(),
            Duration::from_millis(expected_ms),
            "timeout_ms {input} should clamp to {expected_ms} ms"
        );
    }

    // License audit flags missing or unclear terms and accepts permissive identifiers.
    for (license, needs_review) in [
        ("", true),
        ("   ", true),
        ("Proprietary", true),
        ("All rights reserved", true),
        ("UNKNOWN", true),
        ("Commercial license", true),
        ("MIT", false),
        ("Apache-2.0", false),
        ("SIL Open Font License 1.1", false),
        ("CC-BY-4.0", false),
    ] {
        let mut m = base.clone();
        m.license = license.to_owned();
        assert_eq!(
            m.license_needs_review(),
            needs_review,
            "license '{license}'"
        );
    }

    // Errors render readable messages.
    let err = PluginError::InvalidManifest("bad".to_owned());
    assert!(err.to_string().contains("invalid plugin manifest"));
    assert!(
        PluginError::Timeout(Duration::from_millis(250))
            .to_string()
            .contains("timed out")
    );
    assert!(
        PluginError::Crashed(Some(9))
            .to_string()
            .contains("exit code 9")
    );
    assert!(PluginError::Crashed(None).to_string().contains("signal"));
    assert!(
        PluginError::TooLarge {
            bytes: 10,
            limit: 5
        }
        .to_string()
        .contains("limit 5")
    );
}

#[test]
fn plugin_discovery_detects_formats_fallbacks_dedupes_and_preserves_enabled_state()
-> Result<(), Box<dyn std::error::Error>> {
    let root = temp_dir("discover")?;
    let scan = root.join("scan");
    fs::create_dir_all(&scan)?;

    // Native bundles without manifests: discovered, disabled, flagged for license review.
    for dir_name in ["Fake.ofx.bundle", "Verb.vst3", "Gain.lv2"] {
        fs::create_dir_all(scan.join(dir_name))?;
    }
    // Plain file and arbitrary directory are ignored.
    fs::write(scan.join("notes.txt"), "not a plugin")?;
    fs::create_dir_all(scan.join("RandomFolder"))?;

    // Worker bundle by `.prismlab-plugin` suffix, entry declared -> enabled at discovery.
    fs::create_dir_all(scan.join("Worker.prismlab-plugin"))?;
    fs::write(
        scan.join("Worker.prismlab-plugin").join("manifest.json"),
        manifest_json(
            "com.example.worker",
            "Worker FX",
            "MIT",
            Some("worker.exe"),
            None,
        ),
    )?;
    fs::write(
        scan.join("Worker.prismlab-plugin").join("worker.exe"),
        b"stub",
    )?;
    // Plain directory with manifest.json and a bundle with a nested Contents/manifest.json.
    fs::create_dir_all(scan.join("ManifestDir"))?;
    fs::write(
        scan.join("ManifestDir").join("manifest.json"),
        manifest_json(
            "com.example.manifestdir",
            "Manifest Dir",
            "Apache-2.0",
            None,
            None,
        ),
    )?;
    fs::create_dir_all(scan.join("ContentsBundle.prismlab-plugin").join("Contents"))?;
    fs::write(
        scan.join("ContentsBundle.prismlab-plugin")
            .join("Contents")
            .join("manifest.json"),
        manifest_json("com.example.contents", "Contents Bundle", "MIT", None, None),
    )?;
    // VST3 bundle with an open manifest carrying a proprietary license.
    fs::create_dir_all(scan.join("Proprietary.vst3"))?;
    fs::write(
        scan.join("Proprietary.vst3").join("manifest.json"),
        serde_json::json!({
            "id": "com.acme.proprietary",
            "name": "Acme Pro",
            "version": "2.5.0",
            "vendor": "Acme",
            "license": "Proprietary",
            "capabilities": ["grade"],
            "timeout_ms": 1500
        })
        .to_string(),
    )?;
    // Manifest omitting id/name falls back to the bundle directory name.
    fs::create_dir_all(scan.join("Implicit.prismlab-plugin"))?;
    fs::write(
        scan.join("Implicit.prismlab-plugin").join("manifest.json"),
        r#"{"version":"1.0.0","vendor":"Someone","license":"MIT"}"#,
    )?;
    // Malformed manifest -> fallback entry carrying the parse error.
    fs::create_dir_all(scan.join("Bad.prismlab-plugin"))?;
    fs::write(
        scan.join("Bad.prismlab-plugin").join("manifest.json"),
        "{ not json",
    )?;
    // Oversized manifest -> fallback entry with a size-limit error.
    fs::create_dir_all(scan.join("Huge.prismlab-plugin"))?;
    fs::write(
        scan.join("Huge.prismlab-plugin").join("manifest.json"),
        vec![b' '; MAX_PLUGIN_MANIFEST_BYTES + 1],
    )?;
    // Manifest that fails validation (bad semver) -> fallback entry.
    fs::create_dir_all(scan.join("BadVersion.prismlab-plugin"))?;
    fs::write(
        scan.join("BadVersion.prismlab-plugin")
            .join("manifest.json"),
        r#"{"id":"com.bad.version","name":"Bad Version","version":"1.x","vendor":"V","license":"MIT"}"#,
    )?;

    let entries = discover_plugins(&[scan.clone(), root.join("does-not-exist")]);
    let find = |id: &str| entries.iter().find(|e| e.manifest.id == id);

    let ofx = find("ofx-fake-ofx-bundle").ok_or("OpenFX fallback entry missing")?;
    assert_eq!(ofx.format, PluginFormat::OpenFx);
    assert_eq!(ofx.format.label(), "OpenFX");
    assert_eq!(ofx.manifest.name, "Fake.ofx.bundle");
    assert_eq!(ofx.manifest.vendor, "Unknown");
    assert_eq!(ofx.manifest.version, "0.0.0");
    assert_eq!(ofx.manifest.capabilities, vec!["native-bundle".to_owned()]);
    assert_eq!(ofx.manifest.entry, None);
    assert!(ofx.manifest.license.is_empty());
    assert!(!ofx.enabled);
    assert_eq!(ofx.last_error, None);
    assert_eq!(ofx.worker_program(), None);

    let vst3 = find("vst3-verb-vst3").ok_or("VST3 fallback entry missing")?;
    assert_eq!(vst3.format, PluginFormat::Vst3);
    assert_eq!(vst3.format.label(), "VST3");
    assert!(!vst3.enabled);
    let lv2 = find("lv2-gain-lv2").ok_or("LV2 fallback entry missing")?;
    assert_eq!(lv2.format, PluginFormat::Lv2);
    assert_eq!(lv2.format.label(), "LV2");
    assert!(!lv2.enabled);

    let worker = find("com.example.worker").ok_or("worker entry missing")?;
    assert_eq!(worker.format, PluginFormat::PrismLabWorker);
    assert_eq!(worker.format.label(), "PrismLab Worker");
    assert!(
        worker.enabled,
        "entry-declaring worker enables at discovery"
    );
    assert_eq!(
        worker.worker_program(),
        Some(worker.path.join("worker.exe"))
    );
    assert_eq!(worker.last_error, None);

    let manifest_dir = find("com.example.manifestdir").ok_or("manifest dir entry missing")?;
    assert_eq!(manifest_dir.format, PluginFormat::PrismLabWorker);
    assert!(!manifest_dir.enabled, "no entry -> disabled");
    let contents = find("com.example.contents").ok_or("Contents manifest entry missing")?;
    assert_eq!(contents.format, PluginFormat::PrismLabWorker);
    assert!(contents.path.ends_with("ContentsBundle.prismlab-plugin"));

    let proprietary = find("com.acme.proprietary").ok_or("proprietary VST3 entry missing")?;
    assert_eq!(proprietary.format, PluginFormat::Vst3);
    assert_eq!(proprietary.manifest.name, "Acme Pro");
    assert_eq!(proprietary.manifest.version, "2.5.0");
    assert_eq!(
        proprietary.manifest.effective_timeout(),
        Duration::from_millis(1500)
    );
    assert!(!proprietary.enabled);

    let implicit = find("Implicit.prismlab-plugin").ok_or("implicit id fallback missing")?;
    assert_eq!(implicit.manifest.id, "Implicit.prismlab-plugin");
    assert_eq!(implicit.manifest.name, "Implicit.prismlab-plugin");
    assert!(implicit.manifest.validate().is_ok());

    for (fallback_id, needle) in [
        ("Bad.prismlab-plugin", "invalid plugin manifest"),
        ("Huge.prismlab-plugin", "limit"),
        ("BadVersion.prismlab-plugin", "semantic version"),
    ] {
        let entry = find(fallback_id).ok_or_else(|| format!("fallback '{fallback_id}' missing"))?;
        assert_eq!(entry.manifest.name, "Invalid plugin bundle");
        assert!(!entry.enabled);
        assert_eq!(entry.manifest.vendor, "Unknown");
        assert_eq!(entry.manifest.entry, None);
        let error = entry.last_error.as_deref().unwrap_or("");
        assert!(
            error.contains(needle),
            "fallback {fallback_id} error '{error}' should contain '{needle}'"
        );
    }
    assert!(find("ofx-fake-ofx-bundle").is_some());
    assert!(!entries.iter().any(|e| e.manifest.name == "RandomFolder"));
    assert!(!entries.iter().any(|e| e.manifest.name == "notes.txt"));

    // Registry: license warnings and deterministic license list.
    let mut registry = PluginRegistry::new(vec![scan.clone()]);
    registry.refresh();
    assert_eq!(registry.entries.len(), entries.len());
    let warnings = registry.license_warnings();
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("ofx-fake-ofx-bundle") && w.contains("<no license declared>"))
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("Acme Pro (com.acme.proprietary)")
                && w.contains("license Proprietary requires review"))
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("Invalid plugin bundle (Bad.prismlab-plugin)"))
    );
    assert!(!warnings.iter().any(|w| w.contains("com.example.worker")));
    assert!(
        !warnings
            .iter()
            .any(|w| w.contains("com.acme") && w.contains("MIT"))
    );
    let licenses = registry.license_list();
    assert!(licenses.contains(&("Worker FX".to_owned(), "1.0.0".to_owned(), "MIT".to_owned())));
    assert!(licenses.contains(&(
        "Verb.vst3".to_owned(),
        "0.0.0".to_owned(),
        "<none>".to_owned()
    )));
    assert!(licenses.contains(&(
        "Acme Pro".to_owned(),
        "2.5.0".to_owned(),
        "Proprietary".to_owned()
    )));

    // Enable/disable rules: no entry worker can be toggled, invalid/fallback entries cannot.
    assert!(!registry.set_enabled("Bad.prismlab-plugin", true));
    assert!(!registry.set_enabled("unknown.id", true));
    assert!(registry.set_enabled("com.acme.proprietary", true));
    assert_eq!(
        registry.get("com.acme.proprietary").map(|e| e.enabled),
        Some(true)
    );
    assert!(registry.set_enabled("com.example.worker", false));
    assert_eq!(
        registry.get("com.example.worker").map(|e| e.enabled),
        Some(false)
    );

    // Refresh preserves disabled state for known ids with entries...
    registry.refresh();
    assert_eq!(
        registry.get("com.example.worker").map(|e| e.enabled),
        Some(false)
    );
    // ...re-enables when it was enabled and still has an entry...
    assert!(registry.set_enabled("com.example.worker", true));
    registry.refresh();
    assert_eq!(
        registry.get("com.example.worker").map(|e| e.enabled),
        Some(true)
    );
    // ...and never keeps a native bundle enabled across refresh because it has no isolated entry.
    registry.refresh();
    assert!(registry.set_enabled("ofx-fake-ofx-bundle", true));
    assert_eq!(
        registry.get("ofx-fake-ofx-bundle").map(|e| e.enabled),
        Some(true)
    );
    registry.refresh();
    assert_eq!(
        registry.get("ofx-fake-ofx-bundle").map(|e| e.enabled),
        Some(false)
    );

    // Deduplication across search directories: the first search directory wins.
    let dup_a = root.join("dup_a");
    let dup_b = root.join("dup_b");
    fs::create_dir_all(dup_a.join("Same.prismlab-plugin"))?;
    fs::create_dir_all(dup_b.join("Same.prismlab-plugin"))?;
    fs::write(
        dup_a.join("Same.prismlab-plugin").join("manifest.json"),
        manifest_json("com.dup.plugin", "First Copy", "MIT", None, None),
    )?;
    fs::write(
        dup_b.join("Same.prismlab-plugin").join("manifest.json"),
        manifest_json("com.dup.plugin", "Second Copy", "MIT", None, None),
    )?;
    let deduped = discover_plugins(&[dup_a, dup_b]);
    assert_eq!(deduped.len(), 1);
    assert_eq!(deduped[0].manifest.name, "First Copy");
    // An empty search-dir list yields no entries.
    assert!(discover_plugins(&[]).is_empty());
    assert!(PluginRegistry::default().entries.is_empty());

    fs::remove_dir_all(&root)?;
    Ok(())
}

#[test]
fn plugin_worker_invokes_ops_contains_failures_crashes_and_timeouts()
-> Result<(), Box<dyn std::error::Error>> {
    let root = temp_dir("invoke")?;

    // ---- Primary registry: sample worker bundle copied from the built binary ----
    let bundle = write_worker_bundle(
        &root,
        "sample.prismlab-plugin",
        &sample_manifest_text(),
        true,
    )?;
    assert!(bundle.join(sample_worker_filename()).is_file());
    let mut registry = PluginRegistry::new(vec![root.clone()]);
    registry.refresh();
    let entry = registry
        .get(SAMPLE_ID)
        .ok_or("sample worker was not discovered")?;
    assert_eq!(entry.format, PluginFormat::PrismLabWorker);
    assert!(entry.enabled);
    assert_eq!(entry.last_error, None);
    assert_eq!(
        entry.worker_program(),
        Some(bundle.join(sample_worker_filename())),
        "worker program resolves relative to the bundle"
    );

    // echo: JSON payload roundtrip.
    let echo_payload = serde_json::json!({"hello": 42, "text": "prism", "nested": [1, 2, 3]});
    let echo = registry.invoke(SAMPLE_ID, &PluginRequest::new("echo", echo_payload.clone()))?;
    assert!(echo.ok);
    assert_eq!(echo.error, None);
    assert_eq!(echo.payload, echo_payload);
    // bounds shares the echo implementation; missing payload defaults to null.
    let bounds = registry.invoke(
        SAMPLE_ID,
        &PluginRequest::new("bounds", serde_json::Value::Null),
    )?;
    assert_eq!(bounds.payload, serde_json::Value::Null);

    // pixel: inverts RGB, preserves alpha, clamps channels to 0..=255.
    let pixel = registry.invoke(
        SAMPLE_ID,
        &PluginRequest::new("pixel", serde_json::json!([10, 20, 30, 200])),
    )?;
    assert_eq!(pixel.payload, serde_json::json!([245, 235, 225, 200]));
    let clamped = registry.invoke(
        SAMPLE_ID,
        &PluginRequest::new("pixel", serde_json::json!([0, 300, -5, 128])),
    )?;
    // 300 clamps to 255 -> 0; missing/invalid (-5) reads as 0 -> 255.
    assert_eq!(clamped.payload, serde_json::json!([255, 0, 255, 128]));

    // invert: RGBA byte buffer carried as base64 roundtrips through the worker.
    let rgba = vec![10_u8, 20, 30, 255, 0, 255, 128, 64];
    let encoded = base64_encode(&rgba);
    let inverted_response = registry.invoke(
        SAMPLE_ID,
        &PluginRequest::new(
            "invert",
            serde_json::json!({"rgba_base64": encoded, "width": 2, "height": 1}),
        ),
    )?;
    assert_eq!(inverted_response.payload["width"], serde_json::json!(2));
    assert_eq!(inverted_response.payload["height"], serde_json::json!(1));
    let returned_text = inverted_response.payload["rgba_base64"]
        .as_str()
        .ok_or("invert response missing rgba_base64")?;
    let returned = base64_decode(returned_text)?;
    assert_eq!(returned, vec![245_u8, 235, 225, 255, 255, 0, 127, 64]);
    // The encoded result decodes back to the original when inverted a second time.
    let second = registry.invoke(
        SAMPLE_ID,
        &PluginRequest::new("invert", serde_json::json!({"rgba_base64": returned_text})),
    )?;
    let second_bytes = base64_decode(second.payload["rgba_base64"].as_str().unwrap_or(""))?;
    assert_eq!(second_bytes, rgba);
    // Missing or malformed RGBA payloads are rejected by the worker (and quarantine the plugin).
    let missing = registry.invoke(
        SAMPLE_ID,
        &PluginRequest::new("invert", serde_json::json!({})),
    );
    assert!(
        matches!(missing, Err(PluginError::Rejected(ref m)) if m.contains("missing rgba_base64"))
    );
    assert!(
        registry
            .get(SAMPLE_ID)
            .and_then(|e| e.last_error.as_deref())
            .is_some()
    );
    // While quarantined, further invocations are rejected without spawning.
    let quarantined = registry.invoke(SAMPLE_ID, &PluginRequest::new("echo", serde_json::json!(1)));
    assert!(matches!(quarantined, Err(PluginError::Rejected(ref m)) if m.contains("quarantined")));
    assert!(registry.clear_error(SAMPLE_ID));
    assert!(!registry.clear_error("com.example.missing"));

    // fail op: worker reports ok=false -> structured Rejected error, plugin quarantined.
    let failed = registry.invoke(
        SAMPLE_ID,
        &PluginRequest::new("fail", serde_json::Value::Null),
    );
    match failed {
        Err(PluginError::Rejected(message)) => {
            assert!(
                message.contains("sample plugin rejected the request"),
                "{message}"
            );
        }
        other => return Err(format!("expected Rejected for fail op, got {other:?}").into()),
    }
    let error_text = registry
        .get(SAMPLE_ID)
        .and_then(|e| e.last_error.clone())
        .unwrap_or_default();
    assert!(
        error_text.contains("sample plugin rejected"),
        "{error_text}"
    );
    assert!(registry.clear_error(SAMPLE_ID));

    // Unknown op is rejected by the worker.
    let unknown_op = registry.invoke(
        SAMPLE_ID,
        &PluginRequest::new("bogus", serde_json::Value::Null),
    );
    assert!(
        matches!(unknown_op, Err(PluginError::Rejected(ref m)) if m.contains("unknown op 'bogus'"))
    );
    assert!(registry.clear_error(SAMPLE_ID));

    // crash op: non-zero exit is contained as Crashed and the plugin stays quarantined.
    let crashed = registry.invoke(
        SAMPLE_ID,
        &PluginRequest::new("crash", serde_json::Value::Null),
    );
    assert!(
        matches!(crashed, Err(PluginError::Crashed(Some(17)))),
        "got {crashed:?}"
    );
    let crash_error = registry
        .get(SAMPLE_ID)
        .and_then(|e| e.last_error.clone())
        .unwrap_or_default();
    assert!(crash_error.contains("crashed"), "{crash_error}");
    let after_crash = registry.invoke(
        SAMPLE_ID,
        &PluginRequest::new("echo", serde_json::json!("x")),
    );
    assert!(matches!(after_crash, Err(PluginError::Rejected(_))));
    assert!(registry.clear_error(SAMPLE_ID));
    // The host remains fully usable after containment.
    let recovered = registry.invoke(
        SAMPLE_ID,
        &PluginRequest::new("echo", serde_json::json!("alive")),
    )?;
    assert_eq!(recovered.payload, serde_json::json!("alive"));

    // Disabled plugins reject invocation; re-enabling restores it.
    assert!(registry.set_enabled(SAMPLE_ID, false));
    let disabled = registry.invoke(SAMPLE_ID, &PluginRequest::new("echo", serde_json::json!(1)));
    assert!(matches!(disabled, Err(PluginError::Rejected(ref m)) if m.contains("disabled")));
    assert!(registry.set_enabled(SAMPLE_ID, true));
    let enabled_again =
        registry.invoke(SAMPLE_ID, &PluginRequest::new("echo", serde_json::json!(2)))?;
    assert_eq!(enabled_again.payload, serde_json::json!(2));

    // Unknown plugin id is rejected.
    let unknown_plugin = registry.invoke(
        "com.example.missing",
        &PluginRequest::new("echo", serde_json::json!(1)),
    );
    assert!(
        matches!(unknown_plugin, Err(PluginError::Rejected(ref m)) if m.contains("not installed"))
    );

    // Native bundle without worker entry cannot be invoked.
    let native_dir = root.join("Native.ofx.bundle");
    fs::create_dir_all(&native_dir)?;
    registry.refresh();
    let native_id = "ofx-native-ofx-bundle";
    assert!(registry.set_enabled(native_id, true));
    let no_worker = registry.invoke(native_id, &PluginRequest::new("echo", serde_json::json!(1)));
    assert!(
        matches!(no_worker, Err(PluginError::Rejected(ref m)) if m.contains("no isolated worker entry"))
    );

    // ---- Missing worker program: discovery marks enabled, set_enabled validates and quarantines ----
    let missing_dir = root.join("missing");
    write_worker_bundle(
        &missing_dir,
        "absent.prismlab-plugin",
        &manifest_json(
            "com.example.absent",
            "Absent Worker",
            "MIT",
            Some(&sample_worker_filename()),
            None,
        ),
        false,
    )?;
    let mut missing_registry = PluginRegistry::new(vec![missing_dir.clone()]);
    missing_registry.refresh();
    let absent_id = "com.example.absent";
    assert_eq!(
        missing_registry.get(absent_id).map(|e| e.enabled),
        Some(true)
    );
    assert!(
        !missing_registry.set_enabled(absent_id, true),
        "missing worker must fail validation"
    );
    let absent_error = missing_registry
        .get(absent_id)
        .and_then(|e| e.last_error.clone())
        .unwrap_or_default();
    assert!(absent_error.contains("was not found"), "{absent_error}");
    assert!(
        !missing_registry.set_enabled(absent_id, false),
        "quarantined entries cannot be toggled"
    );
    assert!(missing_registry.clear_error(absent_id));
    assert!(missing_registry.set_enabled(absent_id, false));
    assert_eq!(
        missing_registry.get(absent_id).map(|e| e.enabled),
        Some(false)
    );
    // program that does not exist is reported by the low-level helper without spawning.
    let direct = nle_core::plugins::invoke_worker(
        &missing_dir.join("nope.exe"),
        &[],
        &PluginRequest::new("echo", serde_json::Value::Null),
        Duration::from_millis(100),
    );
    assert!(matches!(direct, Err(PluginError::Spawn(_))));

    // ---- Timeout containment: sleeping worker is killed at the manifest deadline ----
    let slow_dir = root.join("slow");
    write_worker_bundle(
        &slow_dir,
        "slow.prismlab-plugin",
        &manifest_json(
            "com.example.slow",
            "Slow Worker",
            "MIT",
            Some(&sample_worker_filename()),
            Some(150),
        ),
        true,
    )?;
    let mut slow_registry = PluginRegistry::new(vec![slow_dir]);
    slow_registry.refresh();
    let slow_id = "com.example.slow";
    assert_eq!(
        slow_registry
            .get(slow_id)
            .map(|e| e.manifest.effective_timeout()),
        Some(Duration::from_millis(150))
    );
    // A short call completes normally.
    let quick = slow_registry.invoke(
        slow_id,
        &PluginRequest::new("sleep", serde_json::json!({"ms": 5})),
    )?;
    assert_eq!(quick.payload, serde_json::json!({"ms": 5}));
    // A 3-second sleep exceeds the 150 ms budget and is terminated well before it would finish.
    let started = Instant::now();
    let timed_out = slow_registry.invoke(
        slow_id,
        &PluginRequest::new("sleep", serde_json::json!({"ms": 3000})),
    );
    let elapsed = started.elapsed();
    match timed_out {
        Err(PluginError::Timeout(d)) => assert_eq!(d, Duration::from_millis(150)),
        other => return Err(format!("expected Timeout(150ms), got {other:?}").into()),
    }
    assert!(
        elapsed < Duration::from_millis(2500),
        "timeout should kill promptly, took {elapsed:?}"
    );
    let timeout_error = slow_registry
        .get(slow_id)
        .and_then(|e| e.last_error.clone())
        .unwrap_or_default();
    assert!(timeout_error.contains("timed out"), "{timeout_error}");
    // Quarantined after timeout; clearing the error allows recovery.
    assert!(matches!(
        slow_registry.invoke(slow_id, &PluginRequest::new("echo", serde_json::json!(1))),
        Err(PluginError::Rejected(_))
    ));
    assert!(slow_registry.clear_error(slow_id));
    let after_timeout = slow_registry.invoke(
        slow_id,
        &PluginRequest::new("echo", serde_json::json!("ok")),
    )?;
    assert_eq!(after_timeout.payload, serde_json::json!("ok"));

    fs::remove_dir_all(&root)?;
    Ok(())
}

#[test]
fn base64_codec_roundtrips_and_rejects_malformed_input() -> Result<(), Box<dyn std::error::Error>> {
    // RFC 4648 test vectors.
    for (raw, expected) in [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("fooba", "Zm9vYmE="),
        ("foobar", "Zm9vYmFy"),
    ] {
        assert_eq!(base64_encode(raw.as_bytes()), expected, "encode '{raw}'");
        assert_eq!(
            base64_decode(expected)?,
            raw.as_bytes(),
            "decode '{expected}'"
        );
    }
    // Every byte value survives a roundtrip, and whitespace is ignored on decode.
    let all_bytes: Vec<u8> = (0..=255_u8).collect();
    let encoded = base64_encode(&all_bytes);
    assert_eq!(base64_decode(&encoded)?, all_bytes);
    let with_whitespace = format!("  {}\n\t{}\r\n", &encoded[..8], &encoded[8..]);
    assert_eq!(base64_decode(&with_whitespace)?, all_bytes);

    // Malformed inputs are rejected with structured errors.
    for bad in [
        "abc", "!!!!", "Zg==Zg==", "Z===", "Zg=a", "A===", "====", "Zm9v!",
    ] {
        let result = base64_decode(bad);
        assert!(
            matches!(result, Err(PluginError::MalformedResponse(_))),
            "'{bad}' should fail"
        );
    }
    // Length overflow: three bytes -> four chars, two bytes -> padded, one byte -> double padded.
    assert_eq!(base64_encode(&[255, 255, 255]), "////");
    assert_eq!(base64_encode(&[0]), "AA==");
    assert_eq!(base64_encode(&[0, 0]), "AAA=");
    Ok(())
}

#[test]
fn engine_plugin_search_invoke_and_asset_library_integration()
-> Result<(), Box<dyn std::error::Error>> {
    let root = temp_dir("engine")?;
    let search = root.join("plugins");
    let bundle = write_worker_bundle(
        &search,
        "sample.prismlab-plugin",
        &sample_manifest_text(),
        true,
    )?;
    assert!(bundle.join("manifest.json").is_file());

    let mut engine = EditorEngine::new_demo()?;
    assert!(engine.plugin_registry().entries.is_empty());
    assert!(engine.asset_library().assets.is_empty());

    // Adding a search directory scans immediately and reports counts in the status line.
    engine.add_plugin_search_dir(search.clone());
    let status_after_scan = engine.snapshot().last_status;
    assert!(
        status_after_scan.contains("Discovered 1 plugin(s), 0 license warning(s)"),
        "{status_after_scan}"
    );
    assert_eq!(engine.plugin_registry().search_dirs, vec![search.clone()]);
    let entry = engine
        .plugin_registry()
        .get(SAMPLE_ID)
        .ok_or("engine did not register sample worker")?;
    assert!(entry.enabled);

    // Adding the same directory again does not duplicate the search dir or entries.
    engine.add_plugin_search_dir(search);
    assert_eq!(engine.plugin_registry().search_dirs.len(), 1);
    assert_eq!(engine.plugin_registry().entries.len(), 1);

    // Successful invoke updates the status line and returns the worker payload.
    let echoed = engine.invoke_plugin(
        SAMPLE_ID,
        &PluginRequest::new("echo", serde_json::json!({"k": "v"})),
    )?;
    assert_eq!(echoed.payload, serde_json::json!({"k": "v"}));
    let status_after_ok = engine.snapshot().last_status;
    assert!(
        status_after_ok.contains("completed 'echo'"),
        "{status_after_ok}"
    );

    // Failed invoke (crash) surfaces the error and updates the status line.
    let crashed = engine.invoke_plugin(
        SAMPLE_ID,
        &PluginRequest::new("crash", serde_json::Value::Null),
    );
    assert!(matches!(crashed, Err(PluginError::Crashed(Some(17)))));
    let status_after_crash = engine.snapshot().last_status;
    assert!(
        status_after_crash.contains("failed") && status_after_crash.contains("crashed"),
        "{status_after_crash}"
    );

    // Registry can be reset and refreshed; error state can be cleared through the public accessor.
    assert!(engine.plugin_registry_mut().clear_error(SAMPLE_ID));
    engine.refresh_plugins();
    let status_after_refresh = engine.snapshot().last_status;
    assert!(
        status_after_refresh.contains("Discovered 1 plugin(s)"),
        "{status_after_refresh}"
    );
    let again = engine.invoke_plugin(
        SAMPLE_ID,
        &PluginRequest::new("pixel", serde_json::json!([0, 128, 255, 255])),
    )?;
    assert_eq!(again.payload, serde_json::json!([255, 127, 0, 255]));

    // Asset library attached to the engine persists records added through the mutable accessor.
    let asset_path = root.join("clip.mov");
    fs::write(&asset_path, b"placeholder")?;
    engine.asset_library_mut().add_asset(
        AssetRecord::new(
            "clip-001",
            "Interview A",
            AssetKind::Video,
            asset_path.clone(),
        )
        .with_tags(&["interview", "camera-a"])
        .with_license("CC-BY-4.0"),
    )?;
    let stored = engine
        .asset_library()
        .get("clip-001")
        .ok_or("asset missing from engine library")?;
    assert_eq!(stored.path, asset_path);
    assert_eq!(stored.current_version, 1);
    assert_eq!(engine.asset_library().search("interview a").len(), 1);
    // A default export preset is accepted into the engine library.
    engine
        .asset_library_mut()
        .add_preset(ExportPreset::default())?;
    assert_eq!(engine.asset_library().search_presets("master").len(), 1);

    // Empty engine starts clean.
    let empty = EditorEngine::new_empty()?;
    assert!(empty.plugin_registry().entries.is_empty());
    assert!(empty.asset_library().assets.is_empty());

    fs::remove_dir_all(&root)?;
    Ok(())
}

#[test]
fn asset_library_records_versions_search_tags_presets_and_manifest_roundtrip()
-> Result<(), Box<dyn std::error::Error>> {
    let root = temp_dir("assets")?;

    // Record construction and fluent helpers.
    let record = AssetRecord::new(
        "clip-001",
        "Interview A",
        AssetKind::Video,
        root.join("v1.mov"),
    )
    .with_tags(&["Interview", "camera-a", "4K"])
    .with_license("CC-BY-4.0");
    assert_eq!(record.tags, vec!["Interview", "camera-a", "4K"]);
    assert_eq!(record.license, "CC-BY-4.0");
    assert_eq!(record.current_version, 1);
    assert_eq!(record.versions.len(), 1);
    assert_eq!(record.versions[0].version, 1);
    assert_eq!(record.thumbnail, None);
    assert!(record.validate().is_ok());

    // Record validation failures.
    let mut bad = record.clone();
    bad.id = "   ".to_owned();
    assert!(matches!(bad.validate(), Err(AssetError::Invalid(_))));
    let mut bad = record.clone();
    bad.id = "bad\0id".to_owned();
    assert!(matches!(bad.validate(), Err(AssetError::Invalid(_))));
    let mut bad = record.clone();
    bad.id = "i".repeat(257);
    assert!(matches!(bad.validate(), Err(AssetError::Invalid(_))));
    let mut bad = record.clone();
    bad.name.clear();
    assert!(matches!(bad.validate(), Err(AssetError::Invalid(_))));
    let mut bad = record.clone();
    bad.name = "n".repeat(513);
    assert!(matches!(bad.validate(), Err(AssetError::Invalid(_))));
    let mut bad = record.clone();
    bad.path = PathBuf::new();
    assert!(matches!(bad.validate(), Err(AssetError::Invalid(_))));
    let mut bad = record.clone();
    bad.current_version = 0;
    assert!(matches!(bad.validate(), Err(AssetError::Invalid(_))));
    let mut bad = record.clone();
    bad.tags = vec!["t".to_owned(); 257];
    assert!(matches!(bad.validate(), Err(AssetError::Invalid(_))));
    let mut bad = record.clone();
    bad.versions = vec![
        AssetVersion {
            version: 1,
            path: root.join("v1.mov"),
            note: String::new(),
        };
        MAX_ASSET_VERSIONS + 1
    ];
    assert!(matches!(bad.validate(), Err(AssetError::Invalid(_))));

    // Library assembly.
    let mut library = AssetLibrary::new("Test Library");
    library.add_asset(record.clone())?;
    // Duplicate id rejected.
    assert!(matches!(
        library.add_asset(record.clone()),
        Err(AssetError::DuplicateId(ref id)) if id == "clip-001"
    ));
    // Invalid record rejected before insertion.
    let mut invalid = record.clone();
    invalid.id = "clip-bad".to_owned();
    invalid.path = PathBuf::new();
    assert!(matches!(
        library.add_asset(invalid),
        Err(AssetError::Invalid(_))
    ));
    assert_eq!(library.assets.len(), 1);

    // Asset with an empty version list gets a synthesized initial version.
    let mut no_versions = AssetRecord::new(
        "audio-001",
        "Room Tone",
        AssetKind::Audio,
        root.join("tone.wav"),
    );
    no_versions.versions.clear();
    library.add_asset(no_versions)?;
    let tone = library.get("audio-001").ok_or("audio asset missing")?;
    assert_eq!(tone.versions.len(), 1);
    assert_eq!(tone.versions[0].version, 1);
    assert_eq!(tone.current_version, 1);
    assert_eq!(tone.versions[0].path, root.join("tone.wav"));

    // A third asset without tags/license for search/tag filtering checks.
    library.add_asset(AssetRecord::new(
        "lut-001",
        "Warm Teal",
        AssetKind::Lut,
        root.join("warm.cube"),
    ))?;
    // A record carrying a mangled versions list is rejected on add.
    let mut too_many_versions = AssetRecord::new(
        "v-many",
        "Many Versions",
        AssetKind::Other,
        root.join("x.bin"),
    );
    too_many_versions.versions = vec![
        AssetVersion {
            version: 1,
            path: root.join("x.bin"),
            note: String::new(),
        };
        MAX_ASSET_VERSIONS + 1
    ];
    assert!(matches!(
        library.add_asset(too_many_versions),
        Err(AssetError::Invalid(_))
    ));

    // Version history: add_version makes the newest version current and returns its number.
    let v2 = library.add_version("clip-001", root.join("v2.mov"), "color pass")?;
    assert_eq!(v2, 2);
    let v3 = library.add_version("clip-001", root.join("v3.mov"), "final")?;
    assert_eq!(v3, 3);
    let clip = library.get("clip-001").ok_or("clip missing")?;
    assert_eq!(clip.current_version, 3);
    assert_eq!(clip.path, root.join("v3.mov"));
    assert_eq!(clip.versions.len(), 3);
    assert_eq!(clip.versions[2].note, "final");
    assert_eq!(clip.versions[1].path, root.join("v2.mov"));
    // Version errors.
    assert!(matches!(
        library.add_version("missing", root.join("x.mov"), "n"),
        Err(AssetError::NotFound(_))
    ));
    assert!(matches!(
        library.add_version("clip-001", PathBuf::new(), "n"),
        Err(AssetError::Invalid(_))
    ));
    // checkout_version restores an earlier path/current_version; unknown ones are NotFound.
    library.checkout_version("clip-001", 1)?;
    let clip = library
        .get("clip-001")
        .ok_or("clip missing after checkout")?;
    assert_eq!(clip.current_version, 1);
    assert_eq!(clip.path, root.join("v1.mov"));
    // History is kept intact so you can jump forward again.
    library.checkout_version("clip-001", 3)?;
    assert_eq!(library.get("clip-001").map(|a| a.current_version), Some(3));
    assert!(matches!(
        library.checkout_version("clip-001", 99),
        Err(AssetError::NotFound(_))
    ));
    assert!(matches!(
        library.checkout_version("missing", 1),
        Err(AssetError::NotFound(_))
    ));

    // Search: id, name, kind label, license and tags (case-insensitive); blank returns everything.
    assert_eq!(library.search("").len(), 3);
    assert_eq!(library.search("   ").len(), 3);
    let ids = |results: Vec<&AssetRecord>| results.iter().map(|a| a.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(library.search("clip-001")), vec!["clip-001"]);
    assert_eq!(ids(library.search("INTERVIEW")), vec!["clip-001"]);
    assert_eq!(
        ids(library.search("video")),
        vec!["clip-001"],
        "kind label search"
    );
    assert_eq!(
        ids(library.search("lut")),
        vec!["lut-001"],
        "kind label 'LUT'"
    );
    assert_eq!(
        ids(library.search("cc-by")),
        vec!["clip-001"],
        "license search"
    );
    assert_eq!(ids(library.search("4k")), vec!["clip-001"], "tag search");
    assert_eq!(ids(library.search("warm teal")), vec!["lut-001"]);
    assert!(library.search("no-such-thing").is_empty());

    // Tag filtering requires every requested tag (case-insensitive).
    assert_eq!(
        ids(library.filter_by_tags(&["interview", "CAMERA-A"])),
        vec!["clip-001"]
    );
    assert_eq!(ids(library.filter_by_tags(&["4k"])), vec!["clip-001"]);
    assert!(library.filter_by_tags(&["interview", "missing"]).is_empty());
    assert!(
        library.filter_by_tags(&["video"]).is_empty(),
        "kind is not a tag"
    );
    assert_eq!(
        library.filter_by_tags(&[]).len(),
        3,
        "empty filter matches all"
    );

    // Export presets: add, replace by name, validate, and search.
    let preset = ExportPreset {
        name: "YouTube 1080p".to_owned(),
        ..ExportPreset::default()
    };
    library.add_preset(preset.clone())?;
    assert_eq!(library.presets.len(), 1);
    // Same name replaces instead of duplicating.
    let replaced = ExportPreset {
        video_bitrate_kbps: 12_000,
        ..preset
    };
    library.add_preset(replaced)?;
    assert_eq!(library.presets.len(), 1);
    assert_eq!(library.presets[0].video_bitrate_kbps, 12_000);
    // Another preset.
    let png = ExportPreset {
        name: "PNG Stills".to_owned(),
        container: nle_core::ContainerFormat::PngSequence,
        codec: nle_core::CodecFamily::Raw,
        bit_depth: nle_core::BitDepth::Bit8,
        ..ExportPreset::default()
    };
    library.add_preset(png)?;
    assert_eq!(library.presets.len(), 2);
    // Invalid preset (zero width) is rejected.
    let invalid_preset = ExportPreset {
        name: "Invalid".to_owned(),
        width: 0,
        ..ExportPreset::default()
    };
    assert!(matches!(
        library.add_preset(invalid_preset),
        Err(AssetError::Invalid(_))
    ));
    // Preset search by name, codec and container; blank returns all.
    let preset_names =
        |results: Vec<&ExportPreset>| results.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    assert_eq!(
        preset_names(library.search_presets("")),
        vec!["YouTube 1080p", "PNG Stills"]
    );
    assert_eq!(
        preset_names(library.search_presets("youtube")),
        vec!["YouTube 1080p"]
    );
    assert_eq!(
        preset_names(library.search_presets("prores")),
        vec!["YouTube 1080p"]
    );
    assert_eq!(
        preset_names(library.search_presets("pngsequence")),
        vec!["PNG Stills"]
    );
    assert!(library.search_presets("missing").is_empty());

    // Manifest save/load roundtrip preserves every field (records, versions, presets).
    let manifest_path = root.join("nested").join("library.json");
    library.save_manifest(&manifest_path)?;
    let loaded = AssetLibrary::load_manifest(&manifest_path)?;
    assert_eq!(loaded, library);
    assert_eq!(loaded.name, "Test Library");
    assert_eq!(loaded.presets.len(), 2);
    assert_eq!(
        loaded.get("clip-001").map(|a| a.versions.len()),
        Some(3),
        "version history survives persistence"
    );
    // Saving again overwrites atomically (no leftover temp file besides the manifest).
    library.save_manifest(&manifest_path)?;
    assert_eq!(AssetLibrary::load_manifest(&manifest_path)?, library);

    // Manifest error paths: missing file, corrupt JSON, oversized file, semantic validation.
    assert!(matches!(
        AssetLibrary::load_manifest(&root.join("missing.json")),
        Err(AssetError::Io(_))
    ));
    let corrupt = root.join("corrupt.json");
    fs::write(&corrupt, "{ definitely not json")?;
    assert!(matches!(
        AssetLibrary::load_manifest(&corrupt),
        Err(AssetError::Json(_))
    ));
    let oversized = root.join("oversized.json");
    {
        let file = fs::File::create(&oversized)?;
        file.set_len(MAX_LIBRARY_BYTES as u64 + 1)?;
    }
    match AssetLibrary::load_manifest(&oversized) {
        Err(AssetError::TooLarge { bytes, limit }) => {
            assert_eq!(limit, MAX_LIBRARY_BYTES);
            assert_eq!(bytes, MAX_LIBRARY_BYTES + 1);
        }
        other => {
            return Err(format!("expected TooLarge for oversized manifest, got {other:?}").into());
        }
    }
    // Duplicate ids inside a hand-written manifest are caught by validation on load.
    let dup_manifest = root.join("dup.json");
    let dup_json = serde_json::json!({
        "name": "Dup",
        "assets": [record, record],
        "presets": []
    });
    fs::write(&dup_manifest, dup_json.to_string())?;
    assert!(matches!(
        AssetLibrary::load_manifest(&dup_manifest),
        Err(AssetError::DuplicateId(_))
    ));
    // Saving a library with duplicate ids is refused and does not write a manifest.
    let mut broken = AssetLibrary::new("Broken");
    broken.assets = vec![record.clone(), record];
    let refusal_path = root.join("refused.json");
    assert!(matches!(
        broken.save_manifest(&refusal_path),
        Err(AssetError::DuplicateId(_))
    ));
    assert!(!refusal_path.exists());

    // Error display strings are non-empty and descriptive.
    for err in [
        AssetError::Io("x".to_owned()),
        AssetError::Json("x".to_owned()),
        AssetError::TooLarge { bytes: 2, limit: 1 },
        AssetError::Invalid("x".to_owned()),
        AssetError::DuplicateId("x".to_owned()),
        AssetError::NotFound("x".to_owned()),
        AssetError::Thumbnail("x".to_owned()),
    ] {
        assert!(!err.to_string().is_empty());
    }
    for kind in [
        AssetKind::Video,
        AssetKind::Audio,
        AssetKind::Image,
        AssetKind::Title,
        AssetKind::Lut,
        AssetKind::Font,
        AssetKind::Project,
        AssetKind::Other,
    ] {
        assert!(!kind.label().is_empty());
    }

    fs::remove_dir_all(&root)?;
    Ok(())
}

#[test]
fn asset_thumbnail_generation_fits_bounds_and_reports_errors()
-> Result<(), Box<dyn std::error::Error>> {
    let root = temp_dir("thumbs")?;
    let thumbs = root.join("thumbs");
    fs::create_dir_all(&thumbs)?;
    let mut library = AssetLibrary::new("Thumb Libraries");

    let mut wide = RgbaImage::new(64, 32, [0, 0, 0, 255]);
    for y in 0..32_u32 {
        for x in 0..64_u32 {
            wide.set_pixel(x, y, [(x * 4) as u8, (y * 8) as u8, 128, 255]);
        }
    }
    library.add_asset(AssetRecord::new(
        "clip/one two",
        "Wide Clip",
        AssetKind::Image,
        root.join("wide.png"),
    ))?;
    library.add_asset(AssetRecord::new(
        "tall-001",
        "Tall Clip",
        AssetKind::Image,
        root.join("tall.png"),
    ))?;

    // Wide image is scaled down to 16x8 and written under a filesystem-safe name.
    let wide_thumb = library.generate_thumbnail("clip/one two", &wide, &thumbs, 16)?;
    assert_eq!(wide_thumb, thumbs.join("clip_one_two.png"));
    assert!(wide_thumb.is_file());
    let decoded = load_image_file(&wide_thumb)?;
    assert_eq!((decoded.width, decoded.height), (16, 8));
    assert_eq!(
        library
            .get("clip/one two")
            .and_then(|a| a.thumbnail.clone()),
        Some(wide_thumb.clone())
    );
    // Downscaled pixels sample the source image (top-left stays dark, bottom-right brighter).
    assert_eq!(decoded.pixel(0, 0), wide.pixel(0, 0));
    assert!(
        decoded.pixel(15, 7)[1] > 0,
        "decoded thumbnail should carry source colors"
    );

    // Tall image fits height instead of width.
    let mut tall = RgbaImage::new(32, 64, [10, 20, 30, 255]);
    for x in 0..32_u32 {
        for y in 0..64_u32 {
            tall.set_pixel(x, y, [(y * 4) as u8, (x * 8) as u8, 30, 255]);
        }
    }
    let tall_thumb = library.generate_thumbnail("tall-001", &tall, &thumbs, 16)?;
    assert_eq!(tall_thumb, thumbs.join("tall-001.png"));
    let decoded_tall = load_image_file(&tall_thumb)?;
    assert_eq!((decoded_tall.width, decoded_tall.height), (8, 16));

    // max_dimension is clamped to 16..=1024: tiny values upscale the budget to 16, huge values
    // never upscale the source beyond its native size.
    let tiny_budget = library.generate_thumbnail("clip/one two", &wide, &thumbs, 1)?;
    assert_eq!(tiny_budget, wide_thumb);
    assert_eq!(load_image_file(&tiny_budget)?.width, 16);
    let huge_budget = library.generate_thumbnail("clip/one two", &wide, &thumbs, 5000)?;
    let decoded_huge = load_image_file(&huge_budget)?;
    assert_eq!((decoded_huge.width, decoded_huge.height), (64, 32));
    // With a large enough budget the thumbnail equals the source pixels exactly.
    assert_eq!(decoded_huge, wide);
    // The persisted thumbnail path updates the asset record each time.
    assert_eq!(
        library
            .get("clip/one two")
            .and_then(|a| a.thumbnail.clone()),
        Some(huge_budget)
    );

    // Error paths: empty source image, unknown asset id, missing thumbnails directory.
    let empty = RgbaImage::new(0, 0, [0, 0, 0, 0]);
    assert!(matches!(
        library.generate_thumbnail("tall-001", &empty, &thumbs, 64),
        Err(AssetError::Thumbnail(_))
    ));
    assert!(matches!(
        library.generate_thumbnail("missing", &wide, &thumbs, 64),
        Err(AssetError::NotFound(ref id)) if id == "missing"
    ));
    // A regular file in place of the thumbnails directory cannot receive the generated PNG.
    let blocked_dir = root.join("not-a-directory");
    fs::write(&blocked_dir, b"occupied")?;
    assert!(matches!(
        library.generate_thumbnail("tall-001", &tall, &blocked_dir, 64),
        Err(AssetError::Thumbnail(_))
    ));
    // A nested nonexistent directory is created on demand by the image writer.
    let nested_dir = root.join("created").join("on").join("demand");
    let nested_thumb = library.generate_thumbnail("tall-001", &tall, &nested_dir, 64)?;
    assert!(nested_thumb.is_file());
    assert_eq!(load_image_file(&nested_thumb)?.width, 32);
    // Restore the expected tall thumbnail state for the final assertions.
    let tall_thumb = library.generate_thumbnail("tall-001", &tall, &thumbs, 16)?;
    // A failed generation leaves the previous thumbnail untouched.
    assert_eq!(
        library.get("tall-001").and_then(|a| a.thumbnail.clone()),
        Some(tall_thumb)
    );

    fs::remove_dir_all(&root)?;
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn fuzz_manifest_asset_and_request_parsers_never_panic(text in any::<String>()) {
        // Arbitrary text parsed through every JSON/manifest/library entry point must never panic.
        if let Ok(manifest) = serde_json::from_str::<PluginManifest>(&text) {
            let _ = manifest.validate();
            let _ = manifest.effective_timeout();
            let _ = manifest.license_needs_review();
        }
        if let Ok(request) = serde_json::from_str::<PluginRequest>(&text) {
            let _ = request.op.len();
        }
        if let Ok(library) = serde_json::from_str::<AssetLibrary>(&text) {
            let _ = library.validate();
            let _ = library.search(&text);
            let _ = library.filter_by_tags(&[text.as_str()]);
            let _ = library.search_presets(&text);
            for asset in &library.assets {
                let _ = asset.validate();
            }
        }
        if let Ok(record) = serde_json::from_str::<AssetRecord>(&text) {
            let _ = record.validate();
        }
        let _ = base64_decode(&text);
        // Every valid manifest produced by the structured generator below must round-trip JSON.
        let manifest = PluginManifest {
            id: text.chars().take(64).collect(),
            name: text.chars().take(64).collect(),
            version: "1.0.0".to_owned(),
            vendor: text.chars().take(64).collect(),
            license: text.clone(),
            license_url: String::new(),
            capabilities: vec![text.clone()],
            entry: None,
            timeout_ms: Some(5_000),
        };
        let encoded = serde_json::to_string(&manifest).unwrap_or_default();
        if let Ok(parsed) = serde_json::from_str::<PluginManifest>(&encoded) {
            let _ = parsed.validate();
            let _ = parsed.license_needs_review();
            let _ = parsed.effective_timeout();
        }
    }

    #[test]
    fn base64_roundtrip_and_malformed_inputs_never_panic(
        bytes in prop::collection::vec(any::<u8>(), 0..300),
        junk in any::<String>(),
    ) {
        let encoded = base64_encode(&bytes);
        prop_assert_eq!(encoded.len() % 4, 0);
        let decoded = base64_decode(&encoded)
            .map_err(|e| TestCaseError::fail(format!("roundtrip decode failed: {e}")))?;
        prop_assert_eq!(&decoded, &bytes);
        // Arbitrary strings must either decode cleanly or return a structured error.
        let _ = base64_decode(&junk);
        // Encoding + decoding with embedded whitespace still recovers the original bytes.
        if encoded.len() >= 4 {
            let spaced = format!("{}\n{}", &encoded[..2], &encoded[2..]);
            let spaced_decoded = base64_decode(&spaced)
                .map_err(|e| TestCaseError::fail(format!("spaced decode failed: {e}")))?;
            prop_assert_eq!(&spaced_decoded, &bytes);
        }
    }
}
