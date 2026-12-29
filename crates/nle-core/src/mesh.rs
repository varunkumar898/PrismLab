//! Low-latency LAN mesh sync layer, multi-drive storage aggregation, and RBAC permissions.
//!
//! Designed as a standalone, forward-compatible layer shared by both `nle-app` (headless host)
//! and `nle-desktop` (intro page host/client controls):
//! - Uses a versioned op envelope (`MESH_PROTOCOL_VERSION`) plus `GenericAction` and
//!   `ProjectPatch` variants so future PrismLab features sync without rewriting the server.
//! - Runs over TCP with `TCP_NODELAY` enabled and bounded concurrency/body/timeout limits
//!   to keep LAN edit operations under 10 ms.
//! - Aggregates Local Host storage, Google Drive, OneDrive, and custom Wi-Fi/network drives
//!   (external HDD / SMB / UNC / mounted paths) under Admin-controlled RBAC permissions.

use crate::paths;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Current wire protocol version for the PrismLab mesh layer.
pub const MESH_PROTOCOL_VERSION: u32 = 1;
/// Maximum retained operation records in the in-memory ring buffer.
pub const MAX_OP_LOG_LEN: usize = 1_000;
/// Maximum concurrent client connections accepted by the embedded LAN server.
pub const MAX_MESH_CONCURRENT: usize = 32;
/// Maximum HTTP request header bytes accepted by the embedded LAN server.
pub const MAX_MESH_HEADER_BYTES: usize = 16 * 1024;
/// Maximum HTTP request body bytes accepted by the embedded LAN server (2 MiB).
pub const MAX_MESH_BODY_BYTES: usize = 2 * 1024 * 1024;
/// Default socket I/O timeout for the embedded LAN server.
pub const MESH_IO_TIMEOUT: Duration = Duration::from_secs(5);
/// Default clip lock lease TTL (5 minutes).
pub const DEFAULT_LOCK_TTL_MS: u64 = 5 * 60 * 1_000;

/// Current Unix timestamp in milliseconds.
#[must_use]
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Discovers the machine's primary LAN/Wi-Fi IPv4 address without sending any network packets.
#[must_use]
pub fn discover_lan_ipv4() -> Ipv4Addr {
    let Ok(sock) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) else {
        return Ipv4Addr::LOCALHOST;
    };
    if sock.connect((Ipv4Addr::new(8, 8, 8, 8), 80)).is_err() {
        return Ipv4Addr::LOCALHOST;
    }
    match sock.local_addr() {
        Ok(SocketAddr::V4(v4)) if !v4.ip().is_loopback() && !v4.ip().is_unspecified() => *v4.ip(),
        _ => Ipv4Addr::LOCALHOST,
    }
}

/// Constant-time byte slice equality check for bearer tokens.
#[must_use]
pub fn constant_time_token_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut diff = ab.len() ^ bb.len();
    let max_len = ab.len().max(bb.len());
    for i in 0..max_len {
        let x = ab.get(i).copied().unwrap_or(0);
        let y = bb.get(i).copied().unwrap_or(0);
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

/// Generates a deterministic-length hex token using system time + process/counter entropy.
/// Intended as a LAN pre-shared bearer token (not a cryptographic password store).
#[must_use]
pub fn generate_lan_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = u128::from(std::process::id());
    let mut x = nanos ^ (pid.wrapping_shl(64)) ^ 0x9E37_79B9_7F4A_7C15_D1B5_4A32_D192_ED03;
    // Simple SplitMix-style avalanche for a clean 32-hex-char LAN pairing token.
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9_9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB_BF58_476D_1CE4_E5B9);
    x ^= x >> 31;
    format!("{x:032x}")
}

/// Storage provider kinds aggregated by the PrismLab mesh layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriveKind {
    LocalHost,
    GoogleDrive,
    OneDrive,
    /// Custom Wi-Fi / LAN external hard disk, SMB/UNC share, or mounted network drive.
    NetworkDrive,
}

impl DriveKind {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::LocalHost => "Local Host",
            Self::GoogleDrive => "Google Drive",
            Self::OneDrive => "OneDrive",
            Self::NetworkDrive => "Wi-Fi / Network Drive",
        }
    }
}

/// A storage drive or cloud mount registered on the mesh server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageDrive {
    pub id: String,
    pub name: String,
    pub kind: DriveKind,
    /// Filesystem path (local folder, synced Google Drive/OneDrive mount, or UNC/SMB path).
    pub root_path: String,
    #[serde(default)]
    pub readonly: bool,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub project_count: usize,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub last_checked_ms: u64,
}

