//! Plugin discovery, manifest validation, license registry and crash-safe hosting.
//!
//! Native OpenFX/VST3/LV2 SDKs are not linked in this offline build. The host discovers real
//! bundle directories, reads their open JSON manifests, validates versions/licenses and runs
//! effects in an isolated child process over a bounded JSON-lines protocol with timeouts and
//! crash containment. Bridging to the native C ABIs remains an explicit TODO.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

pub const MAX_PLUGIN_MANIFEST_BYTES: usize = 1024 * 1024;
pub const MAX_PLUGIN_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_DISCOVERY_ENTRIES: usize = 4096;
pub const DEFAULT_PLUGIN_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginFormat {
    OpenFx,
    Vst3,
    Lv2,
    PrismLabWorker,
}

impl PluginFormat {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::OpenFx => "OpenFX",
            Self::Vst3 => "VST3",
            Self::Lv2 => "LV2",
            Self::PrismLabWorker => "PrismLab Worker",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginError {
    Io(String),
    InvalidManifest(String),
    Spawn(String),
    IoProtocol(String),
    Timeout(Duration),
    Crashed(Option<i32>),
    MalformedResponse(String),
    TooLarge { bytes: usize, limit: usize },
    Rejected(String),
}

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "plugin I/O error: {msg}"),
            Self::InvalidManifest(msg) => write!(f, "invalid plugin manifest: {msg}"),
            Self::Spawn(msg) => write!(f, "failed to spawn plugin worker: {msg}"),
            Self::IoProtocol(msg) => write!(f, "plugin protocol error: {msg}"),
            Self::Timeout(d) => write!(f, "plugin worker timed out after {:.1}s", d.as_secs_f64()),
            Self::Crashed(code) => match code {
                Some(c) => write!(f, "plugin worker crashed (exit code {c})"),
                None => write!(f, "plugin worker crashed (terminated by signal)"),
            },
            Self::MalformedResponse(msg) => write!(f, "malformed plugin response: {msg}"),
            Self::TooLarge { bytes, limit } => {
                write!(f, "plugin response is {bytes} bytes (limit {limit})")
            }
            Self::Rejected(msg) => write!(f, "plugin request rejected: {msg}"),
        }
    }
}

impl std::error::Error for PluginError {}

/// Open plugin descriptor stored as `manifest.json` inside a bundle directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginManifest {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub vendor: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub license_url: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// Optional relative path to a process-isolated worker executable.
    #[serde(default)]
    pub entry: Option<String>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

fn default_version() -> String {
    "0.0.0".to_owned()
}

impl PluginManifest {
    /// Validates required identity fields and rejects path traversal in `entry`.
    pub fn validate(&self) -> Result<(), PluginError> {
        if self.id.trim().is_empty() {
            return Err(PluginError::InvalidManifest(
                "id must not be empty".to_owned(),
            ));
        }
        if self.name.trim().is_empty() {
            return Err(PluginError::InvalidManifest(
                "name must not be empty".to_owned(),
            ));
        }
        if !is_semver_like(&self.version) {
            return Err(PluginError::InvalidManifest(format!(
                "version '{}' is not a semantic version (major.minor.patch)",
                self.version
            )));
        }
        if self.vendor.trim().is_empty() {
            return Err(PluginError::InvalidManifest(
                "vendor must not be empty".to_owned(),
            ));
        }
        if let Some(entry) = &self.entry {
            let path = Path::new(entry);
            if entry.trim().is_empty()
                || path.is_absolute()
                || entry.contains("..")
                || entry.contains('\0')
            {
                return Err(PluginError::InvalidManifest(
                    "entry must be a relative path inside the bundle without '..'".to_owned(),
                ));
            }
        }
        if self.capabilities.len() > 128 || self.name.len() > 256 || self.id.len() > 256 {
            return Err(PluginError::InvalidManifest(
                "manifest field exceeds size limits".to_owned(),
            ));
        }
        Ok(())
    }

    /// True when no license is embedded or the license text flags proprietary/unknown terms.
    #[must_use]
    pub fn license_needs_review(&self) -> bool {
        let lower = self.license.to_ascii_lowercase();
        self.license.trim().is_empty()
            || lower.contains("proprietary")
            || lower.contains("unknown")
            || lower.contains("all rights reserved")
            || lower.contains("commercial")
    }

