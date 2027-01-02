use nle_vcs::{
    AeadCipher, Author, AuthorKind, CasStore, ChunkerConfig, CipherKind, Commit, KeyEnvelope,
    KeyMaterial, RefStore, chunk_bytes, format_recovery_key, hash_bytes, merge_edits,
    parse_recovery_key,
};
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

type TestResult = Result<(), Box<dyn Error>>;

fn temp_dir(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let p = std::env::temp_dir().join(format!("prismlab_vcs_{name}_{nanos}"));
    let _ = fs::create_dir_all(&p);
    p
}

#[test]
fn lossless_roundtrip_both_ciphers_with_throughput() -> TestResult {
    // 4 MiB deterministic pseudo-video payload.
    let mut data = vec![0_u8; 4 * 1024 * 1024];
    for (i, b) in data.iter_mut().enumerate() {
        *b = ((i.wrapping_mul(1103515245).wrapping_add(12345)) >> 16) as u8;
    }
    let cfg = ChunkerConfig {
        min_size: 128 * 1024,
        avg_size: 512 * 1024,
        max_size: 1024 * 1024,
    };

    for kind in [CipherKind::XChaCha20Poly1305, CipherKind::Aes256Gcm] {
        let dir = temp_dir(&format!("rt_{kind:?}"));
        let key = KeyMaterial::generate();
        let store = CasStore::open(&dir, AeadCipher::new(kind, key))?;

        let t0 = Instant::now();
        let manifest = store.store_bytes(&data, cfg)?;
        let write_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = Instant::now();
        let restored = store.load_bytes(&manifest)?;
        let read_ms = t1.elapsed().as_secs_f64() * 1000.0;

        assert_eq!(restored.len(), data.len());
        assert_eq!(hash_bytes(&restored), hash_bytes(&data));
        assert_eq!(restored, data);

        let mb = data.len() as f64 / (1024.0 * 1024.0);
        println!(
            "{kind:?}: stored {:.2} MiB in {:.2} ms ({:.1} MiB/s), read+verified in {:.2} ms ({:.1} MiB/s), chunks={}",
            mb,
            write_ms,
            mb / (write_ms / 1000.0).max(1e-6),
            read_ms,
            mb / (read_ms / 1000.0).max(1e-6),
            manifest.chunk_hashes.len()
        );
        let _ = fs::remove_dir_all(&dir);
    }
    Ok(())
}

#[test]
fn fastcdc_deduplicates_identical_and_shifted_media() {
    let mut base = vec![0_u8; 2 * 1024 * 1024];
    for (i, b) in base.iter_mut().enumerate() {
        *b = ((i.wrapping_mul(1664525).wrapping_add(1013904223)) >> 16) as u8;
    }
    let mut shifted = vec![0xAA_u8; 4096];
    shifted.extend_from_slice(&base);

    let cfg = ChunkerConfig {
        min_size: 16 * 1024,
        avg_size: 64 * 1024,
        max_size: 256 * 1024,
    };
    let c1: BTreeSet<String> = chunk_bytes(&base, cfg)
        .into_iter()
        .map(|c| c.hash)
        .collect();
    let c2: BTreeSet<String> = chunk_bytes(&shifted, cfg)
        .into_iter()
        .map(|c| c.hash)
        .collect();
    let shared = c1.intersection(&c2).count();
    assert!(
        shared * 2 >= c1.len(),
        "expected FastCDC shift resilience: shared={shared}, base_chunks={}",
        c1.len()
    );
}