impl StorageDrive {
    /// Probes the filesystem path and counts discovered `.json` project files.
    pub fn refresh_status(&mut self) {
        self.last_checked_ms = now_ms();
        let trimmed = self.root_path.trim().trim_matches('"');
        if trimmed.is_empty() {
            self.online = false;
            self.project_count = 0;
            self.status = "No path configured".to_owned();
            return;
        }
        let path = Path::new(trimmed);
        if path.is_dir() {
            let count = scan_drive_projects(path).len();
            self.online = true;
            self.project_count = count;
            self.status = format!("Online ({count} project file(s))");
        } else {
            self.online = false;
            self.project_count = 0;
            self.status = format!("Offline / path not reachable: {trimmed}");
        }
    }
}

/// A project file discovered inside a registered mesh drive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveProjectRef {
    pub drive_id: String,
    pub drive_name: String,
    pub name: String,
    pub path: String,
    pub readonly: bool,
}

/// Scans a drive directory (non-recursive) for PrismLab `.json` project files.
#[must_use]
pub fn scan_drive_projects(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("json") {
            let name = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Project")
                .trim_end_matches(".plp")
                .to_owned();
            found.push((name, p));
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

/// RBAC role assigned to a mesh user/device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Admin,
    Editor,
    Viewer,
}

impl Role {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Admin => "Admin",
            Self::Editor => "Editor",
            Self::Viewer => "Viewer",
        }
    }
}

/// Per-user access control entry enforced by the mesh server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPermission {
    pub user_id: String,
    pub display_name: String,
    /// Pre-shared LAN bearer token for this user (redacted in public snapshots).
    pub token: String,
    pub role: Role,
    /// Drive IDs this user can access; `["*"]` grants access to all registered drives.
    #[serde(default)]
    pub allowed_drives: Vec<String>,
    pub can_edit_timeline: bool,
    pub can_export: bool,
    pub can_manage_storage: bool,
    pub can_manage_users: bool,
}

impl UserPermission {
    /// Creates an Admin permission with full access to all drives and settings.
    #[must_use]
    pub fn admin(
        user_id: impl Into<String>,
        display_name: impl Into<String>,
        token: impl Into<String>,
    ) -> Self {
        Self {
            user_id: user_id.into(),
            display_name: display_name.into(),
            token: token.into(),
            role: Role::Admin,
            allowed_drives: vec!["*".to_owned()],
            can_edit_timeline: true,
            can_export: true,
            can_manage_storage: true,
            can_manage_users: true,
        }
    }

    /// Creates an Editor permission with timeline & export rights on specified drives.
    #[must_use]
    pub fn editor(
        user_id: impl Into<String>,
        display_name: impl Into<String>,
        token: impl Into<String>,
        allowed_drives: Vec<String>,
    ) -> Self {
        Self {
            user_id: user_id.into(),
            display_name: display_name.into(),
            token: token.into(),
            role: Role::Editor,
            allowed_drives,
            can_edit_timeline: true,
            can_export: true,
            can_manage_storage: false,
            can_manage_users: false,
        }
    }

    /// Creates a read-only Viewer permission.
    #[must_use]
    pub fn viewer(
        user_id: impl Into<String>,
        display_name: impl Into<String>,
        token: impl Into<String>,
        allowed_drives: Vec<String>,
    ) -> Self {
        Self {
            user_id: user_id.into(),
            display_name: display_name.into(),
            token: token.into(),
            role: Role::Viewer,
            allowed_drives,
            can_edit_timeline: false,
            can_export: false,
            can_manage_storage: false,
            can_manage_users: false,
        }
    }

    /// Returns `true` if this user is permitted to access the given drive ID.
    #[must_use]
    pub fn can_access_drive(&self, drive_id: &str) -> bool {
        self.role == Role::Admin
            || self
                .allowed_drives
                .iter()
                .any(|d| d == "*" || d == drive_id)
    }

    /// Returns a copy with the bearer token redacted for API responses.
    #[must_use]
    pub fn redacted(&self) -> Self {
        let mut copy = self.clone();
        copy.token = if copy.token.is_empty() {
            String::new()
        } else {
            "••••••••".to_owned()
        };
        copy
    }
}

/// Active peer device connected to the mesh server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeshPeer {
    pub user_id: String,
    pub display_name: String,
    pub role: Role,
    pub last_seen_ms: u64,
    pub remote_addr: String,
}