    #[must_use]
    pub fn effective_timeout(&self) -> Duration {
        self.timeout_ms
            .map(|ms| Duration::from_millis(ms.clamp(1, 120_000)))
            .unwrap_or(DEFAULT_PLUGIN_TIMEOUT)
    }
}

fn is_semver_like(version: &str) -> bool {
    let core = version.split(['-', '+']).next().unwrap_or("");
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginEntry {
    pub manifest: PluginManifest,
    pub path: PathBuf,
    pub format: PluginFormat,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub last_error: Option<String>,
}

impl PluginEntry {
    /// Resolves the manifest's entry executable relative to the bundle, if declared.
    #[must_use]
    pub fn worker_program(&self) -> Option<PathBuf> {
        let entry = self.manifest.entry.as_ref()?;
        Some(self.path.join(entry))
    }
}

fn detect_format(path: &Path) -> Option<PluginFormat> {
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if name.ends_with(".ofx.bundle") || name.ends_with(".ofx") {
        Some(PluginFormat::OpenFx)
    } else if name.ends_with(".vst3") {
        Some(PluginFormat::Vst3)
    } else if name.ends_with(".lv2") {
        Some(PluginFormat::Lv2)
    } else {
        None
    }
}

fn manifest_candidates(bundle: &Path) -> [PathBuf; 2] {
    [
        bundle.join("manifest.json"),
        bundle.join("Contents").join("manifest.json"),
    ]
}

fn load_bundle_manifest(
    bundle: &Path,
    format: PluginFormat,
) -> Result<PluginManifest, PluginError> {
    for candidate in manifest_candidates(bundle) {
        if candidate.is_file() {
            let meta = fs::metadata(&candidate).map_err(|e| PluginError::Io(e.to_string()))?;
            if meta.len() as usize > MAX_PLUGIN_MANIFEST_BYTES {
                return Err(PluginError::TooLarge {
                    bytes: meta.len() as usize,
                    limit: MAX_PLUGIN_MANIFEST_BYTES,
                });
            }
            let text =
                fs::read_to_string(&candidate).map_err(|e| PluginError::Io(e.to_string()))?;
            let mut manifest: PluginManifest = serde_json::from_str(&text)
                .map_err(|e| PluginError::InvalidManifest(e.to_string()))?;
            if manifest.id.trim().is_empty() {
                manifest.id = bundle
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "plugin".to_owned());
            }
            if manifest.name.trim().is_empty() {
                manifest.name = manifest.id.clone();
            }
            manifest.validate()?;
            return Ok(manifest);
        }
    }
    // Native bundles without an open manifest get a generated descriptor, clearly marked as needing review.
    let name = bundle
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "plugin".to_owned());
    let id = format!(
        "{}-{}",
        match format {
            PluginFormat::OpenFx => "ofx",
            PluginFormat::Vst3 => "vst3",
            PluginFormat::Lv2 => "lv2",
            PluginFormat::PrismLabWorker => "worker",
        },
        name.chars()
            .map(|c| if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            })
            .collect::<String>()
    );
    let manifest = PluginManifest {
        id,
        name,
        version: "0.0.0".to_owned(),
        vendor: "Unknown".to_owned(),
        license: String::new(),
        license_url: String::new(),
        capabilities: vec!["native-bundle".to_owned()],
        entry: None,
        timeout_ms: None,
    };
    manifest.validate()?;
    Ok(manifest)
}