#[test]
fn wrong_key_and_flipped_bit_fail_cleanly() -> TestResult {
    let dir = temp_dir("tamper");
    let key = KeyMaterial::generate();
    let wrong_key = KeyMaterial::generate();
    let store = CasStore::open(&dir, AeadCipher::new(CipherKind::XChaCha20Poly1305, key))?;
    let (hash, inserted) = store.put_chunk(b"prism-lab-video-frame-bytes")?;
    assert!(inserted);
    let (_, inserted_again) = store.put_chunk(b"prism-lab-video-frame-bytes")?;
    assert!(!inserted_again, "identical chunk must deduplicate");

    let wrong_store = CasStore::open(
        &dir,
        AeadCipher::new(CipherKind::XChaCha20Poly1305, wrong_key),
    )?;
    assert!(wrong_store.get_chunk(&hash).is_err());

    let chunk_path = dir.join("chunks").join(&hash[..2]).join(&hash);
    let mut raw = fs::read(&chunk_path)?;
    let mid = raw.len() / 2;
    raw[mid] ^= 0x01;
    fs::write(&chunk_path, &raw)?;
    assert!(store.get_chunk(&hash).is_err());
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn key_rotation_and_recovery_key_keep_history_readable() -> TestResult {
    let dir = temp_dir("rotate");
    let data_key = KeyMaterial::generate();
    let formatted = format_recovery_key(&data_key);
    let parsed = parse_recovery_key(&formatted)?;
    assert_eq!(parsed.as_bytes(), data_key.as_bytes());

    let env_v1 = KeyEnvelope::wrap(&data_key, "old-passphrase", CipherKind::XChaCha20Poly1305)?;
    assert!(env_v1.unwrap("wrong-passphrase").is_err());
    let env_v2 = env_v1.rotate_passphrase("old-passphrase", "new-stronger-pass")?;
    assert!(env_v2.unwrap("old-passphrase").is_err());
    let unlocked = env_v2.unwrap("new-stronger-pass")?;
    assert_eq!(unlocked.as_bytes(), data_key.as_bytes());

    let store = CasStore::open(
        &dir,
        AeadCipher::new(CipherKind::XChaCha20Poly1305, unlocked),
    )?;
    let (h, _) = store.put_chunk(b"encrypted-once-read-after-rotate")?;
    assert_eq!(store.get_chunk(&h)?, b"encrypted-once-read-after-rotate");
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn garbage_collection_respects_reachability_and_remote_partial_fetch() -> TestResult {
    let local_dir = temp_dir("gc_local");
    let remote_dir = temp_dir("gc_remote");
    let peer_dir = temp_dir("gc_peer");
    let key = KeyMaterial::generate();
    let cipher = AeadCipher::new(CipherKind::XChaCha20Poly1305, key);
    let local = CasStore::open(&local_dir, cipher.clone())?;
    let peer = CasStore::open(&peer_dir, cipher)?;

    let (keep_h, _) = local.put_chunk(b"reachable-chunk")?;
    let (drop_h, _) = local.put_chunk(b"orphan-chunk")?;

    let mut reachable = BTreeSet::new();
    reachable.insert(keep_h.clone());

    let preview = local.garbage_collect(&reachable, false)?;
    assert_eq!(preview.unreferenced_chunks, vec![drop_h.clone()]);
    assert!(preview.reclaimable_bytes > 0);
    assert_eq!(preview.removed_chunks, 0);

    let swept = local.garbage_collect(&reachable, true)?;
    assert_eq!(swept.removed_chunks, 1);
    assert!(local.get_chunk(&keep_h).is_ok());
    assert!(local.get_chunk(&drop_h).is_err());

    let push1 = local.push_missing(&remote_dir, std::slice::from_ref(&keep_h))?;
    assert_eq!(push1.transferred_chunks, 1);
    let push2 = local.push_missing(&remote_dir, std::slice::from_ref(&keep_h))?;
    assert_eq!(push2.skipped_existing, 1);

    let fetch = peer.fetch_missing(&remote_dir, std::slice::from_ref(&keep_h))?;
    assert_eq!(fetch.transferred_chunks, 1);
    assert_eq!(peer.get_chunk(&keep_h)?, b"reachable-chunk");

    let _ = fs::remove_dir_all(&local_dir);
    let _ = fs::remove_dir_all(&remote_dir);
    let _ = fs::remove_dir_all(&peer_dir);
    Ok(())
}

#[test]
fn host_and_collaborator_non_intersecting_edits_auto_merge_without_conflicts() -> TestResult {
    // Common ancestor snapshot.
    let mut base = BTreeMap::new();
    base.insert("track:0000:1".to_owned(), r#"{"name":"V1"}"#.to_owned());
    base.insert("track:0001:2".to_owned(), r#"{"name":"A1"}"#.to_owned());
    base.insert(
        "clip:10".to_owned(),
        r#"{"start":0,"duration":48}"#.to_owned(),
    );
    base.insert(
        "clip:20".to_owned(),
        r#"{"start":0,"duration":96}"#.to_owned(),
    );

    // Host isolates its work on clip 10 and track 1.
    let mut host = base.clone();
    host.insert(
        "clip:10".to_owned(),
        r#"{"start":6,"duration":42}"#.to_owned(),
    );
    host.insert(
        "track:0000:1".to_owned(),
        r#"{"name":"V1 Host"}"#.to_owned(),
    );

    // Collaborator works only on clip 20 and audio track 2.
    let mut collaborator = base.clone();
    collaborator.insert(
        "clip:20".to_owned(),
        r#"{"start":12,"duration":84}"#.to_owned(),
    );
    collaborator.insert(
        "track:0001:2".to_owned(),
        r#"{"name":"A1 Collab"}"#.to_owned(),
    );

    let merged = merge_edits(&base, &host, &collaborator);
    assert!(merged.conflicts.is_empty());
    assert_eq!(
        merged.merged_edits.get("clip:10").map(String::as_str),
        Some(r#"{"start":6,"duration":42}"#)
    );
    assert_eq!(
        merged.merged_edits.get("clip:20").map(String::as_str),
        Some(r#"{"start":12,"duration":84}"#)
    );
    assert_eq!(
        merged.merged_edits.get("track:0000:1").map(String::as_str),
        Some(r#"{"name":"V1 Host"}"#)
    );
    assert_eq!(
        merged.merged_edits.get("track:0001:2").map(String::as_str),
        Some(r#"{"name":"A1 Collab"}"#)
    );

    // Same clip edited on both hosts must be reported, never silently overwritten.
    // The collaborator still has its non-overlapping clip 20 edit.
    let mut conflicting_host = collaborator.clone();
    conflicting_host.insert(
        "clip:10".to_owned(),
        r#"{"start":8,"duration":40}"#.to_owned(),
    );
    let blocked = merge_edits(&base, &host, &conflicting_host);
    assert_eq!(blocked.conflicts.len(), 1);
    assert_eq!(blocked.conflicts[0].key, "clip:10");
    // Conflicting key is excluded from merged edits until the user chooses.
    assert!(!blocked.merged_edits.contains_key("clip:10"));
    assert_eq!(
        blocked.merged_edits.get("clip:20").map(String::as_str),
        Some(r#"{"start":12,"duration":84}"#)
    );
    Ok(())
}

#[test]
fn three_way_merge_auto_merges_and_flags_conflicts_plus_refs() -> TestResult {
    let mut base = BTreeMap::new();
    base.insert("clip:1".to_owned(), r#"{"trim":0}"#.to_owned());
    base.insert("clip:2".to_owned(), r#"{"gain":1.0}"#.to_owned());

    let mut ours = base.clone();
    ours.insert("clip:1".to_owned(), r#"{"trim":12}"#.to_owned());
    ours.insert("clip:2".to_owned(), r#"{"gain":1.2}"#.to_owned());

    let mut theirs = base.clone();
    theirs.insert("clip:2".to_owned(), r#"{"gain":0.8}"#.to_owned());
    theirs.insert("caption:1".to_owned(), r#"{"text":"Hello"}"#.to_owned());

    let out = merge_edits(&base, &ours, &theirs);
    assert_eq!(
        out.merged_edits.get("clip:1").map(String::as_str),
        Some(r#"{"trim":12}"#)
    );
    assert_eq!(
        out.merged_edits.get("caption:1").map(String::as_str),
        Some(r#"{"text":"Hello"}"#)
    );
    assert_eq!(out.conflicts.len(), 1);
    assert_eq!(out.conflicts[0].key, "clip:2");

    let commit = Commit::build(
        Vec::new(),
        Author {
            kind: AuthorKind::Agent,
            name: "Colorist".to_owned(),
            model: Some("auto".to_owned()),
        },
        "Adjust gain".to_owned(),
        1_798_000_000,
        theirs,
        BTreeMap::new(),
        BTreeMap::new(),
    );
    assert!(!commit.id.is_empty());

    let ref_dir = temp_dir("refs");
    let ref_path = ref_dir.join("refs.json");
    let mut refs = RefStore {
        active_branch: "Main".to_owned(),
        branches: BTreeMap::new(),
        tags: BTreeMap::new(),
    };
    refs.branches.insert("Main".to_owned(), commit.id.clone());
    refs.tags.insert("v0.1".to_owned(), commit.id);
    refs.save(&ref_path)?;
    let reloaded = RefStore::load(&ref_path)?;
    assert_eq!(reloaded, refs);
    let _ = fs::remove_dir_all(&ref_dir);
    Ok(())
}