/// Exclusive clip lock lease preventing conflicting edits across laptops.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipLock {
    pub clip_id: u64,
    pub holder_id: String,
    pub holder_name: String,
    pub acquired_at_ms: u64,
    pub expires_at_ms: u64,
}

/// Operations synchronized through the mesh layer.
///
/// `GenericAction` and `ProjectPatch` make the host forward-compatible: any new editor feature
/// added to `nle-core` can be replicated immediately without changing the server wire format.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum MeshOp {
    LockClip {
        clip_id: u64,
        ttl_ms: Option<u64>,
    },
    UnlockClip {
        clip_id: u64,
    },
    /// Forward-compatible action payload (serialized `nle_core::Action` or future op JSON).
    GenericAction {
        label: String,
        payload_json: String,
    },
    /// Forward-compatible project snapshot/patch payload.
    ProjectPatch {
        label: String,
        patch_json: String,
    },
    /// Admin/storage manager registers or updates a storage drive on the mesh.
    UpsertDrive {
        drive: StorageDrive,
    },
    /// Admin/storage manager removes a drive from the mesh.
    RemoveDrive {
        drive_id: String,
    },
    /// Admin grants or updates a user's RBAC permissions.
    UpsertUser {
        user: UserPermission,
    },
    /// Admin removes a user from the mesh.
    RemoveUser {
        user_id: String,
    },
}

/// Versioned envelope wrapping any mesh operation or reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeshOpRecord {
    pub protocol_version: u32,
    pub seq: u64,
    pub timestamp_ms: u64,
    pub project_id: String,
    pub author_id: String,
    pub author_name: String,
    pub op: MeshOp,
}

/// Serializable mesh configuration persisted atomically to disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshConfig {
    pub project_id: String,
    pub port: u16,
    pub drives: Vec<StorageDrive>,
    pub users: Vec<UserPermission>,
}

impl Default for MeshConfig {
    fn default() -> Self {
        let mut local_drive = StorageDrive {
            id: "local-host".to_owned(),
            name: "Local Host Projects".to_owned(),
            kind: DriveKind::LocalHost,
            root_path: paths::projects_dir().to_string_lossy().into_owned(),
            readonly: false,
            online: false,
            project_count: 0,
            status: String::new(),
            last_checked_ms: 0,
        };
        local_drive.refresh_status();
        let admin_token = generate_lan_token();
        Self {
            project_id: "default".to_owned(),
            port: 8443,
            drives: vec![local_drive],
            users: vec![UserPermission::admin("admin", "Host Admin", admin_token)],
        }
    }
}

impl MeshConfig {
    /// Default config path inside the platform PrismLab data directory.
    #[must_use]
    pub fn default_path() -> PathBuf {
        paths::app_data_dir().join("mesh_config.json")
    }

    /// Loads config from disk or returns a fresh default config if missing/invalid.
    #[must_use]
    pub fn load_or_default(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(mut cfg) = serde_json::from_str::<Self>(&raw) else {
            return Self::default();
        };
        for d in &mut cfg.drives {
            d.refresh_status();
        }
        if cfg.users.is_empty() {
            cfg.users.push(UserPermission::admin(
                "admin",
                "Host Admin",
                generate_lan_token(),
            ));
        }
        cfg
    }

    /// Saves config atomically using temp file + rename.
    pub fn save_atomic(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, path)
    }
}

/// Errors returned when validating or applying a mesh operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeshError {
    Unauthorized(String),
    Forbidden(String),
    Conflict(String),
    NotFound(String),
    BadRequest(String),
}

impl std::fmt::Display for MeshError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unauthorized(m) => write!(f, "unauthorized: {m}"),
            Self::Forbidden(m) => write!(f, "forbidden: {m}"),
            Self::Conflict(m) => write!(f, "conflict: {m}"),
            Self::NotFound(m) => write!(f, "not found: {m}"),
            Self::BadRequest(m) => write!(f, "bad request: {m}"),
        }
    }
}

impl std::error::Error for MeshError {}

/// Live in-memory state of the mesh host server.
#[derive(Debug)]
pub struct MeshState {
    pub project_id: String,
    pub revision: u64,
    pub op_log: VecDeque<MeshOpRecord>,
    pub locks: HashMap<u64, ClipLock>,
    pub drives: Vec<StorageDrive>,
    pub users: Vec<UserPermission>,
    pub peers: HashMap<String, MeshPeer>,
    pub config_path: Option<PathBuf>,
    pub port: u16,
}