/// Discovers OpenFX/VST3/LV2 bundle directories and PrismLab worker bundles (directories containing
/// `manifest.json` with `.prismlab-plugin` extension) under each search directory. Deterministic order;
/// bounded to [`MAX_DISCOVERY_ENTRIES`] directory entries.
#[must_use]
pub fn discover_plugins(search_dirs: &[PathBuf]) -> Vec<PluginEntry> {
    let mut entries = Vec::new();
    let mut scanned = 0_usize;
    let mut seen_ids = std::collections::BTreeSet::new();
    for dir in search_dirs {
        let Ok(read_dir) = fs::read_dir(dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = Vec::new();
        for entry in read_dir.flatten() {
            scanned += 1;
            if scanned > MAX_DISCOVERY_ENTRIES {
                break;
            }
            paths.push(entry.path());
        }
        paths.sort();
        for path in paths {
            if !path.is_dir() {
                continue;
            }
            let name_lower = path
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            let format = if let Some(fmt) = detect_format(&path) {
                fmt
            } else if name_lower.ends_with(".prismlab-plugin")
                || path.join("manifest.json").is_file()
            {
                PluginFormat::PrismLabWorker
            } else {
                continue;
            };
            match load_bundle_manifest(&path, format) {
                Ok(manifest) => {
                    if !seen_ids.insert(manifest.id.clone()) {
                        continue;
                    }
                    let enabled = manifest.entry.is_some();
                    entries.push(PluginEntry {
                        manifest,
                        path,
                        format,
                        enabled,
                        last_error: None,
                    });
                }
                Err(err) => {
                    let fallback = PluginManifest {
                        id: path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "invalid-plugin".to_owned()),
                        name: "Invalid plugin bundle".to_owned(),
                        version: "0.0.0".to_owned(),
                        vendor: "Unknown".to_owned(),
                        license: String::new(),
                        license_url: String::new(),
                        capabilities: Vec::new(),
                        entry: None,
                        timeout_ms: None,
                    };
                    if seen_ids.insert(fallback.id.clone()) {
                        entries.push(PluginEntry {
                            manifest: fallback,
                            path,
                            format,
                            enabled: false,
                            last_error: Some(err.to_string()),
                        });
                    }
                }
            }
        }
    }
    entries
}

/// In-memory plugin registry with enable/disable, license audit and error log. JSON-serializable
/// so the desktop/web shells can persist which plugins are enabled.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PluginRegistry {
    pub search_dirs: Vec<PathBuf>,
    pub entries: Vec<PluginEntry>,
}

impl PluginRegistry {
    #[must_use]
    pub fn new(search_dirs: Vec<PathBuf>) -> Self {
        Self {
            search_dirs,
            entries: Vec::new(),
        }
    }

    /// Scans configured directories and merges results, preserving enabled state for known IDs.
    pub fn refresh(&mut self) {
        let previous: BTreeMap<String, bool> = self
            .entries
            .iter()
            .map(|e| (e.manifest.id.clone(), e.enabled))
            .collect();
        let mut discovered = discover_plugins(&self.search_dirs);
        for entry in &mut discovered {
            if let Some(enabled) = previous.get(&entry.manifest.id) {
                entry.enabled = *enabled && entry.manifest.entry.is_some();
            }
        }
        self.entries = discovered;
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&PluginEntry> {
        self.entries.iter().find(|e| e.manifest.id == id)
    }

    /// Enables/disables a plugin only if it has no manifest errors and (for workers) a valid entry.
    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| e.manifest.id == id) else {
            return false;
        };
        if entry.last_error.is_some() {
            return false;
        }
        if enabled && entry.manifest.entry.is_some() {
            let Some(program) = entry.worker_program() else {
                entry.last_error = Some("plugin entry path cannot be resolved".to_owned());
                return false;
            };
            if !program.is_file() {
                let msg = format!("plugin worker '{}' was not found", program.display());
                entry.last_error = Some(msg);
                return false;
            }
        }
        entry.enabled = enabled;
        true
    }

    /// Returns every plugin whose license is missing or needs human review.
    #[must_use]
    pub fn license_warnings(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter_map(|entry| {
                if !entry.manifest.license_needs_review() {
                    return None;
                }
                let lic = if entry.manifest.license.trim().is_empty() {
                    "<no license declared>"
                } else {
                    entry.manifest.license.as_str()
                };
                Some(format!(
                    "{} ({}) — license {lic} requires review",
                    entry.manifest.name, entry.manifest.id
                ))
            })
            .collect()
    }

    /// Produces a deterministic license list for UI display / attribution files.
    #[must_use]
    pub fn license_list(&self) -> Vec<(String, String, String)> {
        self.entries
            .iter()
            .map(|e| {
                (
                    e.manifest.name.clone(),
                    e.manifest.version.clone(),
                    if e.manifest.license.trim().is_empty() {
                        "<none>".to_owned()
                    } else {
                        e.manifest.license.clone()
                    },
                )
            })
            .collect()
    }

    /// Runs a request against an enabled worker plugin using the manifest timeout.
    pub fn invoke(
        &mut self,
        id: &str,
        request: &PluginRequest,
    ) -> Result<PluginResponse, PluginError> {
        let idx = self
            .entries
            .iter()
            .position(|e| e.manifest.id == id)
            .ok_or_else(|| PluginError::Rejected(format!("plugin '{id}' is not installed")))?;
        let entry = &self.entries[idx];
        if entry.last_error.is_some() {
            return Err(PluginError::Rejected(format!(
                "plugin '{id}' is quarantined after an earlier error"
            )));
        }
        if !entry.enabled {
            return Err(PluginError::Rejected(format!("plugin '{id}' is disabled")));
        }
        let Some(program) = entry.worker_program() else {
            return Err(PluginError::Rejected(format!(
                "plugin '{id}' has no isolated worker entry configured"
            )));
        };
        let timeout = entry.manifest.effective_timeout();
        let result = invoke_worker(&program, &[], request, timeout);
        if result.is_err() {
            if let Some(entry) = self.entries.get_mut(idx) {
                entry.last_error = Some(
                    result
                        .as_ref()
                        .err()
                        .map(ToString::to_string)
                        .unwrap_or_default(),
                );
            }
        }
        result
    }

    pub fn clear_error(&mut self, id: &str) -> bool {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.manifest.id == id) {
            entry.last_error = None;
            true
        } else {
            false
        }
    }
}

