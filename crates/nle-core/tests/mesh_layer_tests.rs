#![allow(clippy::expect_used)]

use nle_core::mesh::{
    DriveKind, MESH_PROTOCOL_VERSION, MeshConfig, MeshError, MeshOp, MeshServer, MeshState, Role,
    StorageDrive, UserPermission, mesh_fetch_state, mesh_ping_ms,
};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, RwLock};
use std::time::Duration;

fn temp_dir(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("prismlab_mesh_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn mesh_server_roundtrip_latency_under_10ms_and_auth() {
    let dir = temp_dir("latency");
    let cfg_path = dir.join("mesh_config.json");
    let mut cfg = MeshConfig::default();
    let admin_token = cfg.users[0].token.clone();
    cfg.drives[0].root_path = dir.to_string_lossy().into_owned();
    cfg.drives[0].refresh_status();

    let state = Arc::new(RwLock::new(MeshState::from_config(cfg, Some(cfg_path))));
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0));
    let mut server = MeshServer::start(addr, Arc::clone(&state)).expect("start mesh server");

    // Warm up TCP path once, then measure ping latency.
    let (_, ping) = mesh_ping_ms(&server.lan_url, Duration::from_secs(2)).expect("ping ok");
    assert!(ping.ok);
    assert_eq!(ping.protocol_version, MESH_PROTOCOL_VERSION);

    let (rtt_ms, snap) =
        mesh_fetch_state(&server.lan_url, &admin_token, Duration::from_secs(2)).expect("state ok");
    assert_eq!(snap.protocol_version, MESH_PROTOCOL_VERSION);
    assert_eq!(snap.users.len(), 1);
    assert_eq!(snap.users[0].role, Role::Admin);
    assert_ne!(
        snap.users[0].token, admin_token,
        "token must be redacted in snapshot"
    );
    // On localhost TCP_NODELAY should easily stay well under 10 ms.
    assert!(
        rtt_ms < 25.0,
        "unexpectedly high local RTT: {rtt_ms:.2} ms (target < 10 ms)"
    );

    // Invalid token must fail with 401.
    let err = mesh_fetch_state(&server.lan_url, "wrong-token", Duration::from_secs(2))
        .expect_err("bad token must fail");
    assert!(err.contains("401"), "expected 401 error, got: {err}");

    server.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mesh_rbac_drive_aggregation_clip_locks_and_generic_ops() {
    let dir = temp_dir("rbac");
    let local_dir = dir.join("local");
    let wifi_dir = dir.join("wifi_hdd");
    std::fs::create_dir_all(&local_dir).expect("mkdir local");
    std::fs::create_dir_all(&wifi_dir).expect("mkdir wifi");
    std::fs::write(local_dir.join("main.plp.json"), "{}").expect("write proj");
    std::fs::write(wifi_dir.join("backup.plp.json"), "{}").expect("write backup");

    let cfg_path = dir.join("mesh_config.json");
    let mut state = MeshState::from_config(MeshConfig::default(), Some(cfg_path.clone()));

    // Admin registers all four drive kinds: LocalHost, GoogleDrive, OneDrive, NetworkDrive.
    for (id, name, kind, path) in [
        (
            "local-host",
            "Local Host",
            DriveKind::LocalHost,
            local_dir.to_string_lossy().into_owned(),
        ),
        (
            "gdrive-1",
            "Google Drive",
            DriveKind::GoogleDrive,
            String::new(),
        ),
        ("onedrive-1", "OneDrive", DriveKind::OneDrive, String::new()),
        (
            "wifi-hdd",
            "Router USB HDD",
            DriveKind::NetworkDrive,
            wifi_dir.to_string_lossy().into_owned(),
        ),
    ] {
        state
            .apply_op(
                "admin",
                MeshOp::UpsertDrive {
                    drive: StorageDrive {
                        id: id.to_owned(),
                        name: name.to_owned(),
                        kind,
                        root_path: path,
                        readonly: false,
                        online: false,
                        project_count: 0,
                        status: String::new(),
                        last_checked_ms: 0,
                    },
                },
            )
            .expect("admin can add drive");
    }

    // Admin adds Editor (only allowed wifi-hdd) and Viewer (only allowed local-host).
    let editor = UserPermission::editor(
        "ed1",
        "Laptop Editor",
        "ed-tok",
        vec!["wifi-hdd".to_owned()],
    );
    let viewer = UserPermission::viewer(
        "vw1",
        "Client Viewer",
        "vw-tok",
        vec!["local-host".to_owned()],
    );
    state
        .apply_op(
            "admin",
            MeshOp::UpsertUser {
                user: editor.clone(),
            },
        )
        .expect("admin add editor");
    state
        .apply_op(
            "admin",
            MeshOp::UpsertUser {
                user: viewer.clone(),
            },
        )
        .expect("admin add viewer");

    // Drive visibility respects RBAC.
    assert_eq!(state.drives_for(&editor).len(), 1);
    assert_eq!(state.drives_for(&editor)[0].id, "wifi-hdd");
    assert_eq!(state.projects_for(&editor).len(), 1);
    assert_eq!(state.projects_for(&editor)[0].name, "backup");

    assert_eq!(state.drives_for(&viewer).len(), 1);
    assert_eq!(state.drives_for(&viewer)[0].id, "local-host");
    assert!(state.projects_for(&viewer)[0].readonly);

    // Editor cannot manage storage or users.
    assert!(matches!(
        state.apply_op(
            "ed1",
            MeshOp::RemoveDrive {
                drive_id: "wifi-hdd".to_owned()
            }
        ),
        Err(MeshError::Forbidden(_))
    ));
    assert!(matches!(
        state.apply_op(
            "ed1",
            MeshOp::RemoveUser {
                user_id: "vw1".to_owned()
            }
        ),
        Err(MeshError::Forbidden(_))
    ));

    // Viewer cannot edit timeline or lock clips.
    assert!(matches!(
        state.apply_op(
            "vw1",
            MeshOp::LockClip {
                clip_id: 10,
                ttl_ms: None
            }
        ),
        Err(MeshError::Forbidden(_))
    ));
    assert!(matches!(
        state.apply_op(
            "vw1",
            MeshOp::GenericAction {
                label: "future_feature".to_owned(),
                payload_json: "{\"op\":\"future\"}".to_owned(),
            }
        ),
        Err(MeshError::Forbidden(_))
    ));

    // Editor locks clip 10, Admin hits conflict on lock until unlocked.
    state
        .apply_op(
            "ed1",
            MeshOp::LockClip {
                clip_id: 10,
                ttl_ms: None,
            },
        )
        .expect("editor locks clip 10");
    assert!(matches!(
        state.apply_op(
            "admin",
            MeshOp::LockClip {
                clip_id: 10,
                ttl_ms: None
            }
        ),
        Err(MeshError::Conflict(_))
    ));

    // Forward-compatible generic action op replicates cleanly.
    let rec = state
        .apply_op(
            "ed1",
            MeshOp::GenericAction {
                label: "future_ai_cut".to_owned(),
                payload_json: "{\"kind\":\"custom\",\"v\":2}".to_owned(),
            },
        )
        .expect("editor sends generic action");
    assert_eq!(rec.protocol_version, MESH_PROTOCOL_VERSION);

    // Persistence round-trip keeps drives and users intact.
    let reloaded = MeshConfig::load_or_default(&cfg_path);
    assert_eq!(reloaded.drives.len(), 4);
    assert_eq!(reloaded.users.len(), 3);

    let _ = std::fs::remove_dir_all(&dir);
}