impl MeshState {
    /// Creates a new `MeshState` from a `MeshConfig`.
    #[must_use]
    pub fn from_config(cfg: MeshConfig, config_path: Option<PathBuf>) -> Self {
        Self {
            project_id: cfg.project_id,
            revision: 0,
            op_log: VecDeque::with_capacity(MAX_OP_LOG_LEN.min(128)),
            locks: HashMap::new(),
            drives: cfg.drives,
            users: cfg.users,
            peers: HashMap::new(),
            config_path,
            port: cfg.port,
        }
    }

    /// Exports persistent configuration (drives, users, port).
    #[must_use]
    pub fn to_config(&self) -> MeshConfig {
        MeshConfig {
            project_id: self.project_id.clone(),
            port: self.port,
            drives: self.drives.clone(),
            users: self.users.clone(),
        }
    }

    fn persist_if_configured(&self) {
        if let Some(ref p) = self.config_path {
            let _ = self.to_config().save_atomic(p);
        }
    }

    /// Authenticates a bearer token and returns the matching user permission.
    #[must_use]
    pub fn authenticate(&self, token: &str) -> Option<&UserPermission> {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.users
            .iter()
            .find(|u| constant_time_token_eq(&u.token, trimmed))
    }

    /// Records a peer heartbeat.
    pub fn touch_peer(&mut self, user: &UserPermission, remote_addr: &str) {
        self.peers.insert(
            user.user_id.clone(),
            MeshPeer {
                user_id: user.user_id.clone(),
                display_name: user.display_name.clone(),
                role: user.role,
                last_seen_ms: now_ms(),
                remote_addr: remote_addr.to_owned(),
            },
        );
    }

    /// Removes expired clip locks.
    pub fn prune_expired_locks(&mut self, now: u64) {
        self.locks.retain(|_, lock| lock.expires_at_ms > now);
    }

    /// Lists drives visible to `user`.
    #[must_use]
    pub fn drives_for(&self, user: &UserPermission) -> Vec<StorageDrive> {
        self.drives
            .iter()
            .filter(|d| user.can_access_drive(&d.id))
            .cloned()
            .collect()
    }

    /// Lists projects across all online drives visible to `user`.
    #[must_use]
    pub fn projects_for(&self, user: &UserPermission) -> Vec<DriveProjectRef> {
        let mut out = Vec::new();
        for drive in &self.drives {
            if !drive.online || !user.can_access_drive(&drive.id) {
                continue;
            }
            for (name, path) in scan_drive_projects(Path::new(&drive.root_path)) {
                out.push(DriveProjectRef {
                    drive_id: drive.id.clone(),
                    drive_name: drive.name.clone(),
                    name,
                    path: path.to_string_lossy().into_owned(),
                    readonly: drive.readonly || !user.can_edit_timeline,
                });
            }
        }
        out
    }