/// JSON request sent to an isolated plugin worker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginRequest {
    pub op: String,
    #[serde(default)]
    pub payload: serde_json::Value,
}

impl PluginRequest {
    #[must_use]
    pub fn new(op: impl Into<String>, payload: serde_json::Value) -> Self {
        Self {
            op: op.into(),
            payload,
        }
    }
}

/// JSON response returned by an isolated plugin worker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginResponse {
    #[serde(default = "default_ok")]
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub payload: serde_json::Value,
}

const fn default_ok() -> bool {
    true
}

/// Runs one request against a worker executable over stdin/stdout JSON lines. The child is killed
/// on timeout; exit codes and malformed/oversized output become structured errors (never panics).
pub fn invoke_worker(
    program: &Path,
    args: &[String],
    request: &PluginRequest,
    timeout: Duration,
) -> Result<PluginResponse, PluginError> {
    if !program.is_file() {
        return Err(PluginError::Spawn(format!(
            "worker program '{}' does not exist",
            program.display()
        )));
    }
    let line =
        serde_json::to_string(request).map_err(|e| PluginError::IoProtocol(e.to_string()))?;
    if line.len() > 1024 * 1024 {
        return Err(PluginError::TooLarge {
            bytes: line.len(),
            limit: 1024 * 1024,
        });
    }
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| PluginError::Spawn(e.to_string()))?;
    if let Some(mut stdin) = child.stdin.take() {
        if let Err(err) = stdin
            .write_all(line.as_bytes())
            .and_then(|()| stdin.write_all(b"\n"))
            .and_then(|()| stdin.flush())
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(PluginError::IoProtocol(err.to_string()));
        }
    }
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(PluginError::IoProtocol(
            "worker stdout was not piped".to_owned(),
        ));
    };
    let (tx, rx) = mpsc::channel();
    let reader = thread::Builder::new()
        .name("prismlab-plugin-reader".to_owned())
        .spawn(move || {
            let mut buf = Vec::new();
            let limit = (MAX_PLUGIN_RESPONSE_BYTES + 1) as u64;
            let result = stdout.take(limit).read_to_end(&mut buf).map(|_| buf);
            let _ = tx.send(result);
        })
        .map_err(|e| PluginError::Spawn(e.to_string()))?;
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = reader.join();
                    return Err(PluginError::Timeout(timeout));
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(PluginError::IoProtocol(err.to_string()));
            }
        }
    };
    let remaining = deadline.saturating_duration_since(Instant::now());
    let output = match rx.recv_timeout(remaining.max(Duration::from_millis(50))) {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(err)) => {
            let _ = reader.join();
            return Err(PluginError::IoProtocol(err.to_string()));
        }
        Err(_) => {
            let _ = reader.join();
            return Err(PluginError::Timeout(timeout));
        }
    };
    let _ = reader.join();
    if output.len() > MAX_PLUGIN_RESPONSE_BYTES {
        return Err(PluginError::TooLarge {
            bytes: output.len(),
            limit: MAX_PLUGIN_RESPONSE_BYTES,
        });
    }
    if !status.success() {
        return Err(PluginError::Crashed(status.code()));
    }
    let text = String::from_utf8_lossy(&output);
    let first_line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    if first_line.trim().is_empty() {
        return Err(PluginError::MalformedResponse(
            "worker produced no output".to_owned(),
        ));
    }
    let response: PluginResponse = serde_json::from_str(first_line)
        .map_err(|e| PluginError::MalformedResponse(e.to_string()))?;
    if !response.ok {
        let msg = response
            .error
            .clone()
            .unwrap_or_else(|| "plugin reported failure".to_owned());
        return Err(PluginError::Rejected(msg));
    }
    Ok(response)
}