    /// Applies an operation on behalf of an authenticated user, enforcing RBAC and clip locks.
    pub fn apply_op(&mut self, user_id: &str, op: MeshOp) -> Result<MeshOpRecord, MeshError> {
        let user = self
            .users
            .iter()
            .find(|u| u.user_id == user_id)
            .cloned()
            .ok_or_else(|| MeshError::Unauthorized("unknown user".to_owned()))?;
        let now = now_ms();
        self.prune_expired_locks(now);

        match &op {
            MeshOp::LockClip { clip_id, ttl_ms } => {
                if !user.can_edit_timeline {
                    return Err(MeshError::Forbidden(
                        "timeline edit permission required".to_owned(),
                    ));
                }
                if let Some(existing) = self.locks.get(clip_id)
                    && existing.holder_id != user.user_id
                {
                    return Err(MeshError::Conflict(format!(
                        "clip {clip_id} is locked by {}",
                        existing.holder_name
                    )));
                }
                let ttl = ttl_ms.unwrap_or(DEFAULT_LOCK_TTL_MS).min(60 * 60 * 1_000);
                self.locks.insert(
                    *clip_id,
                    ClipLock {
                        clip_id: *clip_id,
                        holder_id: user.user_id.clone(),
                        holder_name: user.display_name.clone(),
                        acquired_at_ms: now,
                        expires_at_ms: now.saturating_add(ttl),
                    },
                );
            }
            MeshOp::UnlockClip { clip_id } => {
                if let Some(existing) = self.locks.get(clip_id)
                    && existing.holder_id != user.user_id
                    && user.role != Role::Admin
                {
                    return Err(MeshError::Forbidden(
                        "only lock holder or Admin can unlock".to_owned(),
                    ));
                }
                self.locks.remove(clip_id);
            }
            MeshOp::GenericAction { .. } | MeshOp::ProjectPatch { .. } => {
                if !user.can_edit_timeline {
                    return Err(MeshError::Forbidden(
                        "timeline edit permission required".to_owned(),
                    ));
                }
            }
            MeshOp::UpsertDrive { drive } => {
                if !user.can_manage_storage {
                    return Err(MeshError::Forbidden(
                        "storage management permission required".to_owned(),
                    ));
                }
                if drive.id.trim().is_empty() {
                    return Err(MeshError::BadRequest("drive id cannot be empty".to_owned()));
                }
                let mut refreshed = drive.clone();
                refreshed.refresh_status();
                if let Some(existing) = self.drives.iter_mut().find(|d| d.id == refreshed.id) {
                    *existing = refreshed;
                } else {
                    self.drives.push(refreshed);
                }
                self.persist_if_configured();
            }
            MeshOp::RemoveDrive { drive_id } => {
                if !user.can_manage_storage {
                    return Err(MeshError::Forbidden(
                        "storage management permission required".to_owned(),
                    ));
                }
                let before = self.drives.len();
                self.drives.retain(|d| &d.id != drive_id);
                if self.drives.len() == before {
                    return Err(MeshError::NotFound(format!("drive '{drive_id}' not found")));
                }
                self.persist_if_configured();
            }
            MeshOp::UpsertUser { user: target } => {
                if !user.can_manage_users {
                    return Err(MeshError::Forbidden(
                        "user management permission required".to_owned(),
                    ));
                }
                if target.user_id.trim().is_empty() || target.token.trim().is_empty() {
                    return Err(MeshError::BadRequest(
                        "user_id and token cannot be empty".to_owned(),
                    ));
                }
                if let Some(existing) = self.users.iter_mut().find(|u| u.user_id == target.user_id)
                {
                    *existing = target.clone();
                } else {
                    self.users.push(target.clone());
                }
                self.persist_if_configured();
            }
            MeshOp::RemoveUser { user_id: target_id } => {
                if !user.can_manage_users {
                    return Err(MeshError::Forbidden(
                        "user management permission required".to_owned(),
                    ));
                }
                if target_id == &user.user_id {
                    return Err(MeshError::BadRequest(
                        "cannot remove currently authenticated admin".to_owned(),
                    ));
                }
                let before = self.users.len();
                self.users.retain(|u| &u.user_id != target_id);
                if self.users.len() == before {
                    return Err(MeshError::NotFound(format!("user '{target_id}' not found")));
                }
                self.persist_if_configured();
            }
        }

        self.revision = self.revision.saturating_add(1);
        let record = MeshOpRecord {
            protocol_version: MESH_PROTOCOL_VERSION,
            seq: self.revision,
            timestamp_ms: now,
            project_id: self.project_id.clone(),
            author_id: user.user_id,
            author_name: user.display_name,
            op,
        };
        if self.op_log.len() >= MAX_OP_LOG_LEN {
            self.op_log.pop_front();
        }
        self.op_log.push_back(record.clone());
        Ok(record)
    }

    /// Returns a redacted snapshot suitable for `/api/mesh/state`.
    #[must_use]
    pub fn snapshot_for(&self, user: &UserPermission) -> MeshSnapshot {
        let mut peers: Vec<MeshPeer> = self.peers.values().cloned().collect();
        peers.sort_by(|a, b| a.display_name.cmp(&b.display_name));
        let mut locks: Vec<ClipLock> = self.locks.values().cloned().collect();
        locks.sort_by_key(|l| l.clip_id);
        let users = if user.can_manage_users {
            self.users.iter().map(UserPermission::redacted).collect()
        } else {
            vec![user.redacted()]
        };
        MeshSnapshot {
            protocol_version: MESH_PROTOCOL_VERSION,
            project_id: self.project_id.clone(),
            revision: self.revision,
            server_time_ms: now_ms(),
            drives: self.drives_for(user),
            projects: self.projects_for(user),
            locks,
            peers,
            users,
        }
    }
}

/// Public snapshot returned by `/api/mesh/state`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshSnapshot {
    pub protocol_version: u32,
    pub project_id: String,
    pub revision: u64,
    pub server_time_ms: u64,
    pub drives: Vec<StorageDrive>,
    pub projects: Vec<DriveProjectRef>,
    pub locks: Vec<ClipLock>,
    pub peers: Vec<MeshPeer>,
    pub users: Vec<UserPermission>,
}

/// Health/latency payload returned by `/api/mesh/ping` (unauthenticated, no secrets).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshPing {
    pub ok: bool,
    pub protocol_version: u32,
    pub server_time_ms: u64,
    pub revision: u64,
}

/// Embedded low-latency LAN HTTP/1.1 server for the PrismLab mesh layer.
#[derive(Debug)]
pub struct MeshServer {
    pub local_addr: SocketAddr,
    pub lan_url: String,
    pub state: Arc<RwLock<MeshState>>,
    stop_flag: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
}

impl MeshServer {
    /// Starts the mesh server on `bind_addr` (e.g. `0.0.0.0:8443` for LAN Wi-Fi or `127.0.0.1:0` for tests).
    pub fn start(bind_addr: SocketAddr, state: Arc<RwLock<MeshState>>) -> std::io::Result<Self> {
        let listener = TcpListener::bind(bind_addr)?;
        listener.set_nonblocking(true)?;
        let local_addr = listener.local_addr()?;
        let display_ip = match local_addr.ip() {
            IpAddr::V4(v4) if v4.is_unspecified() => discover_lan_ipv4(),
            IpAddr::V4(v4) => v4,
            IpAddr::V6(_) => Ipv4Addr::LOCALHOST,
        };
        let lan_url = format!("http://{display_ip}:{}", local_addr.port());

        let stop_flag = Arc::new(AtomicBool::new(false));
        let active_conns = Arc::new(AtomicUsize::new(0));
        let stop_clone = Arc::clone(&stop_flag);
        let state_clone = Arc::clone(&state);

        let handle = thread::Builder::new()
            .name("prismlab-mesh-server".to_owned())
            .spawn(move || {
                while !stop_clone.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, peer_addr)) => {
                            let cur = active_conns.fetch_add(1, Ordering::AcqRel);
                            if cur >= MAX_MESH_CONCURRENT {
                                active_conns.fetch_sub(1, Ordering::AcqRel);
                                let _ = write_http_json(
                                    stream,
                                    503,
                                    "Service Unavailable",
                                    &serde_json::json!({ "error": "server busy" }),
                                );
                                continue;
                            }
                            let st = Arc::clone(&state_clone);
                            let counter = Arc::clone(&active_conns);
                            let _ = thread::Builder::new()
                                .name("prismlab-mesh-conn".to_owned())
                                .spawn(move || {
                                    handle_mesh_connection(stream, peer_addr, st);
                                    counter.fetch_sub(1, Ordering::AcqRel);
                                });
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => {
                            thread::sleep(Duration::from_millis(10));
                        }
                    }
                }
            })?;

        Ok(Self {
            local_addr,
            lan_url,
            state,
            stop_flag,
            accept_thread: Some(handle),
        })
    }

    /// Stops the server cleanly and waits for the listener thread to exit.
    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for MeshServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn handle_mesh_connection(
    mut stream: TcpStream,
    peer_addr: SocketAddr,
    state: Arc<RwLock<MeshState>>,
) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(MESH_IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(MESH_IO_TIMEOUT));

    let Ok(req) = read_http_request(&mut stream) else {
        let _ = write_http_json(
            stream,
            400,
            "Bad Request",
            &serde_json::json!({ "error": "invalid or oversized HTTP request" }),
        );
        return;
    };

    let (status, reason, body) = route_mesh_request(&req, &peer_addr.to_string(), &state);
    let _ = write_http_json(stream, status, reason, &body);
}

struct ParsedHttpRequest {
    method: String,
    path: String,
    auth_token: Option<String>,
    body: Vec<u8>,
}

fn read_http_request(stream: &mut TcpStream) -> Result<ParsedHttpRequest, ()> {
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0_u8; 4096];
    let header_end = loop {
        if buf.len() > MAX_MESH_HEADER_BYTES {
            return Err(());
        }
        let n = stream.read(&mut tmp).map_err(|_| ())?;
        if n == 0 {
            return Err(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };

    let header_str = std::str::from_utf8(&buf[..header_end]).map_err(|_| ())?;
    let mut lines = header_str.split("\r\n");
    let request_line = lines.next().ok_or(())?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().ok_or(())?.to_owned();
    let path = parts.next().ok_or(())?.to_owned();

    let mut content_length = 0_usize;
    let mut auth_token = None;
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let vt = v.trim();
            if kl == "content-length" {
                content_length = vt.parse::<usize>().map_err(|_| ())?;
                if content_length > MAX_MESH_BODY_BYTES {
                    return Err(());
                }
            } else if kl == "authorization" {
                if let Some(stripped) = vt
                    .strip_prefix("Bearer ")
                    .or_else(|| vt.strip_prefix("bearer "))
                {
                    auth_token = Some(stripped.trim().to_owned());
                } else {
                    auth_token = Some(vt.to_owned());
                }
            }
        }
    }

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        let remaining = content_length - body.len();
        let read_cap = remaining.min(tmp.len());
        let n = stream.read(&mut tmp[..read_cap]).map_err(|_| ())?;
        if n == 0 {
            return Err(());
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_length);

    Ok(ParsedHttpRequest {
        method,
        path,
        auth_token,
        body,
    })
}