const B64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 encoding (used to carry RGBA frame buffers inside JSON plugin payloads).
#[must_use]
pub fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(B64_TABLE[((n >> 18) & 63) as usize]));
        out.push(char::from(B64_TABLE[((n >> 12) & 63) as usize]));
        out.push(if chunk.len() > 1 {
            char::from(B64_TABLE[((n >> 6) & 63) as usize])
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            char::from(B64_TABLE[(n & 63) as usize])
        } else {
            '='
        });
    }
    out
}

/// Strict base64 decoding (ignores ASCII whitespace, rejects invalid characters/padding).
pub fn base64_decode(text: &str) -> Result<Vec<u8>, PluginError> {
    let filtered: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if filtered.len() % 4 != 0 {
        return Err(PluginError::MalformedResponse(
            "base64 length is not a multiple of 4".to_owned(),
        ));
    }
    let value = |b: u8| -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some(u32::from(b - b'A')),
            b'a'..=b'z' => Some(u32::from(b - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(b - b'0') + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(filtered.len() / 4 * 3);
    for (ci, chunk) in filtered.chunks_exact(4).enumerate() {
        let pad = chunk.iter().filter(|&&b| b == b'=').count();
        let last = ci + 1 == filtered.len() / 4;
        if pad > 0 && !last {
            return Err(PluginError::MalformedResponse(
                "base64 padding before final quad".to_owned(),
            ));
        }
        if pad > 2 {
            return Err(PluginError::MalformedResponse(
                "invalid base64 padding".to_owned(),
            ));
        }
        let mut n = 0_u32;
        for &b in &chunk[..4 - pad] {
            let v = value(b).ok_or_else(|| {
                PluginError::MalformedResponse("invalid base64 character".to_owned())
            })?;
            n = (n << 6) | v;
        }
        n <<= 6 * pad as u32;
        out.push(((n >> 16) & 0xFF) as u8);
        if pad < 2 {
            out.push(((n >> 8) & 0xFF) as u8);
        }
        if pad < 1 {
            out.push((n & 0xFF) as u8);
        }
    }
    Ok(out)
}

/// Sample worker manifest used by tests and documentation.
#[must_use]
pub fn sample_plugin_manifest() -> &'static str {
    r#"{
  "id": "com.prismlab.sample.invert",
  "name": "Sample Invert Worker",
  "version": "1.0.0",
  "vendor": "PrismLab",
  "license": "MIT",
  "license_url": "https://opensource.org/licenses/MIT",
  "capabilities": ["invert", "echo", "pixel"],
  "entry": "prismlab-sample-plugin.exe",
  "timeout_ms": 2000
}"#
}

/// Sample worker bundle helper executable name (platform suffix appended when needed).
#[must_use]
pub fn sample_worker_filename() -> String {
    format!("prismlab-sample-plugin{}", std::env::consts::EXE_SUFFIX)
}