fn route_mesh_request(
    req: &ParsedHttpRequest,
    remote_addr: &str,
    state: &Arc<RwLock<MeshState>>,
) -> (u16, &'static str, serde_json::Value) {
    let path_only = req.path.split('?').next().unwrap_or(&req.path);

    if req.method == "GET" && (path_only == "/api/mesh/ping" || path_only == "/health") {
        let rev = state.read().map(|s| s.revision).unwrap_or(0);
        let ping = MeshPing {
            ok: true,
            protocol_version: MESH_PROTOCOL_VERSION,
            server_time_ms: now_ms(),
            revision: rev,
        };
        return (200, "OK", serde_json::to_value(ping).unwrap_or_default());
    }

    let token = req.auth_token.as_deref().unwrap_or("");
    let auth_user = {
        let Ok(mut st) = state.write() else {
            return (
                500,
                "Internal Server Error",
                serde_json::json!({ "error": "lock poisoned" }),
            );
        };
        let Some(u) = st.authenticate(token).cloned() else {
            return (
                401,
                "Unauthorized",
                serde_json::json!({ "error": "invalid or missing bearer token" }),
            );
        };
        st.touch_peer(&u, remote_addr);
        u
    };

    match (req.method.as_str(), path_only) {
        ("GET", "/api/mesh/state") => {
            let Ok(st) = state.read() else {
                return (
                    500,
                    "Internal Server Error",
                    serde_json::json!({ "error": "lock poisoned" }),
                );
            };
            let snap = st.snapshot_for(&auth_user);
            (200, "OK", serde_json::to_value(snap).unwrap_or_default())
        }
        ("GET", "/api/mesh/ops") => {
            let since = parse_query_u64(&req.path, "since").unwrap_or(0);
            let Ok(st) = state.read() else {
                return (
                    500,
                    "Internal Server Error",
                    serde_json::json!({ "error": "lock poisoned" }),
                );
            };
            let ops: Vec<MeshOpRecord> = st
                .op_log
                .iter()
                .filter(|r| r.seq > since)
                .cloned()
                .collect();
            (
                200,
                "OK",
                serde_json::json!({
                    "protocol_version": MESH_PROTOCOL_VERSION,
                    "revision": st.revision,
                    "ops": ops,
                }),
            )
        }
        ("POST", "/api/mesh/ops") => {
            let Ok(op) = serde_json::from_slice::<MeshOp>(&req.body) else {
                return (
                    400,
                    "Bad Request",
                    serde_json::json!({ "error": "invalid MeshOp JSON" }),
                );
            };
            let Ok(mut st) = state.write() else {
                return (
                    500,
                    "Internal Server Error",
                    serde_json::json!({ "error": "lock poisoned" }),
                );
            };
            match st.apply_op(&auth_user.user_id, op) {
                Ok(rec) => (200, "OK", serde_json::to_value(rec).unwrap_or_default()),
                Err(err) => {
                    let (code, reason) = match err {
                        MeshError::Unauthorized(_) => (401, "Unauthorized"),
                        MeshError::Forbidden(_) => (403, "Forbidden"),
                        MeshError::Conflict(_) => (409, "Conflict"),
                        MeshError::NotFound(_) => (404, "Not Found"),
                        MeshError::BadRequest(_) => (400, "Bad Request"),
                    };
                    (
                        code,
                        reason,
                        serde_json::json!({ "error": err.to_string() }),
                    )
                }
            }
        }
        ("GET", "/api/mesh/drives") => {
            let Ok(st) = state.read() else {
                return (
                    500,
                    "Internal Server Error",
                    serde_json::json!({ "error": "lock poisoned" }),
                );
            };
            (
                200,
                "OK",
                serde_json::json!({ "drives": st.drives_for(&auth_user) }),
            )
        }
        _ => (
            404,
            "Not Found",
            serde_json::json!({ "error": "unknown mesh endpoint" }),
        ),
    }
}

fn parse_query_u64(path: &str, key: &str) -> Option<u64> {
    let (_, query) = path.split_once('?')?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == key
        {
            return v.parse::<u64>().ok();
        }
    }
    None
}

fn write_http_json(
    mut stream: TcpStream,
    status: u16,
    reason: &str,
    payload: &serde_json::Value,
) -> std::io::Result<()> {
    let body = serde_json::to_vec(payload).unwrap_or_else(|_| b"{}".to_vec());
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&body)?;
    stream.flush()
}

/// Parses a `http://host:port` (or bare `host:port`) URL into a `host:port` authority string.
fn parse_host_port(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.starts_with("https://") {
        return Err("TLS/HTTPS client not configured for raw LAN ping; use http://<lan-ip>:<port> on trusted Wi-Fi.".to_owned());
    }
    let without_scheme = trimmed.strip_prefix("http://").unwrap_or(trimmed);
    let authority = without_scheme
        .split('/')
        .next()
        .unwrap_or(without_scheme)
        .trim();
    if authority.is_empty() {
        return Err("empty host URL".to_owned());
    }
    if authority.contains(':') {
        Ok(authority.to_owned())
    } else {
        Ok(format!("{authority}:8443"))
    }
}

/// Measures actual TCP/HTTP round-trip latency (ms) to a PrismLab mesh host's `/api/mesh/ping`.
pub fn mesh_ping_ms(base_url: &str, timeout: Duration) -> Result<(f64, MeshPing), String> {
    let authority = parse_host_port(base_url)?;
    let t0 = Instant::now();
    let (status, body) =
        raw_http_request(&authority, "GET", "/api/mesh/ping", None, None, timeout)?;
    let rtt_ms = t0.elapsed().as_secs_f64() * 1_000.0;
    if status != 200 {
        return Err(format!("server returned HTTP {status}"));
    }
    let ping: MeshPing =
        serde_json::from_slice(&body).map_err(|e| format!("invalid ping response: {e}"))?;
    Ok((rtt_ms, ping))
}

/// Fetches a JSON state snapshot from a PrismLab mesh host using a bearer token.
pub fn mesh_fetch_state(
    base_url: &str,
    token: &str,
    timeout: Duration,
) -> Result<(f64, MeshSnapshot), String> {
    let authority = parse_host_port(base_url)?;
    let t0 = Instant::now();
    let (status, body) = raw_http_request(
        &authority,
        "GET",
        "/api/mesh/state",
        Some(token),
        None,
        timeout,
    )?;
    let rtt_ms = t0.elapsed().as_secs_f64() * 1_000.0;
    if status != 200 {
        return Err(format!("HTTP {status}: {}", String::from_utf8_lossy(&body)));
    }
    let snap: MeshSnapshot =
        serde_json::from_slice(&body).map_err(|e| format!("invalid snapshot response: {e}"))?;
    Ok((rtt_ms, snap))
}

fn raw_http_request(
    authority: &str,
    method: &str,
    path: &str,
    bearer_token: Option<&str>,
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<(u16, Vec<u8>), String> {
    use std::net::ToSocketAddrs;
    let addr = authority
        .to_socket_addrs()
        .map_err(|e| format!("cannot resolve {authority}: {e}"))?
        .next()
        .ok_or_else(|| format!("no address for {authority}"))?;
    let mut stream =
        TcpStream::connect_timeout(&addr, timeout).map_err(|e| format!("connect failed: {e}"))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let body_bytes = body.unwrap_or(&[]);
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    if let Some(tok) = bearer_token {
        req.push_str(&format!("Authorization: Bearer {}\r\n", tok.trim()));
    }
    if !body_bytes.is_empty() {
        req.push_str("Content-Type: application/json\r\n");
    }
    req.push_str("\r\n");

    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("write failed: {e}"))?;
    if !body_bytes.is_empty() {
        stream
            .write_all(body_bytes)
            .map_err(|e| format!("write body failed: {e}"))?;
    }
    stream.flush().map_err(|e| format!("flush failed: {e}"))?;

    let mut resp = Vec::with_capacity(4096);
    stream
        .read_to_end(&mut resp)
        .map_err(|e| format!("read failed: {e}"))?;
    let Some(sep) = resp.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Err("malformed HTTP response".to_owned());
    };
    let head = std::str::from_utf8(&resp[..sep]).map_err(|_| "non-UTF8 response headers")?;
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| "missing HTTP status code".to_owned())?;
    Ok((status, resp[sep + 4..].to_vec()))
}
